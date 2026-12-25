//! 学生名册 Excel 导入用例：
//! 教师只能上传 .xlsx 送审（PENDING）；管理员批准后入库，或自己直接导入。
//! 表格解析走 domain 的 SheetParser 端口，本层不碰文件格式。

use std::sync::Arc;

use chrono::Utc;
use domain::error::{DomainError, DomainResult};
use domain::ports::SheetParser;
use domain::repository::{ClassRepository, StudentImportRepository, StudentRepository};
use domain::school_membership::{SchoolId, SchoolRole};
use domain::school_membership_port::SchoolMembershipRepository;
use domain::student::{ImportBatch, ImportScope, ImportStatus, RetentionApplication, Student};
use domain::user::{ApprovalStatus, Role, TeacherAccount};

/// 留级申请的学生定位方式：内部主键或本校学号，二选一。
enum RetentionStudentRef<'a> {
    Id(i64),
    No(&'a str),
}

pub struct StudentImportService {
    students: Arc<dyn StudentRepository>,
    imports: Arc<dyn StudentImportRepository>,
    parser: Arc<dyn SheetParser>,
    classes: Arc<dyn ClassRepository>,
    memberships: Arc<dyn SchoolMembershipRepository>,
}

/// Excel 上传大小上限（api 层收包时先挡一道；解析适配器里还有一道）
pub const MAX_XLSX_BYTES: usize = 10 * 1024 * 1024;

impl StudentImportService {
    pub fn new(
        students: Arc<dyn StudentRepository>,
        imports: Arc<dyn StudentImportRepository>,
        parser: Arc<dyn SheetParser>,
        classes: Arc<dyn ClassRepository>,
        memberships: Arc<dyn SchoolMembershipRepository>,
    ) -> Self {
        Self {
            students,
            imports,
            parser,
            classes,
            memberships,
        }
    }

    /// 解析并校验操作者在指定学校的有效权限，
    /// 避免请求参数 school_id 被替换为他校。
    async fn school_scope(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<ImportScope> {
        // 学校作用域接口只允许本校小管理员；平台大管理员如需跨校操作，
        // 必须走原有 admin 接口，不能因为携带任意 school_id 就自动放行。
        if account.role != Role::Teacher || account.approval != ApprovalStatus::Approved {
            return Err(DomainError::Forbidden);
        }
        let school = SchoolId::new(school_id)?;
        if !self
            .memberships
            .find_school(&school)
            .await?
            .map(|s| s.is_active())
            .unwrap_or(false)
        {
            return Err(DomainError::Forbidden);
        }
        let membership = self
            .memberships
            .find(&school, account.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !membership.is_active()
            || !membership.has_active_role(SchoolRole::SchoolAdmin)
            || !membership.has_active_role(SchoolRole::Teacher)
        {
            return Err(DomainError::Forbidden);
        }
        Ok(ImportScope::School(school_id.to_string()))
    }

    /// 表格学校列可空；非空时只接受授权学校的编号或名称。
    async fn validate_school_rows(
        &self,
        rows: &[domain::student::StudentRow],
        school_id: &str,
    ) -> DomainResult<()> {
        let school = self
            .memberships
            .find_school(&SchoolId::new(school_id)?)
            .await?
            .ok_or(DomainError::Forbidden)?;
        for row in rows {
            let supplied = row.school.trim();
            if !supplied.is_empty()
                && supplied != school_id
                && supplied != school.name()
                && !supplied.eq_ignore_ascii_case(school_id)
            {
                return Err(DomainError::invalid(format!(
                    "第「{}」行：学校列与本校不符，请留空或填写本校",
                    row.student_no
                )));
            }
        }
        Ok(())
    }

    /// 教师上传 Excel → 生成待审批次（不写学生表）。
    pub async fn submit(
        &self,
        teacher: &TeacherAccount,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<ImportBatch> {
        let rows = self.parser.parse_students(file_name, bytes)?;
        let batch = ImportBatch {
            id: uuid::Uuid::new_v4().simple().to_string(),
            teacher_id: teacher.id.as_str().to_string(),
            teacher_name: teacher.real_name.clone(),
            file_name: file_name.to_string(),
            status: ImportStatus::Pending,
            rows,
            review_note: String::new(),
            reviewed_by: None,
            reviewed_at: None,
            created_at: Utc::now(),
            school_id: None,
        };
        self.imports.insert(&batch).await?;
        Ok(batch)
    }

    pub async fn list_mine(&self, teacher: &TeacherAccount) -> DomainResult<Vec<ImportBatch>> {
        self.imports.list_by_teacher(teacher.id.as_str(), 50).await
    }

    /// 管理员：批次列表（默认全部，可按状态过滤）。
    pub async fn list_for_admin(
        &self,
        status: Option<ImportStatus>,
    ) -> DomainResult<Vec<ImportBatch>> {
        self.imports.list_by_status(status, 100).await
    }

    /// 管理员审批：批准 → 学生行入库；拒绝 → 只改状态。
    pub async fn review(
        &self,
        admin: &TeacherAccount,
        batch_id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<ImportBatch> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        let batch = self
            .imports
            .find(batch_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if batch.status != ImportStatus::Pending {
            return Err(DomainError::conflict("这个批次已经处理过了"));
        }
        let note = note.trim();
        if note.chars().count() > 200 {
            return Err(DomainError::invalid("审批备注最长 200 字"));
        }
        if approve {
            // 教师送审的班级归该科任老师；管理员自导的归全校（owner=None）
            let owner = if batch.teacher_id == admin.id.as_str() {
                None
            } else {
                Some(batch.teacher_id.as_str())
            };
            self.students.upsert_many(&batch.rows, owner).await?;
        }
        let status = if approve {
            ImportStatus::Approved
        } else {
            ImportStatus::Rejected
        };
        self.imports
            .set_status(batch_id, status, admin.id.as_str(), note)
            .await?;
        self.imports
            .find(batch_id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    /// 小管理员在本校直接导入学生：Excel 不必填学校，统一写入授权学校。
    pub async fn school_import(
        &self,
        admin: &TeacherAccount,
        school_id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<ImportBatch> {
        let scope = self.school_scope(admin, school_id).await?;
        let school_id = scope.school_id().ok_or(DomainError::Forbidden)?;
        let mut rows = self.parser.parse_students(file_name, bytes)?;
        self.validate_school_rows(&rows, school_id).await?;
        for row in &mut rows {
            row.school = school_id.to_string();
        }
        self.students
            .upsert_many_for_school(school_id, &rows, None)
            .await?;
        let now = Utc::now();
        let batch = ImportBatch {
            id: uuid::Uuid::new_v4().simple().to_string(),
            teacher_id: admin.id.as_str().to_string(),
            teacher_name: admin.real_name.clone(),
            file_name: file_name.to_string(),
            status: ImportStatus::Approved,
            rows,
            review_note: "本校小管理员直接导入".to_string(),
            reviewed_by: Some(admin.id.as_str().to_string()),
            reviewed_at: Some(now),
            created_at: now,
            school_id: Some(school_id.to_string()),
        };
        self.imports.insert(&batch).await?;
        Ok(batch)
    }

    pub async fn list_school_imports(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        status: Option<ImportStatus>,
    ) -> DomainResult<Vec<ImportBatch>> {
        let scope = self.school_scope(account, school_id).await?;
        let school_id = scope.school_id().ok_or(DomainError::Forbidden)?;
        self.imports.list_by_school(school_id, status, 100).await
    }

    pub async fn list_school_students(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(i64, Vec<Student>)> {
        let scope = self.school_scope(account, school_id).await?;
        let school_id = scope.school_id().ok_or(DomainError::Forbidden)?;
        self.students
            .list_in_school(school_id, keyword, limit.clamp(1, 200), offset.max(0))
            .await
    }

    pub async fn delete_school_students(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        ids: &[i64],
    ) -> DomainResult<u64> {
        let scope = self.school_scope(account, school_id).await?;
        let school_id = scope.school_id().ok_or(DomainError::Forbidden)?;
        if ids.len() > 500 {
            return Err(DomainError::invalid("一次最多删除 500 条"));
        }
        self.students.delete_in_school(school_id, ids).await
    }

    pub async fn list_school_classes(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<Vec<domain::class::SchoolClass>> {
        let scope = self.school_scope(account, school_id).await?;
        let school_id = scope.school_id().ok_or(DomainError::Forbidden)?;
        self.classes.list_in_school(school_id, None).await
    }

    /// 管理员自己上传：必须选择有效学校，解析后按学校立即入库。
    pub async fn import_direct(
        &self,
        admin: &TeacherAccount,
        school_id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<ImportBatch> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        let school = SchoolId::new(school_id)?;
        let school = self
            .memberships
            .find_school(&school)
            .await?
            .filter(|school| school.is_active())
            .ok_or(DomainError::invalid("请选择有效学校"))?;
        let rows = self.parser.parse_students(file_name, bytes)?;
        for row in &rows {
            let supplied = row.school.trim();
            if !supplied.is_empty() && supplied != school_id && supplied != school.name() {
                return Err(DomainError::invalid(format!(
                    "第「{}」行：学校列与所选学校不符",
                    row.student_no
                )));
            }
        }
        self.students
            .upsert_many_for_school(school_id, &rows, None)
            .await?;
        let now = Utc::now();
        let batch = ImportBatch {
            id: uuid::Uuid::new_v4().simple().to_string(),
            teacher_id: admin.id.as_str().to_string(),
            teacher_name: admin.real_name.clone(),
            file_name: file_name.to_string(),
            status: ImportStatus::Approved,
            rows,
            review_note: "管理员直接导入".to_string(),
            reviewed_by: Some(admin.id.as_str().to_string()),
            reviewed_at: Some(now),
            created_at: now,
            school_id: None,
        };
        self.imports.insert(&batch).await?;
        Ok(batch)
    }

    /// 本校教师可查看行政班，用于留级申请选择目标班级；不能跨校或查看兴趣班。
    pub async fn list_teacher_school_classes(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<Vec<domain::class::SchoolClass>> {
        if account.role != Role::Teacher || account.approval != ApprovalStatus::Approved {
            return Err(DomainError::Forbidden);
        }
        let school = SchoolId::new(school_id)?;
        let membership = self
            .memberships
            .find(&school, account.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !membership.is_active() || !membership.has_active_role(SchoolRole::Teacher) {
            return Err(DomainError::Forbidden);
        }
        Ok(self
            .classes
            .list_in_school(school_id, None)
            .await?
            .into_iter()
            .filter(|c| c.class_type == "homeroom")
            .collect())
    }

    /// 管理员：按学校、原始入学年份和行政班导出学生名册。
    pub async fn export_students(
        &self,
        school_id: Option<&str>,
        enrollment_year: Option<i32>,
        class_id: Option<&str>,
    ) -> DomainResult<Vec<Student>> {
        self.students
            .export_students(school_id, enrollment_year, class_id, 5000)
            .await
    }

    /// 小管理员：只能导出授权学校内符合条件的学生名册。
    pub async fn export_school_students(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        enrollment_year: Option<i32>,
        class_id: Option<&str>,
    ) -> DomainResult<Vec<Student>> {
        let scope = self.school_scope(account, school_id).await?;
        let school_id = scope.school_id().ok_or(DomainError::Forbidden)?;
        self.students
            .export_students_in_school(school_id, enrollment_year, class_id, 5000)
            .await
    }

    /// 管理员：浏览学生库。
    pub async fn list_students(
        &self,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(i64, Vec<Student>)> {
        let limit = limit.clamp(1, 200);
        let offset = offset.max(0);
        self.students.list(keyword, limit, offset).await
    }

    /// 管理员：按主键删除学生（纠错）。
    pub async fn delete_students(&self, ids: &[i64]) -> DomainResult<u64> {
        if ids.len() > 500 {
            return Err(DomainError::invalid("一次最多删除 500 条"));
        }
        self.students.delete(ids).await
    }

    /// 教师为本校学生提交留级特批申请；申请期间不修改学生档案。
    pub async fn apply_retention(
        &self,
        teacher: &TeacherAccount,
        school_id: &str,
        student_id: i64,
        target_cohort: i32,
        target_class_id: &str,
        reason: &str,
    ) -> DomainResult<RetentionApplication> {
        self.submit_retention(
            teacher,
            school_id,
            RetentionStudentRef::Id(student_id),
            target_cohort,
            target_class_id,
            reason,
        )
        .await
    }

    /// 教师按本校学号申请，学号只在服务端解析，避免暴露内部学生主键。
    pub async fn apply_retention_by_no(
        &self,
        teacher: &TeacherAccount,
        school_id: &str,
        student_no: &str,
        target_cohort: i32,
        target_class_id: &str,
        reason: &str,
    ) -> DomainResult<RetentionApplication> {
        self.submit_retention(
            teacher,
            school_id,
            RetentionStudentRef::No(student_no),
            target_cohort,
            target_class_id,
            reason,
        )
        .await
    }

    async fn submit_retention(
        &self,
        teacher: &TeacherAccount,
        school_id: &str,
        student: RetentionStudentRef<'_>,
        target_cohort: i32,
        target_class_id: &str,
        reason: &str,
    ) -> DomainResult<RetentionApplication> {
        if teacher.role != Role::Teacher || teacher.approval != ApprovalStatus::Approved {
            return Err(DomainError::Forbidden);
        }
        let (student_id, student_no) = match student {
            RetentionStudentRef::Id(id) => (Some(id), None),
            RetentionStudentRef::No(no) => (None, Some(no)),
        };
        let school = SchoolId::new(school_id)?;
        let membership = self
            .memberships
            .find(&school, teacher.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !membership.is_active() || !membership.has_active_role(SchoolRole::Teacher) {
            return Err(DomainError::Forbidden);
        }
        let student = if let Some(id) = student_id {
            self.students.find_student(id).await?
        } else {
            let no = student_no.unwrap_or_default().trim();
            if no.is_empty() || no.chars().count() > 32 {
                return Err(DomainError::invalid("学生学号必填且最长 32 字"));
            }
            self.students.find_student_by_no(school_id, no).await?
        }
        .filter(|s| s.school_id.as_deref() == Some(school_id))
        .ok_or(DomainError::invalid("学生不存在或不属于所选学校"))?;
        let student_id = student.id;
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > 500 {
            return Err(DomainError::invalid("留级原因必填且最长 500 字"));
        }
        let class = self
            .classes
            .find(target_class_id)
            .await?
            .ok_or(DomainError::invalid("目标班级不存在"))?;
        if class.school_id.as_deref() != Some(school_id) || class.class_type != "homeroom" {
            return Err(DomainError::invalid("目标班级不是本校行政班"));
        }
        let now = Utc::now();
        let app = RetentionApplication {
            id: 0,
            student_id,
            student_no: String::new(),
            student_name: String::new(),
            school_id: school_id.to_string(),
            applicant_id: teacher.id.as_str().to_string(),
            applicant_name: teacher.real_name.clone(),
            reason: reason.to_string(),
            current_cohort: 0,
            target_cohort,
            target_class_id: target_class_id.to_string(),
            target_class_name: class.class_name.clone(),
            status: domain::student::RetentionStatus::Pending,
            reviewer_id: None,
            reviewer_name: None,
            review_note: String::new(),
            reviewed_at: None,
            applied_cohort: None,
            created_at: now,
        };
        // 当前届别和学生号从数据库锁定读取，不能信任客户端。
        let app = self.prepare_retention_application(app).await?;
        self.students.create_retention_application(&app).await?;
        self.list_school_retention(school_id, 200)
            .await?
            .into_iter()
            .find(|x| {
                x.student_id == student_id
                    && x.applicant_id == teacher.id.as_str()
                    && x.status == domain::student::RetentionStatus::Pending
            })
            .ok_or(DomainError::internal("申请已写入但读取失败"))
    }

    async fn prepare_retention_application(
        &self,
        mut app: RetentionApplication,
    ) -> DomainResult<RetentionApplication> {
        // 先取学生当前届别；仓储会在同一事务内再次锁定并校验，防止并发漂移。
        let student = self
            .students
            .find_student(app.student_id)
            .await?
            .filter(|s| s.school_id.as_deref() == Some(app.school_id.as_str()))
            .ok_or(DomainError::NotFound)?;
        app.current_cohort = student.effective_cohort_year();
        app.student_no = student.row.student_no;
        app.student_name = student.row.student_name;
        if app.target_cohort >= app.current_cohort {
            return Err(DomainError::invalid("留级目标届别必须早于当前届别"));
        }
        Ok(app)
    }

    pub async fn list_teacher_retention(
        &self,
        teacher: &TeacherAccount,
    ) -> DomainResult<Vec<RetentionApplication>> {
        self.students
            .list_retention_by_applicant(teacher.id.as_str(), 200)
            .await
    }

    pub async fn list_school_retention(
        &self,
        school_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<RetentionApplication>> {
        self.students
            .list_retention_by_school(school_id, limit)
            .await
    }

    pub async fn list_school_retention_for_admin(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<Vec<RetentionApplication>> {
        self.school_scope(account, school_id).await?;
        self.students.list_retention_by_school(school_id, 200).await
    }

    pub async fn list_admin_retention(&self) -> DomainResult<Vec<RetentionApplication>> {
        self.students.list_retention_all(200).await
    }

    pub async fn review_retention(
        &self,
        admin: &TeacherAccount,
        application_id: i64,
        approve: bool,
        note: &str,
    ) -> DomainResult<RetentionApplication> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        let note = note.trim();
        if note.chars().count() > 200 {
            return Err(DomainError::invalid("审批备注最长 200 字"));
        }
        self.students
            .review_retention_application(
                application_id,
                admin.id.as_str(),
                &admin.real_name,
                approve,
                note,
            )
            .await
    }

    /// 管理员：删除导入批次记录（不动已入库学生）。
    pub async fn delete_batch(&self, batch_id: &str) -> DomainResult<()> {
        self.imports.delete(batch_id).await
    }

    /// 班级列表：owner 为 Some 时只列该科任老师的班级；None 列全部（管理员）。
    pub async fn list_classes(
        &self,
        owner: Option<&str>,
    ) -> DomainResult<Vec<domain::class::SchoolClass>> {
        self.classes.list(owner).await
    }

    /// 某门课程已挂的教学班（只返回当前教师名下的班级）。
    pub async fn list_course_classes(
        &self,
        course_id: &str,
        owner: &str,
    ) -> DomainResult<Vec<domain::class::SchoolClass>> {
        self.classes.list_for_course(course_id, owner).await
    }

    /// 把教师自己名下的活跃班级挂到课程。
    pub async fn attach_course_class(
        &self,
        course_id: &str,
        class_id: &str,
        owner: &str,
    ) -> DomainResult<()> {
        self.classes.link_course(course_id, class_id, owner).await
    }

    /// 从课程移出一个教学班。
    pub async fn detach_course_class(
        &self,
        course_id: &str,
        class_id: &str,
        owner: &str,
    ) -> DomainResult<()> {
        self.classes.unlink_course(course_id, class_id, owner).await
    }

    /// 后台清扫：到期班级置 expired 并解绑学生。返回 (过期班级数, 解绑学生数)。
    pub async fn sweep_classes(&self) -> DomainResult<(u64, u64)> {
        self.classes.sweep_expired().await
    }

    /// 管理员按班级上传 Excel 重调成员：到期班级会开启新的活跃周期再绑定。
    pub async fn update_class_members(
        &self,
        admin: &TeacherAccount,
        class_id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<(u64, String)> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        let class = self
            .classes
            .find(class_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let rows = self.parser.parse_students(file_name, bytes)?;
        if rows.is_empty() {
            return Err(DomainError::invalid("Excel 里没有学生行"));
        }
        // 同名同年同 owner 取/建活跃班级（已到期则新周期）
        let active_id = self
            .classes
            .ensure_active(
                &class.class_name,
                class.enrollment_year,
                class.owner_id.as_deref(),
            )
            .await?;
        let n = self.students.upsert_many_bound(&rows, &active_id).await?;
        Ok((n, active_id))
    }

    /// 平台管理员指派/取消班主任（teacher_id 传 None 或空串表示取消）。
    pub async fn admin_set_head_teacher(
        &self,
        admin: &TeacherAccount,
        class_id: &str,
        teacher_id: Option<&str>,
    ) -> DomainResult<domain::class::SchoolClass> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        self.apply_head_teacher(class_id, teacher_id).await
    }

    /// 本校小管理员指派/取消班主任：班级必须属于本校。
    pub async fn school_set_head_teacher(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        class_id: &str,
        teacher_id: Option<&str>,
    ) -> DomainResult<domain::class::SchoolClass> {
        let _ = self.school_scope(account, school_id).await?;
        let class = self
            .classes
            .find(class_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if class.school_id.as_deref() != Some(school_id) {
            return Err(DomainError::NotFound);
        }
        self.apply_head_teacher(class_id, teacher_id).await
    }

    async fn apply_head_teacher(
        &self,
        class_id: &str,
        teacher_id: Option<&str>,
    ) -> DomainResult<domain::class::SchoolClass> {
        let class = self
            .classes
            .find(class_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if class.status != domain::class::ClassStatus::Active {
            return Err(DomainError::invalid("班级已到期，不能指派班主任"));
        }
        let tid = teacher_id.map(str::trim).filter(|s| !s.is_empty());
        if let Some(tid) = tid {
            let school_id = class
                .school_id
                .as_deref()
                .ok_or_else(|| DomainError::invalid("该班级未归属学校，不能指派班主任"))?;
            let briefs = self.classes.list_school_teachers(school_id).await?;
            if !briefs.iter().any(|b| b.user_id == tid) {
                return Err(DomainError::invalid("只能指派本校在职教师担任班主任"));
            }
        }
        let ok = self.classes.set_head_teacher(&class.id, tid).await?;
        if !ok {
            return Err(DomainError::NotFound);
        }
        self.classes
            .find(&class.id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    /// 本校可被指派为班主任的教师下拉选项：平台管理员/本校在职成员可读。
    pub async fn list_school_teachers(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<Vec<domain::class::TeacherBrief>> {
        if account.role == Role::Admin {
            return self.classes.list_school_teachers(school_id).await;
        }
        let m = self
            .memberships
            .find(&SchoolId::new(school_id)?, account.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !m.is_active() {
            return Err(DomainError::Forbidden);
        }
        self.classes.list_school_teachers(school_id).await
    }

    /// 可挂到自己课程的候选班级（放开 owner 限制后）：本人名下 + 所属学校在职教师/小管理员所在学校的全部活跃班级。
    pub async fn list_attachable_classes(
        &self,
        account: &TeacherAccount,
    ) -> DomainResult<Vec<domain::class::SchoolClass>> {
        let mut map = std::collections::BTreeMap::new();
        for c in self.classes.list(Some(account.id.as_str())).await? {
            map.insert(c.id.clone(), c);
        }
        if account.role == Role::Admin {
            for c in self.classes.list(None).await? {
                map.insert(c.id.clone(), c);
            }
        }
        for m in self
            .memberships
            .list_active_for_user(account.id.as_str())
            .await?
        {
            let privileged = m.has_active_role(SchoolRole::Teacher)
                || m.has_active_role(SchoolRole::SchoolAdmin);
            if !privileged {
                continue;
            }
            for c in self
                .classes
                .list_in_school(m.school_id().as_str(), None)
                .await?
            {
                if c.status == domain::class::ClassStatus::Active {
                    map.insert(c.id.clone(), c);
                }
            }
        }
        Ok(map
            .into_values()
            .filter(|c| c.status == domain::class::ClassStatus::Active)
            .collect())
    }
}

//! 管理员 Excel 批量导入教师：工号 / 姓名 / 学校 / 初始密码。
//! 管理员导入即信任，直接 APPROVED；已存在的工号跳过不覆盖。
//! 表格解析走 domain 的 SheetParser 端口，本层不碰文件格式。

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use domain::error::DomainResult;
use domain::ports::{PasswordHasher, SheetParser};
use domain::repository::TeacherRepository;
use domain::school_membership::{SchoolId, SchoolRole};
use domain::school_membership_port::SchoolMembershipRepository;
use domain::student::ImportScope;
use domain::user::{ApprovalStatus, Role, TeacherAccount, UserId};

/// 初始密码列留空时用的统一口令（导入结果里会提醒教师首次登录后修改）
pub const DEFAULT_TEACHER_PASSWORD: &str = "ChangeMe@BeforeUse1";

pub struct TeacherImportService {
    teachers: Arc<dyn TeacherRepository>,
    hasher: Arc<dyn PasswordHasher>,
    parser: Arc<dyn SheetParser>,
    memberships: Arc<dyn SchoolMembershipRepository>,
}

#[derive(Debug, Clone)]
pub struct TeacherImportReport {
    pub created: Vec<String>,
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
    pub used_default_password: bool,
}

impl TeacherImportService {
    pub fn new(
        teachers: Arc<dyn TeacherRepository>,
        hasher: Arc<dyn PasswordHasher>,
        parser: Arc<dyn SheetParser>,
        memberships: Arc<dyn SchoolMembershipRepository>,
    ) -> Self {
        Self {
            teachers,
            hasher,
            parser,
            memberships,
        }
    }

    async fn school_scope(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> domain::error::DomainResult<ImportScope> {
        // 学校作用域接口只允许本校小管理员，平台大管理员走原 admin 接口。
        if account.role != Role::Teacher {
            return Err(domain::error::DomainError::Forbidden);
        }
        if account.role != Role::Teacher || account.approval != ApprovalStatus::Approved {
            return Err(domain::error::DomainError::Forbidden);
        }
        let school = SchoolId::new(school_id)?;
        if !self
            .memberships
            .find_school(&school)
            .await?
            .map(|s| s.is_active())
            .unwrap_or(false)
        {
            return Err(domain::error::DomainError::Forbidden);
        }
        let member = self
            .memberships
            .find(&school, account.id.as_str())
            .await?
            .ok_or(domain::error::DomainError::Forbidden)?;
        if !member.is_active()
            || !member.has_active_role(SchoolRole::SchoolAdmin)
            || !member.has_active_role(SchoolRole::Teacher)
        {
            return Err(domain::error::DomainError::Forbidden);
        }
        Ok(ImportScope::School(school_id.to_string()))
    }

    /// 平台管理员导入也必须明确选择有效学校，避免写成本校未知成员。
    pub async fn import(
        &self,
        school_id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<TeacherImportReport> {
        let school = SchoolId::new(school_id)?;
        let school = self
            .memberships
            .find_school(&school)
            .await?
            .filter(|school| school.is_active())
            .ok_or(domain::error::DomainError::invalid("请选择有效学校"))?;
        let rows = self.parser.parse_teachers(file_name, bytes)?;
        for row in &rows {
            let supplied = row.school.trim();
            if !supplied.is_empty() && supplied != school_id && supplied != school.name() {
                return Err(domain::error::DomainError::invalid(format!(
                    "第「{}」行：学校列与所选学校不符",
                    row.user_id
                )));
            }
        }
        self.import_scoped(ImportScope::School(school_id.to_string()), file_name, bytes)
            .await
    }

    /// 小管理员只能把教师导入自己学校，并加入本校 teacher 成员。
    pub async fn school_import(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<TeacherImportReport> {
        let scope = self.school_scope(account, school_id).await?;
        self.import_scoped(scope, file_name, bytes).await
    }

    async fn import_scoped(
        &self,
        scope: ImportScope,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<TeacherImportReport> {
        let mut rows = self.parser.parse_teachers(file_name, bytes)?;
        if let ImportScope::School(school_id) = &scope {
            let school = self
                .memberships
                .find_school(&SchoolId::new(school_id)?)
                .await?
                .ok_or(domain::error::DomainError::NotFound)?;
            for row in &mut rows {
                if !row.school.trim().is_empty()
                    && row.school.trim() != school_id
                    && row.school.trim() != school.name()
                    && !row.school.trim().eq_ignore_ascii_case(school_id)
                {
                    return Err(domain::error::DomainError::invalid(format!(
                        "第「{}」行：学校列与本校不符，请留空或填写本校",
                        row.user_id
                    )));
                }
                row.school = school.name().to_string();
            }
        }
        let mut report = TeacherImportReport {
            created: Vec::new(),
            skipped: Vec::new(),
            errors: Vec::new(),
            used_default_password: false,
        };
        for r in rows {
            let imported_role = match r.imported_role() {
                Ok(role) => role,
                Err(e) => {
                    report.errors.push(format!("{}：{e}", r.user_id));
                    continue;
                }
            };
            // 小管理员可导入本校教师/学生；实习生属于平台级临时身份，
            // 仅允许平台大管理员导入并设置使用期限。
            if imported_role == Role::Intern && matches!(scope, ImportScope::School(_)) {
                report
                    .errors
                    .push(format!("{}：实习生只能由平台大管理员导入", r.user_id));
                continue;
            }
            let expires_at = if imported_role == Role::Intern {
                match parse_intern_expiry(&r.access_expires_at) {
                    Ok(value) => Some(value),
                    Err(e) => {
                        report.errors.push(format!("{}：{e}", r.user_id));
                        continue;
                    }
                }
            } else {
                None
            };
            // 小管理员不能通过表格学校列写入他校，统一覆盖为授权学校。
            if let ImportScope::School(school_id) = &scope {
                if !r.school.trim().is_empty()
                    && !r.school.trim().eq_ignore_ascii_case(school_id.as_str())
                {
                    // 学校列填写展示名也允许，但必须等于学校租户的展示名。
                    let sid = SchoolId::new(school_id)?;
                    let school = self
                        .memberships
                        .find_school(&sid)
                        .await?
                        .ok_or(domain::error::DomainError::NotFound)?;
                    if r.school.trim() != school.name() {
                        report
                            .errors
                            .push(format!("{}：学校列与本校不符", r.user_id));
                        continue;
                    }
                }
            }
            let id = UserId::new(&r.user_id)?;
            if self.teachers.find_by_id(&id).await?.is_some() {
                report.skipped.push(r.user_id);
                continue;
            }
            let pwd = if r.password.is_empty() {
                report.used_default_password = true;
                DEFAULT_TEACHER_PASSWORD.to_string()
            } else {
                r.password.clone()
            };
            let hash = self.hasher.hash(&pwd)?;
            let name = if r.real_name.is_empty() {
                r.user_id.clone()
            } else {
                r.real_name.clone()
            };
            let school_name = match &scope {
                ImportScope::PlatformWide => r.school.clone(),
                ImportScope::School(sid) => {
                    let school_id = SchoolId::new(sid)?;
                    self.memberships
                        .find_school(&school_id)
                        .await?
                        .ok_or(domain::error::DomainError::NotFound)?
                        .name()
                        .to_string()
                }
            };
            let account = match TeacherAccount::imported(
                id.clone(),
                name,
                school_name,
                hash,
                imported_role,
                expires_at,
            ) {
                Ok(account) => account,
                Err(e) => {
                    report.errors.push(format!("{}：{e}", r.user_id));
                    continue;
                }
            };
            if let Err(e) = self.teachers.insert(&account).await {
                report.errors.push(format!("{}：{e}", r.user_id));
                continue;
            }
            // 管理员导入即信任，免注册审批
            if let Err(e) = self
                .teachers
                .set_approval(&id, ApprovalStatus::Approved)
                .await
            {
                report.errors.push(format!("{}：批准失败 {e}", r.user_id));
                continue;
            }
            if let ImportScope::School(school_id) = &scope {
                let sid = SchoolId::new(school_id)?;
                if self.memberships.find(&sid, id.as_str()).await?.is_none() {
                    if let Err(e) = self.memberships.add_member(&sid, id.as_str()).await {
                        report
                            .errors
                            .push(format!("{}：加入本校失败 {e}", r.user_id));
                        continue;
                    }
                }
                if let Err(e) = self
                    .memberships
                    .change_role(
                        &sid,
                        id.as_str(),
                        SchoolRole::Teacher,
                        true,
                        "school-admin-import",
                        "小管理员导入本校教师",
                    )
                    .await
                {
                    report
                        .errors
                        .push(format!("{}：授予本校教师角色失败 {e}", r.user_id));
                    continue;
                }
            }
            report.created.push(r.user_id);
        }
        Ok(report)
    }
}

/// Excel 日期统一按 UTC 解析，结束日 23:59:59 失效，避免时区造成提前/延后一天。
fn parse_intern_expiry(raw: &str) -> DomainResult<chrono::DateTime<Utc>> {
    let raw = raw.trim();
    let date = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map_err(|_| domain::error::DomainError::invalid("使用期限格式应为 YYYY-MM-DD"))?;
    let end = date
        .and_hms_opt(23, 59, 59)
        .ok_or_else(|| domain::error::DomainError::invalid("使用期限无效"))?;
    Utc.from_utc_datetime(&end)
        .checked_add_signed(chrono::Duration::seconds(1))
        .ok_or_else(|| domain::error::DomainError::invalid("使用期限超出支持范围"))
}

//! 课程转让用例：教师发起、管理员审批；批准后才变更课程归属。

use std::sync::Arc;

use chrono::Utc;
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::platform_capability_port::PlatformCapabilityRepository;
use domain::repository::{CourseRepository, TeacherRepository, TransferRepository};
use domain::transfer::{CourseTransfer, TransferStatus};
use domain::user::{ApprovalStatus, Role, TeacherAccount, UserId};

use crate::school_access::SchoolAccess;

pub struct TransferService {
    courses: Arc<dyn CourseRepository>,
    teachers: Arc<dyn TeacherRepository>,
    transfers: Arc<dyn TransferRepository>,
    qualifications: Arc<dyn PlatformCapabilityRepository>,
    school_access: Arc<SchoolAccess>,
}

impl TransferService {
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        teachers: Arc<dyn TeacherRepository>,
        transfers: Arc<dyn TransferRepository>,
        qualifications: Arc<dyn PlatformCapabilityRepository>,
        school_access: Arc<SchoolAccess>,
    ) -> Self {
        Self {
            courses,
            teachers,
            transfers,
            qualifications,
            school_access,
        }
    }

    /// 已审批教师名录（选接收方），排除自己。
    pub async fn directory(&self, me: &TeacherAccount) -> DomainResult<Vec<TeacherAccount>> {
        let list = self.teachers.list_approved(500).await?;
        Ok(list
            .into_iter()
            .filter(|t| t.id.as_str() != me.id.as_str())
            .collect())
    }

    /// 教师发起转让：校验归属 / 接收方 / 重复待审。
    pub async fn request(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        to_teacher: &str,
        note: &str,
    ) -> DomainResult<CourseTransfer> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        let to_id = UserId::new(to_teacher)?;
        if to_id.as_str() == teacher.id.as_str() {
            return Err(DomainError::invalid("不能转让给自己"));
        }
        let target = self
            .teachers
            .find_by_id(&to_id)
            .await?
            .ok_or(DomainError::invalid("接收教师不存在"))?;
        if target.role != Role::Teacher || target.approval != ApprovalStatus::Approved {
            return Err(DomainError::invalid("接收方必须是已审批通过的教师"));
        }
        let subject = domain::platform_capability::validate_subject(&course.subject)?;
        if !self
            .qualifications
            .has_subject(to_id.as_str(), &subject)
            .await?
        {
            return Err(DomainError::invalid("接收教师不具备该课程的学科资格"));
        }
        if self.transfers.pending_for_course(course_id).await? {
            return Err(DomainError::conflict("这门课已有一条待审批的转让申请"));
        }
        let note = note.trim();
        if note.chars().count() > 200 {
            return Err(DomainError::invalid("转让说明最长 200 字"));
        }
        let t = CourseTransfer {
            id: uuid::Uuid::new_v4().simple().to_string(),
            course_id: course_id.to_string(),
            course_title: course.title.clone(),
            from_teacher: teacher.id.as_str().to_string(),
            from_name: teacher.real_name.clone(),
            to_teacher: to_id.as_str().to_string(),
            to_name: target.real_name.clone(),
            status: TransferStatus::Pending,
            note: note.to_string(),
            review_note: String::new(),
            reviewed_by: None,
            reviewed_at: None,
            created_at: Utc::now(),
        };
        self.transfers.insert(&t).await?;
        Ok(t)
    }

    pub async fn list_mine(&self, teacher: &TeacherAccount) -> DomainResult<Vec<CourseTransfer>> {
        self.transfers
            .list_by_teacher(teacher.id.as_str(), 50)
            .await
    }

    pub async fn list_for_admin(
        &self,
        status: Option<TransferStatus>,
    ) -> DomainResult<Vec<CourseTransfer>> {
        self.transfers.list_by_status(status, 100).await
    }

    pub async fn list_for_school(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        status: Option<TransferStatus>,
    ) -> DomainResult<Vec<CourseTransfer>> {
        let sid = self.school_access.require_admin(account, school_id).await?;
        self.transfers
            .list_by_school(sid.as_str(), status, 500)
            .await
    }

    async fn teacher_in_school(
        &self,
        school_id: &domain::school_membership::SchoolId,
        user_id: &str,
    ) -> DomainResult<bool> {
        Ok(self
            .school_access
            .memberships
            .find(school_id, user_id)
            .await?
            .map(|m| {
                m.is_active() && m.has_active_role(domain::school_membership::SchoolRole::Teacher)
            })
            .unwrap_or(false))
    }

    pub async fn review_for_school(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<CourseTransfer> {
        let sid = self.school_access.require_admin(account, school_id).await?;
        let transfer = self
            .transfers
            .find(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !self.teacher_in_school(&sid, &transfer.from_teacher).await?
            || !self.teacher_in_school(&sid, &transfer.to_teacher).await?
        {
            return Err(DomainError::Forbidden);
        }
        self.review_inner(account, id, approve, note).await
    }

    /// 管理员审批：批准 → 变更课程归属；拒绝 → 只改状态。
    pub async fn review(
        &self,
        admin: &TeacherAccount,
        id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<CourseTransfer> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        self.review_inner(admin, id, approve, note).await
    }

    async fn review_inner(
        &self,
        admin: &TeacherAccount,
        id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<CourseTransfer> {
        let t = self
            .transfers
            .find(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if t.status != TransferStatus::Pending {
            return Err(DomainError::conflict("这条转让申请已经处理过了"));
        }
        let note = note.trim();
        if note.chars().count() > 200 {
            return Err(DomainError::invalid("审批备注最长 200 字"));
        }
        if approve {
            let cid = CourseId::new(&t.course_id)?;
            let course = self
                .courses
                .find(&cid)
                .await?
                .ok_or(DomainError::conflict("课程已不存在，无法转让"))?;
            if course.teacher_id.as_str() != t.from_teacher {
                return Err(DomainError::conflict("课程归属已变化，请拒绝后重新发起"));
            }
            let to_id = UserId::new(&t.to_teacher)?;
            let target = self
                .teachers
                .find_by_id(&to_id)
                .await?
                .ok_or(DomainError::conflict("接收教师已不存在，无法批准"))?;
            if target.role != Role::Teacher || target.approval != ApprovalStatus::Approved {
                return Err(DomainError::conflict("接收教师当前未获审批，无法批准"));
            }
            let subject = domain::platform_capability::validate_subject(&course.subject)?;
            if !self
                .qualifications
                .has_subject(to_id.as_str(), &subject)
                .await?
            {
                return Err(DomainError::conflict(
                    "接收教师当前不具备该课程学科资格，无法批准",
                ));
            }
            self.transfers
                .approve_and_transfer(id, &t.from_teacher, to_id.as_str(), admin.id.as_str(), note)
                .await?;
        } else {
            self.transfers
                .set_status(id, TransferStatus::Rejected, admin.id.as_str(), note)
                .await?;
        }
        self.transfers.find(id).await?.ok_or(DomainError::NotFound)
    }
}

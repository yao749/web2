use std::sync::Arc;

use domain::{
    error::{DomainError, DomainResult},
    platform_capability::{validate_subject, PlatformCapability, TeacherSubjectApplication},
    platform_capability_port::PlatformCapabilityRepository,
    user::{Role, TeacherAccount},
};

/// 显式管理教师学科资格及平台模块能力，不按角色、姓名或课程自动授权。
pub struct PlatformCapabilityService {
    repository: Arc<dyn PlatformCapabilityRepository>,
    memberships: Arc<dyn domain::school_membership_port::SchoolMembershipRepository>,
}

impl PlatformCapabilityService {
    pub fn new(
        repository: Arc<dyn PlatformCapabilityRepository>,
        memberships: Arc<dyn domain::school_membership_port::SchoolMembershipRepository>,
    ) -> Self {
        Self {
            repository,
            memberships,
        }
    }

    async fn require_school_admin(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<()> {
        if actor.role != Role::Teacher || actor.approval != domain::user::ApprovalStatus::Approved {
            return Err(DomainError::Forbidden);
        }
        let school = domain::school_membership::SchoolId::new(school_id)?;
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
            .find(&school, actor.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !membership.is_active()
            || !membership.has_active_role(domain::school_membership::SchoolRole::SchoolAdmin)
        {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    fn assert_admin(actor: &TeacherAccount) -> DomainResult<()> {
        if actor.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    pub async fn list_catalog(&self) -> DomainResult<Vec<PlatformCapability>> {
        self.repository.list_catalog().await
    }

    pub async fn list_teacher(&self, teacher_id: &str) -> DomainResult<serde_json::Value> {
        let id = domain::user::UserId::new(teacher_id)?;
        let grants = self.repository.list_teacher_grants(id.as_str()).await?;
        let subjects = self.repository.list_teacher_subjects(id.as_str()).await?;
        Ok(
            serde_json::json!({"teacher_id": id.as_str(), "capabilities": grants, "subjects": subjects}),
        )
    }

    pub async fn submit_subject_application(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
        subject: &str,
        reason: &str,
    ) -> DomainResult<i64> {
        if actor.role != Role::Teacher {
            return Err(DomainError::Forbidden);
        }
        let subject = validate_subject(subject)?;
        let reason = reason.trim();
        if reason.chars().count() < 3 || reason.chars().count() > 500 {
            return Err(DomainError::invalid("申请说明须为 3 至 500 个字"));
        }
        let school = domain::school_membership::SchoolId::new(school_id)?;
        let member = self
            .memberships
            .find(&school, actor.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !member.is_active()
            || !member.has_active_role(domain::school_membership::SchoolRole::Teacher)
        {
            return Err(DomainError::Forbidden);
        }
        self.repository
            .submit_subject_application(actor.id.as_str(), school.as_str(), &subject, reason)
            .await
    }

    pub async fn my_subject_applications(
        &self,
        actor: &TeacherAccount,
    ) -> DomainResult<Vec<TeacherSubjectApplication>> {
        if actor.role != Role::Teacher {
            return Err(DomainError::Forbidden);
        }
        self.repository
            .list_my_subject_applications(actor.id.as_str())
            .await
    }

    pub async fn school_subject_applications(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectApplication>> {
        self.require_school_admin(actor, school_id).await?;
        self.repository
            .list_school_subject_applications(school_id)
            .await
    }

    pub async fn review_subject_application(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
        application_id: i64,
        approve: bool,
        note: &str,
    ) -> DomainResult<()> {
        self.require_school_admin(actor, school_id).await?;
        if application_id <= 0 || note.chars().count() > 500 {
            return Err(DomainError::invalid("申请编号或审批备注无效"));
        }
        self.repository
            .review_subject_application(
                application_id,
                school_id,
                actor.id.as_str(),
                approve,
                note.trim(),
            )
            .await
    }

    pub async fn set_school_subject(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
        teacher_id: &str,
        subject: &str,
        qualified: bool,
    ) -> DomainResult<()> {
        self.require_school_admin(actor, school_id).await?;
        let id = domain::user::UserId::new(teacher_id)?;
        let subject = validate_subject(subject)?;
        self.repository
            .set_school_subject(
                school_id,
                id.as_str(),
                &subject,
                qualified,
                actor.id.as_str(),
            )
            .await
    }

    pub async fn list_school_subjects(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
        teacher_id: &str,
    ) -> DomainResult<Vec<domain::platform_capability::TeacherSubjectQualification>> {
        self.require_school_admin(actor, school_id).await?;
        let id = domain::user::UserId::new(teacher_id)?;
        self.repository
            .list_school_teacher_subjects(school_id, id.as_str())
            .await
    }

    pub async fn set_capability(
        &self,
        actor: &TeacherAccount,
        teacher_id: &str,
        key: &str,
        granted: bool,
    ) -> DomainResult<()> {
        Self::assert_admin(actor)?;
        let id = domain::user::UserId::new(teacher_id)?;
        let cap = PlatformCapability::new(key, key)?;
        self.repository
            .set_capability(id.as_str(), &cap.key, granted, actor.id.as_str())
            .await
    }

    pub async fn set_subject(
        &self,
        actor: &TeacherAccount,
        teacher_id: &str,
        subject: &str,
        qualified: bool,
    ) -> DomainResult<()> {
        Self::assert_admin(actor)?;
        let id = domain::user::UserId::new(teacher_id)?;
        let subject = validate_subject(subject)?;
        self.repository
            .set_subject(id.as_str(), &subject, qualified, actor.id.as_str())
            .await
    }

    pub async fn set_oj_identity(
        &self,
        actor: &TeacherAccount,
        teacher_id: &str,
        oj_user: Option<&str>,
    ) -> DomainResult<()> {
        Self::assert_admin(actor)?;
        let platform_id = domain::user::UserId::new(teacher_id)?;
        let oj_id = oj_user.map(domain::user::UserId::new).transpose()?;
        self.repository
            .set_oj_identity(
                platform_id.as_str(),
                oj_id.as_ref().map(|id| id.as_str()),
                actor.id.as_str(),
            )
            .await
    }

    pub async fn list_oj_identity(
        &self,
        actor: &TeacherAccount,
        teacher_id: &str,
    ) -> DomainResult<serde_json::Value> {
        Self::assert_admin(actor)?;
        let id = domain::user::UserId::new(teacher_id)?;
        let oj_user_id = self.repository.list_oj_identity(id.as_str()).await?;
        Ok(serde_json::json!({"platform_teacher_id": id.as_str(), "oj_user_id": oj_user_id}))
    }

    pub async fn resolve_oj_identity(
        &self,
        platform_user: &str,
        role: &str,
    ) -> DomainResult<String> {
        if role == "TEACHER" && !self.has_programming_access(platform_user).await? {
            return Err(DomainError::Forbidden);
        }
        self.repository
            .resolve_oj_identity(platform_user, role)
            .await
    }

    pub async fn has_subject(&self, teacher_id: &str, subject: &str) -> DomainResult<bool> {
        let id = domain::user::UserId::new(teacher_id)?;
        let subject = validate_subject(subject)?;
        self.repository.has_subject(id.as_str(), &subject).await
    }

    /// 编程平台只对同时具备信息技术学科资格与编程能力的教师开放。
    /// 授权存储异常时按拒绝处理，不能退化成“只校验角色”或“只校验能力”。
    pub async fn has_programming_access(&self, teacher_id: &str) -> DomainResult<bool> {
        let id = domain::user::UserId::new(teacher_id)?;
        if !self
            .repository
            .has_subject(id.as_str(), PlatformCapability::PROGRAMMING_SUBJECT)
            .await?
        {
            return Ok(false);
        }
        self.repository
            .grant_for(id.as_str(), PlatformCapability::PROGRAMMING)
            .await
    }

    pub async fn has_capability(&self, teacher_id: &str, key: &str) -> DomainResult<bool> {
        let id = domain::user::UserId::new(teacher_id)?;
        let cap = PlatformCapability::new(key, key)?;
        self.repository.grant_for(id.as_str(), &cap.key).await
    }
}

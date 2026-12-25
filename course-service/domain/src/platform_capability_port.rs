use async_trait::async_trait;

use crate::error::DomainResult;
use crate::platform_capability::{
    PlatformCapability, TeacherCapabilityGrant, TeacherSubjectApplication,
    TeacherSubjectQualification,
};

/// 教师学科资质与平台能力授权端口。仅表达持久化边界，不耦合 SQL/API。
#[async_trait]
pub trait PlatformCapabilityRepository: Send + Sync {
    async fn list_catalog(&self) -> DomainResult<Vec<PlatformCapability>>;
    async fn list_teacher_grants(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherCapabilityGrant>>;
    async fn list_teacher_subjects(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectQualification>>;
    /// 当前有效学科资格是否存在；由课程创建、改科目、转让等用例共用。
    async fn has_subject(&self, teacher_id: &str, subject: &str) -> DomainResult<bool>;
    async fn submit_subject_application(
        &self,
        teacher_id: &str,
        school_id: &str,
        subject: &str,
        reason: &str,
    ) -> DomainResult<i64>;
    async fn list_my_subject_applications(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectApplication>>;
    async fn list_school_subject_applications(
        &self,
        school_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectApplication>>;
    async fn review_subject_application(
        &self,
        application_id: i64,
        school_id: &str,
        reviewer_id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<()>;
    async fn set_school_subject(
        &self,
        school_id: &str,
        teacher_id: &str,
        subject: &str,
        qualified: bool,
        actor_id: &str,
    ) -> DomainResult<()>;
    async fn list_school_teacher_subjects(
        &self,
        school_id: &str,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectQualification>>;
    async fn set_capability(
        &self,
        teacher_id: &str,
        capability_key: &str,
        granted: bool,
        actor: &str,
    ) -> DomainResult<()>;
    async fn set_subject(
        &self,
        teacher_id: &str,
        subject: &str,
        qualified: bool,
        actor: &str,
    ) -> DomainResult<()>;
    async fn grant_for(&self, teacher_id: &str, capability_key: &str) -> DomainResult<bool>;
    async fn resolve_oj_identity(&self, platform_user: &str, role: &str) -> DomainResult<String>;
    async fn set_oj_identity(
        &self,
        platform_user: &str,
        oj_user: Option<&str>,
        actor: &str,
    ) -> DomainResult<()>;
    async fn list_oj_identity(&self, platform_user: &str) -> DomainResult<Option<String>>;
}

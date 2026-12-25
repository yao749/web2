use async_trait::async_trait;

use crate::{
    error::DomainResult,
    school::School,
    school_membership::{SchoolId, SchoolMembership, SchoolRole},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchoolAdminApplicationStatus {
    Pending,
    Approved,
    Rejected,
}

impl SchoolAdminApplicationStatus {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SchoolAdminApplication {
    pub application_id: i64,
    pub school_id: String,
    pub user_id: String,
    pub user_name: Option<String>,
    pub school_name: String,
    pub status: SchoolAdminApplicationStatus,
    pub reason: String,
    pub review_note: String,
    pub created_at: chrono::NaiveDateTime,
}

/// Persistence boundary for the teacher-application/admin-review workflow.
/// Approval must atomically claim the pending request, enforce the school-admin
/// cap, and grant the role; all transitions append audit history.
#[async_trait]
pub trait SchoolMembershipRepository: Send + Sync {
    async fn find_school(&self, school_id: &SchoolId) -> DomainResult<Option<School>>;

    /// List schools for the platform admin console, ordered by school_id.
    async fn list_schools(&self) -> DomainResult<Vec<School>>;

    /// Insert a new school; implementations translate a duplicate key into a
    /// Conflict so callers can distinguish "already exists" from storage errors.
    async fn insert_school(&self, school: &School) -> DomainResult<()>;

    /// Verify a global user exists before binding it to a school. Returns false
    /// when the account is absent; storage failures remain errors.
    async fn user_exists(&self, user_id: &str) -> DomainResult<bool>;

    /// Create an active member. Duplicate (school_id, user_id) is a Conflict.
    /// Idempotent callers should check `find` first. Active status is required
    /// so the platform admin can immediately grant roles (including appointing
    /// school admins) without a separate approval step.
    async fn add_member(&self, school_id: &SchoolId, user_id: &str) -> DomainResult<()>;

    async fn find(
        &self,
        school_id: &SchoolId,
        user_id: &str,
    ) -> DomainResult<Option<SchoolMembership>>;

    /// Active memberships for a user. Callers resolving AI tenancy must reject
    /// ambiguous multi-school accounts instead of choosing a school silently.
    async fn list_active_for_user(&self, user_id: &str) -> DomainResult<Vec<SchoolMembership>>;

    /// Number of members holding an active role in this school.
    /// Counting is part of the same transaction as `change_role` so an admin cap
    /// cannot be exceeded by concurrent grants.
    async fn count_active_role(&self, school_id: &SchoolId, role: SchoolRole) -> DomainResult<i64>;

    async fn change_role(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        role: SchoolRole,
        grant: bool,
        actor_id: &str,
        reason: &str,
    ) -> DomainResult<()>;

    /// Paginated member list for the school console. Implementations must filter by
    /// the given school only; authorization of the caller happens in the use case.
    /// Returns the page together with the total count of rows matching the same
    /// filter, so pagination and "共 N 人" share one query snapshot. Without this,
    /// a keyword search would show a filtered page but a school-wide total.
    async fn list_members(
        &self,
        school_id: &SchoolId,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(Vec<SchoolMembership>, i64)>;

    async fn submit_school_admin_application(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        reason: &str,
    ) -> DomainResult<i64>;
    async fn list_school_admin_applications(
        &self,
        status: SchoolAdminApplicationStatus,
    ) -> DomainResult<Vec<SchoolAdminApplication>>;
    /// List only applications submitted by this user; never fetch a global queue
    /// and filter it in the application layer.
    async fn list_school_admin_applications_for_user(
        &self,
        user_id: &str,
    ) -> DomainResult<Vec<SchoolAdminApplication>>;
    async fn review_school_admin_application(
        &self,
        application_id: i64,
        reviewer_id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<()>;

    /// 平台主管理员特批的学校管理能力；不等同于 school_admin 角色。
    async fn has_school_capability(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        capability_key: &str,
    ) -> DomainResult<bool>;

    /// 仅平台主管理员可调用；与目标校 school_admin 校验、审计在同一事务完成。
    async fn set_school_capability(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        capability_key: &str,
        grant: bool,
        actor_id: &str,
        reason: &str,
    ) -> DomainResult<()>;

    async fn list_capability_grants(
        &self,
        school_id: &SchoolId,
        capability_key: &str,
    ) -> DomainResult<Vec<String>>;
}

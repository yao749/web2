use async_trait::async_trait;
use chrono::NaiveDateTime;

use crate::error::DomainResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginIpWhitelistStatus {
    Pending,
    Approved,
    Rejected,
}

impl LoginIpWhitelistStatus {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoginIpWhitelistEntry {
    pub entry_id: i64,
    pub school_id: String,
    pub school_name: String,
    pub ip_cidr: String,
    pub reason: String,
    pub status: LoginIpWhitelistStatus,
    pub requested_by: String,
    pub requested_by_name: String,
    pub reviewed_by: Option<String>,
    pub reviewed_by_name: String,
    pub reviewed_at: Option<NaiveDateTime>,
    pub review_note: String,
    pub created_at: NaiveDateTime,
}

#[async_trait]
pub trait LoginIpWhitelistRepository: Send + Sync {
    async fn list_for_school(&self, school_id: &str) -> DomainResult<Vec<LoginIpWhitelistEntry>>;
    async fn list_all(
        &self,
        status: Option<LoginIpWhitelistStatus>,
    ) -> DomainResult<Vec<LoginIpWhitelistEntry>>;
    async fn submit_application(
        &self,
        school_id: &str,
        ip_cidr: &str,
        reason: &str,
        requested_by: &str,
    ) -> DomainResult<i64>;
    async fn review(
        &self,
        entry_id: i64,
        reviewer_id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<()>;
    async fn direct_add(
        &self,
        school_id: &str,
        ip_cidr: &str,
        reason: &str,
        admin_id: &str,
    ) -> DomainResult<i64>;
    async fn remove(&self, entry_id: i64, actor_id: &str, note: &str) -> DomainResult<()>;
    async fn list_approved_rules(&self) -> DomainResult<Vec<String>>;
}

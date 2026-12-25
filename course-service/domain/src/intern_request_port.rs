use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::error::DomainResult;
use crate::intern_request::{InternRequest, InternRequestKind};
use crate::user::UserId;

#[async_trait]
pub trait InternRequestRepository: Send + Sync {
    /// 每账号最多一条待审批申请；重复提交返回已有申请。
    async fn request(
        &self,
        user_id: &UserId,
        kind: InternRequestKind,
        reason: &str,
        requested_expires_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> DomainResult<InternRequest>;
    async fn my_requests(&self, user_id: &UserId) -> DomainResult<Vec<InternRequest>>;
    async fn list_requests(
        &self,
        status: Option<&str>,
        school: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<InternRequest>>;
    async fn find_request(&self, id: i64) -> DomainResult<Option<InternRequest>>;
    async fn reject(
        &self,
        id: i64,
        reviewer: &str,
        note: Option<&str>,
        now: DateTime<Utc>,
    ) -> DomainResult<()>;
    /// 审批和账号角色/期限更新在同一事务完成，锁申请后锁账号，防重复审批。
    async fn approve(
        &self,
        id: i64,
        reviewer: &str,
        note: Option<&str>,
        approved_expires_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> DomainResult<()>;
}

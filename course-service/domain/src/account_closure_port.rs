use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::account_closure::{AccountClosureRequest, AccountDataSummary, PendingFileCleanup};
use crate::error::DomainResult;
use crate::user::UserId;

#[async_trait]
pub trait AccountClosureRepository: Send + Sync {
    /// 同一账号最多一条 PENDING 申请；重复提交返回已有申请。
    async fn request_closure(
        &self,
        user_id: &UserId,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<AccountClosureRequest>;
    async fn my_requests(&self, user_id: &UserId) -> DomainResult<Vec<AccountClosureRequest>>;
    async fn find_request(&self, request_id: u64) -> DomainResult<Option<AccountClosureRequest>>;
    async fn list_requests(
        &self,
        status: Option<&str>,
        school: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<AccountClosureRequest>>;

    async fn data_summary(&self, user_id: &UserId) -> DomainResult<AccountDataSummary>;
    /// 审批、吊销会话、删除私有资料、匿名化账号和登记待删文件在同一事务完成。
    async fn reject_request(
        &self,
        request_id: u64,
        reviewer: &str,
        note: Option<&str>,
        now: DateTime<Utc>,
    ) -> DomainResult<()>;

    async fn approve_and_cleanup(
        &self,
        request_id: u64,
        reviewer: &str,
        note: Option<&str>,
        now: DateTime<Utc>,
    ) -> DomainResult<AccountDataSummary>;
    /// 管理员直接注销；必要时先创建申请，再在同一事务内完成全部清理。
    async fn close_and_cleanup(
        &self,
        user_id: &UserId,
        reviewer: &str,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<AccountDataSummary>;
    async fn claim_pending_file(&self) -> DomainResult<Option<PendingFileCleanup>>;
    async fn complete_pending_file(&self, id: u64) -> DomainResult<()>;
    async fn fail_pending_file(&self, id: u64, error: &str) -> DomainResult<()>;
}

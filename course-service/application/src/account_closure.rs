use std::sync::Arc;

use chrono::Utc;
use domain::account_closure::{AccountClosureRequest, AccountDataSummary};
use domain::account_closure_port::AccountClosureRepository;
use domain::error::{DomainError, DomainResult};
use domain::file::RelativePath;
use domain::ports::FileStore;
use domain::repository::TeacherRepository;
use domain::user::{Role, TeacherAccount, UserId};

/// 教师申请注销、平台管理员审批/直接注销，以及账号私有资料清理。
pub struct AccountClosureService {
    teachers: Arc<dyn TeacherRepository>,
    closures: Arc<dyn AccountClosureRepository>,
    store: Arc<dyn FileStore>,
}

impl AccountClosureService {
    pub fn new(
        teachers: Arc<dyn TeacherRepository>,
        closures: Arc<dyn AccountClosureRepository>,
        store: Arc<dyn FileStore>,
    ) -> Self {
        Self {
            teachers,
            closures,
            store,
        }
    }

    fn require_platform_admin(actor: &TeacherAccount) -> DomainResult<()> {
        if actor.role != Role::Admin || actor.account_closed {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    pub async fn request(&self, teacher: &TeacherAccount, reason: &str) -> DomainResult<()> {
        teacher.ensure_access_active(Utc::now())?;
        Self::validate_reason(reason)?;
        self.closures
            .request_closure(&teacher.id, Self::validate_reason(reason)?, Utc::now())
            .await?;
        Ok(())
    }

    pub async fn my_requests(
        &self,
        teacher: &TeacherAccount,
    ) -> DomainResult<Vec<AccountClosureRequest>> {
        self.closures.my_requests(&teacher.id).await
    }

    pub async fn list(
        &self,
        admin: &TeacherAccount,
        status: Option<&str>,
        school: Option<&str>,
    ) -> DomainResult<Vec<AccountClosureRequest>> {
        Self::require_platform_admin(admin)?;
        let status = status.map(str::trim).filter(|s| !s.is_empty());
        if let Some(status) = status {
            if !matches!(status, "PENDING" | "APPROVED" | "REJECTED") {
                return Err(DomainError::invalid("注销申请状态无效"));
            }
        }
        self.closures.list_requests(status, school, 200).await
    }

    pub async fn review(
        &self,
        admin: &TeacherAccount,
        id: u64,
        approve: bool,
        note: Option<&str>,
    ) -> DomainResult<()> {
        Self::require_platform_admin(admin)?;
        let note = note.map(str::trim).filter(|s| !s.is_empty());
        if note.map(|n| n.chars().count() > 500).unwrap_or(false) {
            return Err(DomainError::invalid("审批备注不能超过 500 个字"));
        }
        let target = self
            .closures
            .find_request(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let target_id = UserId::new(&target.user_id)?;
        let target = self
            .teachers
            .find_by_id(&target_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        Self::validate_target(&target, admin)?;
        if !approve {
            // 拒绝路径由仓储原子校验 PENDING，避免重复审批。
            self.closures
                .reject_request(id, admin.id.as_str(), note, Utc::now())
                .await?;
            return Ok(());
        }
        let summary = self
            .closures
            .approve_and_cleanup(id, admin.id.as_str(), note, Utc::now())
            .await?;
        self.remove_files(&target_id, &summary).await;
        Ok(())
    }

    /// 先展示统计，再由管理员显式确认执行；注销不可撤销。
    pub async fn preview(
        &self,
        admin: &TeacherAccount,
        user_id: &str,
    ) -> DomainResult<AccountDataSummary> {
        Self::require_platform_admin(admin)?;
        let id = UserId::new(user_id)?;
        let target = self
            .teachers
            .find_by_id(&id)
            .await?
            .ok_or(DomainError::NotFound)?;
        Self::validate_target(&target, admin)?;
        if target.account_closed {
            return Err(DomainError::conflict("该账号已注销"));
        }
        self.closures.data_summary(&id).await
    }

    /// 平台大管理员可直接注销；不依赖教师是否提交过申请。
    pub async fn close_directly(
        &self,
        admin: &TeacherAccount,
        user_id: &str,
        reason: &str,
    ) -> DomainResult<AccountDataSummary> {
        Self::require_platform_admin(admin)?;
        let reason = Self::validate_reason(reason)?;
        let id = UserId::new(user_id)?;
        let target = self
            .teachers
            .find_by_id(&id)
            .await?
            .ok_or(DomainError::NotFound)?;
        Self::validate_target(&target, admin)?;
        if target.account_closed {
            return Err(DomainError::conflict("该账号已注销"));
        }
        let summary = self
            .closures
            .close_and_cleanup(&id, admin.id.as_str(), reason, Utc::now())
            .await?;
        self.remove_files(&id, &summary).await;
        Ok(summary)
    }

    /// 管理员手动重试遗留文件，也供后台补偿任务调用。
    pub async fn retry_file_cleanup(&self, admin: &TeacherAccount) -> DomainResult<i64> {
        Self::require_platform_admin(admin)?;
        let mut deleted = 0;
        for _ in 0..100 {
            let Some(item) = self.closures.claim_pending_file().await? else {
                break;
            };
            let Some(user_id) = UserId::new(&item.user_id).ok() else {
                self.closures
                    .fail_pending_file(item.id, "账号标识无效")
                    .await?;
                continue;
            };
            match RelativePath::new(&item.path) {
                Ok(path) => match self.store.remove(&path).await {
                    Ok(()) => {
                        self.closures.complete_pending_file(item.id).await?;
                        deleted += 1;
                    }
                    Err(error) => {
                        let message = format!("{error}");
                        tracing::warn!(%user_id, path = %item.path, %error, "注销文件重试删除失败");
                        self.closures.fail_pending_file(item.id, &message).await?;
                    }
                },
                Err(error) => {
                    let message = format!("{error}");
                    self.closures.fail_pending_file(item.id, &message).await?;
                }
            }
        }
        Ok(deleted)
    }

    fn validate_reason(reason: &str) -> DomainResult<&str> {
        let reason = reason.trim();
        if reason.chars().count() < 5 || reason.chars().count() > 500 {
            return Err(DomainError::invalid("注销原因需为 5~500 个字"));
        }
        Ok(reason)
    }

    fn validate_target(target: &TeacherAccount, admin: &TeacherAccount) -> DomainResult<()> {
        if target.role == Role::Admin || target.id == admin.id {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    async fn remove_files(&self, user_id: &UserId, summary: &AccountDataSummary) {
        for raw in &summary.files_to_delete {
            let path = match RelativePath::new(raw) {
                Ok(path) => path,
                Err(error) => {
                    tracing::error!(%user_id, path = %raw, %error, "注销文件路径无效");
                    continue;
                }
            };
            if let Err(error) = self.store.remove(&path).await {
                tracing::error!(%user_id, path = %path, %error, "注销后文件删除失败，已保留补偿记录");
            }
        }
    }
}

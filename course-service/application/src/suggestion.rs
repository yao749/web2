//! 教师建议用例：提交、查看自己的记录、管理员列表与标记处理。

use std::sync::Arc;

use chrono::Utc;
use domain::error::{DomainError, DomainResult};
use domain::repository::SuggestionRepository;
use domain::suggestion::{
    normalize_category, normalize_recipient_scope, normalize_status, TeacherSuggestion,
    RECIPIENT_SCHOOL_ADMIN, STATUS_HANDLED, STATUS_PENDING,
};
use domain::user::TeacherAccount;

use crate::school_access::SchoolAccess;

pub const MAX_SUGGESTIONS: i64 = 200;

pub struct SuggestionService {
    suggestions: Arc<dyn SuggestionRepository>,
    school_access: Arc<SchoolAccess>,
}

impl SuggestionService {
    pub fn new(
        suggestions: Arc<dyn SuggestionRepository>,
        school_access: Arc<SchoolAccess>,
    ) -> Self {
        Self {
            suggestions,
            school_access,
        }
    }

    pub async fn submit(
        &self,
        teacher: &TeacherAccount,
        category: &str,
        content: &str,
        school_id: Option<&str>,
        recipient_scope: &str,
    ) -> DomainResult<TeacherSuggestion> {
        let recipient_scope = normalize_recipient_scope(recipient_scope)?;
        let school_id = self
            .school_access
            .resolve_teacher_school(teacher, school_id)
            .await?;
        let now = Utc::now();
        let content = content.trim().to_string();
        let suggestion = TeacherSuggestion {
            id: uuid::Uuid::new_v4().simple().to_string(),
            teacher_id: teacher.id.as_str().to_string(),
            teacher_name: if teacher.real_name.trim().is_empty() {
                teacher.id.as_str().to_string()
            } else {
                teacher.real_name.trim().to_string()
            },
            category: normalize_category(category),
            content,
            status: STATUS_PENDING.to_string(),
            created_at: now,
            updated_at: now,
            handled_at: None,
            school_id: Some(school_id.as_str().to_string()),
            recipient_scope,
            platform_admin_read_at: None,
            school_admin_read_at: None,
        };
        suggestion.validate()?;
        self.suggestions.insert(&suggestion).await?;
        Ok(suggestion)
    }

    pub async fn list_mine(
        &self,
        teacher: &TeacherAccount,
    ) -> DomainResult<(Vec<TeacherSuggestion>, i64)> {
        let list = self
            .suggestions
            .list_by_teacher(teacher.id.as_str(), MAX_SUGGESTIONS)
            .await?;
        let pending = self
            .suggestions
            .count_by_teacher_status(teacher.id.as_str(), STATUS_PENDING)
            .await?;
        Ok((list, pending))
    }

    /// status 为 None 或 "all" 时返回全部；否则按 PENDING / HANDLED 过滤。
    pub async fn admin_list(
        &self,
        status: Option<String>,
    ) -> DomainResult<(Vec<TeacherSuggestion>, i64)> {
        let filter = match status.as_deref() {
            None | Some("") | Some("all") | Some("ALL") => None,
            Some(raw) => Some(normalize_status(raw)?),
        };
        let list = self
            .suggestions
            .list_for_platform_admin(filter.as_deref(), MAX_SUGGESTIONS)
            .await?;
        self.suggestions
            .mark_platform_admin_read(Utc::now())
            .await?;
        let unread = self.suggestions.count_unread_for_platform_admin().await?;
        Ok((list, unread))
    }

    /// 侧边栏轻量查询，不拉取反馈正文，也不把未读标记为已读。
    pub async fn admin_unread_count(&self) -> DomainResult<i64> {
        self.suggestions.count_unread_for_platform_admin().await
    }

    pub async fn school_unread_count(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<i64> {
        self.school_access.require_admin(account, school_id).await?;
        self.suggestions.count_unread_in_school(school_id).await
    }

    pub async fn school_list(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        status: Option<String>,
    ) -> DomainResult<(Vec<TeacherSuggestion>, i64)> {
        self.school_access.require_admin(account, school_id).await?;
        let filter = match status.as_deref() {
            None | Some("") | Some("all") | Some("ALL") => None,
            Some(raw) => Some(normalize_status(raw)?),
        };
        let list = self
            .suggestions
            .list_for_school_admin(school_id, filter.as_deref(), MAX_SUGGESTIONS)
            .await?;
        self.suggestions
            .mark_school_admin_read(school_id, Utc::now())
            .await?;
        let unread = self.suggestions.count_unread_in_school(school_id).await?;
        Ok((list, unread))
    }

    pub async fn set_school_status(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        id: &str,
        status: &str,
    ) -> DomainResult<TeacherSuggestion> {
        self.school_access.require_admin(account, school_id).await?;
        let existing = self
            .suggestions
            .find(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if existing.school_id.as_deref() != Some(school_id)
            || existing.recipient_scope != RECIPIENT_SCHOOL_ADMIN
        {
            return Err(DomainError::Forbidden);
        }
        self.set_status(id, status).await
    }

    pub async fn set_platform_status(
        &self,
        id: &str,
        status: &str,
    ) -> DomainResult<TeacherSuggestion> {
        let existing = self
            .suggestions
            .find(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        use domain::suggestion::RECIPIENT_PLATFORM_ADMIN;
        if existing.recipient_scope != RECIPIENT_PLATFORM_ADMIN {
            return Err(DomainError::Forbidden);
        }
        self.set_status(id, status).await
    }

    pub async fn set_status(&self, id: &str, status: &str) -> DomainResult<TeacherSuggestion> {
        let next = normalize_status(status)?;
        let mut suggestion = self
            .suggestions
            .find(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let now = Utc::now();
        suggestion.status = next.clone();
        suggestion.updated_at = now;
        suggestion.handled_at = if next == STATUS_HANDLED {
            Some(now)
        } else {
            None
        };
        suggestion.validate()?;
        // 状态变化后接收方需要重新关注，尤其是“重新打开”应恢复未读红点。
        self.suggestions.clear_read_for_status(id).await?;
        if !self
            .suggestions
            .update_status(id, &next, suggestion.handled_at, now)
            .await?
        {
            return Err(DomainError::NotFound);
        }
        Ok(suggestion)
    }
}

//! 教师建议：教师提交给管理员的站内建议/反馈。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

pub const STATUS_PENDING: &str = "PENDING";
pub const STATUS_HANDLED: &str = "HANDLED";

/// 接收对象。两条接收通道相互隔离，历史建议只归平台管理员。
pub const RECIPIENT_PLATFORM_ADMIN: &str = "PLATFORM_ADMIN";
pub const RECIPIENT_SCHOOL_ADMIN: &str = "SCHOOL_ADMIN";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeacherSuggestion {
    pub id: String,
    pub teacher_id: String,
    pub teacher_name: String,
    pub category: String,
    pub content: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub handled_at: Option<DateTime<Utc>>,
    /// 提交人所属学校；None 为历史建议，仅平台管理员可见。
    pub school_id: Option<String>,
    /// 接收对象：SCHOOL_ADMIN 或 PLATFORM_ADMIN。
    pub recipient_scope: String,
    /// 大管理员已读时间；None 表示接收范围内尚未阅读。
    pub platform_admin_read_at: Option<DateTime<Utc>>,
    /// 小管理员已读时间；None 表示接收范围内尚未阅读。
    pub school_admin_read_at: Option<DateTime<Utc>>,
}

impl TeacherSuggestion {
    pub const MAX_CONTENT_CHARS: usize = 2000;

    pub fn validate(&self) -> DomainResult<()> {
        if self.content.trim().is_empty() {
            return Err(DomainError::invalid("建议内容不能为空"));
        }
        if self.content.chars().count() > Self::MAX_CONTENT_CHARS {
            return Err(DomainError::invalid(format!(
                "建议内容不能超过 {} 个字",
                Self::MAX_CONTENT_CHARS
            )));
        }
        if self.category.trim().is_empty() || self.category.chars().count() > 20 {
            return Err(DomainError::invalid("建议分类不合法"));
        }
        if self.teacher_name.trim().is_empty() || self.teacher_name.chars().count() > 80 {
            return Err(DomainError::invalid("提交人姓名不合法"));
        }
        normalize_status(&self.status)?;
        normalize_recipient_scope(&self.recipient_scope)?;
        if self.recipient_scope == RECIPIENT_SCHOOL_ADMIN && self.school_id.is_none() {
            return Err(DomainError::invalid("提交给学校管理员的建议必须关联学校"));
        }
        Ok(())
    }
}

/// 分类固定为四类，未知值归入“其他”，避免前端传任意文本。
pub fn normalize_category(raw: &str) -> String {
    match raw.trim() {
        "功能建议" | "feature" => "功能建议".to_string(),
        "课程与教学" | "teaching" => "课程与教学".to_string(),
        "使用问题" | "issue" => "使用问题".to_string(),
        _ => "其他".to_string(),
    }
}

/// 接收对象由服务端校验，禁止前端传入任意值。
pub fn normalize_recipient_scope(raw: &str) -> DomainResult<String> {
    match raw.trim().to_ascii_uppercase().as_str() {
        RECIPIENT_PLATFORM_ADMIN => Ok(RECIPIENT_PLATFORM_ADMIN.to_string()),
        RECIPIENT_SCHOOL_ADMIN | "SCHOOL" => Ok(RECIPIENT_SCHOOL_ADMIN.to_string()),
        _ => Err(DomainError::invalid("建议接收对象不合法")),
    }
}

pub fn normalize_status(raw: &str) -> DomainResult<String> {
    match raw.trim().to_ascii_uppercase().as_str() {
        STATUS_PENDING => Ok(STATUS_PENDING.to_string()),
        STATUS_HANDLED => Ok(STATUS_HANDLED.to_string()),
        _ => Err(DomainError::invalid("建议状态不合法")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipient_scope_is_allowlisted() {
        assert_eq!(
            normalize_recipient_scope(" school_admin ").unwrap(),
            RECIPIENT_SCHOOL_ADMIN
        );
        assert_eq!(
            normalize_recipient_scope("PLATFORM_ADMIN").unwrap(),
            RECIPIENT_PLATFORM_ADMIN
        );
        assert!(normalize_recipient_scope("EVERYONE").is_err());
        assert!(normalize_recipient_scope("").is_err());
    }
}

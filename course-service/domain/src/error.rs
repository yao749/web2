use thiserror::Error;

/// 领域错误：只描述业务语义，不含 HTTP 状态码、SQL 细节。
/// 由 interfaces 层统一映射成 HTTP 响应。
#[derive(Debug, Error)]
pub enum DomainError {
    #[error("{0}")]
    Invalid(String),
    #[error("未找到")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("未登录或登录已失效")]
    Unauthorized,
    #[error("账号已在另一台设备登录，当前设备已下线")]
    SessionKicked,
    #[error("工号或口令不正确")]
    BadCredentials,
    #[error("{0}")]
    TooManyRequests(String),
    #[error("没有权限执行该操作")]
    Forbidden,
    #[error("内部错误：{0}")]
    Internal(String),
}

impl DomainError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        DomainError::Invalid(msg.into())
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        DomainError::Conflict(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        DomainError::Internal(msg.into())
    }
}

pub type DomainResult<T> = Result<T, DomainError>;

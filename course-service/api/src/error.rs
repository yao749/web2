use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use domain::error::DomainError;
use serde_json::json;

/// HTTP 错误：把领域错误映射成状态码 + 统一 JSON。
pub struct ApiError(pub DomainError);

impl From<DomainError> for ApiError {
    fn from(e: DomainError) -> Self {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self.0 {
            DomainError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid"),
            DomainError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            DomainError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            DomainError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            DomainError::SessionKicked => (StatusCode::UNAUTHORIZED, "session_kicked"),
            DomainError::BadCredentials => (StatusCode::UNAUTHORIZED, "bad_credentials"),
            DomainError::TooManyRequests(_) => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests"),
            DomainError::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            DomainError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!("内部错误: {}", self.0);
        }
        (
            status,
            Json(json!({ "error": self.0.to_string(), "code": code })),
        )
            .into_response()
    }
}

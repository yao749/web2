use axum::async_trait;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use crate::error::ApiError;
use crate::state::AppState;
use domain::error::DomainError;
use domain::user::{Role, TeacherAccount};

/// 从 `Authorization: Bearer <token>` 里取出当前账号，不限角色。
/// 用于 `/api/auth/me`，让学生端也能恢复自己的会话。
pub struct CurrentUser(pub TeacherAccount);

#[async_trait]
impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let token = header.strip_prefix("Bearer ").unwrap_or("").trim();
        if token.is_empty() {
            return Err(ApiError(DomainError::Unauthorized));
        }
        let account = state.auth.current(token).await.map_err(ApiError)?;
        if account.approval != domain::user::ApprovalStatus::Approved {
            return Err(ApiError(DomainError::Forbidden));
        }
        Ok(CurrentUser(account))
    }
}

/// 取当前账号 + 本次会话 sid，用于“登录设备”列表标记当前设备。
pub struct CurrentSession {
    pub account: TeacherAccount,
    pub session_id: String,
}

#[async_trait]
impl FromRequestParts<AppState> for CurrentSession {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let token = header.strip_prefix("Bearer ").unwrap_or("").trim();
        if token.is_empty() {
            return Err(ApiError(DomainError::Unauthorized));
        }
        let (account, session_id) = state.auth.current_session(token).await.map_err(ApiError)?;
        Ok(CurrentSession {
            account,
            session_id,
        })
    }
}

/// 可选学生身份：学生端业务接口（作答/考试/讨论/查分）用。
/// - 没带 token → `None`，保留匿名自报学号的兼容通道（未注册旁听）；
/// - 带了 token 但失效/被踢 → 直接 401，前端据此清会话，不能降级成匿名冒名；
/// - 带了有效 token 但不是学生 → 直接 403，绝不回退请求体身份。
///
/// 带有效学生 token 时，handler 一律以账号里的学号姓名为准，忽略请求体自报。
pub struct OptionalStudent(pub Option<TeacherAccount>);

#[async_trait]
impl FromRequestParts<AppState> for OptionalStudent {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let token = header.strip_prefix("Bearer ").unwrap_or("").trim();
        if token.is_empty() {
            // 严格模式：全员有账号后关闭匿名自报通道，未登录直接拒绝
            if state.require_student_login {
                return Err(ApiError(DomainError::Unauthorized));
            }
            return Ok(OptionalStudent(None));
        }
        let account = state.auth.current(token).await.map_err(ApiError)?;
        if account.role == Role::Student {
            Ok(OptionalStudent(Some(account)))
        } else {
            Err(ApiError(DomainError::Forbidden))
        }
    }
}

/// 从 `Authorization: Bearer <token>` 里取出教师/管理员身份。
pub struct Teacher(pub TeacherAccount);

#[async_trait]
impl FromRequestParts<AppState> for Teacher {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let CurrentUser(account) = CurrentUser::from_request_parts(parts, state).await?;
        // 学生 token 不能访问教师/管理员接口（班级、课程管理、上传等）。
        if !account.role.can_manage_courses() {
            return Err(ApiError(DomainError::Forbidden));
        }
        Ok(Teacher(account))
    }
}

/// 管理员身份（role = ADMIN），用于教师注册审批。
pub struct Admin(pub TeacherAccount);

#[async_trait]
impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Teacher(account) = Teacher::from_request_parts(parts, state).await?;
        if account.role != Role::Admin {
            return Err(ApiError(DomainError::Forbidden));
        }
        Ok(Admin(account))
    }
}

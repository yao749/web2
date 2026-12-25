use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::{Admin, Teacher};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct ClosureReason {
    pub reason: String,
}

#[derive(Deserialize)]
pub struct ClosureReview {
    pub approve: bool,
    pub note: Option<String>,
}

#[derive(Deserialize)]
pub struct ClosureListQuery {
    pub status: Option<String>,
    pub school: Option<String>,
}

pub async fn request(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Json(input): Json<ClosureReason>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.account_closures.request(&account, &input.reason).await?;
    Ok(Json(
        serde_json::json!({"ok": true, "message": "注销申请已提交，等待管理员审批"}),
    ))
}

pub async fn my_requests(
    State(st): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<serde_json::Value>, ApiError> {
    let requests = st.account_closures.my_requests(&account).await?;
    Ok(Json(serde_json::json!({"requests": requests})))
}

pub async fn list(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Query(query): Query<ClosureListQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let requests = st
        .account_closures
        .list(&admin, query.status.as_deref(), query.school.as_deref())
        .await?;
    Ok(Json(serde_json::json!({"requests": requests})))
}

pub async fn review(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<u64>,
    Json(input): Json<ClosureReview>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.account_closures
        .review(&admin, id, input.approve, input.note.as_deref())
        .await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

pub async fn preview(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(user_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let summary = st.account_closures.preview(&admin, &user_id).await?;
    Ok(Json(serde_json::json!({"summary": summary})))
}

pub async fn retry_file_cleanup(
    State(st): State<AppState>,
    Admin(admin): Admin,
) -> Result<Json<serde_json::Value>, ApiError> {
    let deleted = st.account_closures.retry_file_cleanup(&admin).await?;
    Ok(Json(serde_json::json!({"ok": true, "deleted": deleted})))
}

pub async fn close_directly(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(user_id): Path<String>,
    Json(input): Json<ClosureReason>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let summary = st
        .account_closures
        .close_directly(&admin, &user_id, &input.reason)
        .await?;
    Ok(Json(serde_json::json!({"ok": true, "summary": summary})))
}

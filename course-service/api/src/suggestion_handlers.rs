//! 教师建议 HTTP 接口：教师提交/查看，管理员查看/标记处理。

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use domain::suggestion::TeacherSuggestion;

use crate::error::ApiError;
use crate::middleware::{Admin, Teacher};
use crate::state::AppState;

fn suggestion_json(s: &TeacherSuggestion) -> Value {
    json!({
        "id": s.id,
        "teacher_id": s.teacher_id,
        "teacher_name": s.teacher_name,
        "category": s.category,
        "content": s.content,
        "status": s.status,
        "created_at": s.created_at,
        "updated_at": s.updated_at,
        "handled_at": s.handled_at,
        "school_id": s.school_id,
        "recipient_scope": s.recipient_scope,
        "platform_admin_read_at": s.platform_admin_read_at,
        "school_admin_read_at": s.school_admin_read_at,
    })
}

/// GET /api/teacher/suggestions —— 当前教师提交过的建议。
pub async fn list_my_suggestions(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let (list, pending) = st.suggestions.list_mine(&t).await?;
    Ok(Json(json!({
        "suggestions": list.iter().map(suggestion_json).collect::<Vec<_>>(),
        "pending_count": pending,
    })))
}

#[derive(Debug, Deserialize)]
pub struct SubmitSuggestionBody {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub school_id: Option<String>,
    #[serde(default = "default_recipient_scope")]
    pub recipient_scope: String,
}

fn default_recipient_scope() -> String {
    // 兼容旧客户端：未传接收对象时仍提交给大管理员。
    domain::suggestion::RECIPIENT_PLATFORM_ADMIN.to_string()
}

/// POST /api/teacher/suggestions —— 教师提交建议给管理员。
pub async fn submit_suggestion(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Json(body): Json<SubmitSuggestionBody>,
) -> Result<Json<Value>, ApiError> {
    let suggestion = st
        .suggestions
        .submit(
            &t,
            &body.category,
            &body.content,
            body.school_id.as_deref(),
            &body.recipient_scope,
        )
        .await?;
    Ok(Json(json!({ "suggestion": suggestion_json(&suggestion) })))
}

#[derive(Debug, Deserialize)]
pub struct SuggestionListQuery {
    #[serde(default)]
    pub status: Option<String>,
}

/// GET /api/schools/:school_id/suggestions —— 小管理员查看本校教师建议。
pub async fn school_list_suggestions(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Query(q): Query<SuggestionListQuery>,
) -> Result<Json<Value>, ApiError> {
    let (list, pending) = st
        .suggestions
        .school_list(&account, &school_id, q.status)
        .await?;
    Ok(Json(json!({
        "suggestions": list.iter().map(suggestion_json).collect::<Vec<_>>(),
        "pending_count": pending,
        "unread_count": pending,
    })))
}

/// GET /api/schools/:school_id/suggestions/unread-count —— 侧边栏轻量轮询。
pub async fn school_unread_suggestions(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let unread = st
        .suggestions
        .school_unread_count(&account, &school_id)
        .await?;
    Ok(Json(json!({ "unread_count": unread })))
}

/// POST /api/schools/:school_id/suggestions/:id/status
pub async fn school_set_suggestion_status(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, id)): Path<(String, String)>,
    Json(body): Json<SetSuggestionStatusBody>,
) -> Result<Json<Value>, ApiError> {
    let suggestion = st
        .suggestions
        .set_school_status(&account, &school_id, &id, &body.status)
        .await?;
    Ok(Json(json!({ "suggestion": suggestion_json(&suggestion) })))
}

/// GET /api/admin/suggestions/unread-count —— 管理功能红点轻量轮询。
pub async fn admin_unread_suggestions(
    State(st): State<AppState>,
    Admin(_admin): Admin,
) -> Result<Json<Value>, ApiError> {
    let unread = st.suggestions.admin_unread_count().await?;
    Ok(Json(json!({ "unread_count": unread })))
}

/// GET /api/admin/suggestions —— 大管理员查看提交给大管理员的教师建议。
pub async fn admin_list_suggestions(
    State(st): State<AppState>,
    Admin(_admin): Admin,
    Query(q): Query<SuggestionListQuery>,
) -> Result<Json<Value>, ApiError> {
    let (list, pending) = st.suggestions.admin_list(q.status).await?;
    Ok(Json(json!({
        "suggestions": list.iter().map(suggestion_json).collect::<Vec<_>>(),
        "pending_count": pending,
        "unread_count": pending,
    })))
}

#[derive(Debug, Deserialize)]
pub struct SetSuggestionStatusBody {
    pub status: String,
}

/// POST /api/admin/suggestions/:id/status —— 标记“已处理”或“重新打开”。
pub async fn admin_set_suggestion_status(
    State(st): State<AppState>,
    Admin(_admin): Admin,
    Path(id): Path<String>,
    Json(body): Json<SetSuggestionStatusBody>,
) -> Result<Json<Value>, ApiError> {
    let suggestion = st
        .suggestions
        .set_platform_status(&id, &body.status)
        .await?;
    Ok(Json(json!({ "suggestion": suggestion_json(&suggestion) })))
}

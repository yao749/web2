use crate::{error::ApiError, middleware::Teacher, state::AppState};
use application::login_ip_whitelist::LoginIpWhitelistEntry;
use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhitelistApplyRequest {
    ip_cidr: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhitelistDirectAddRequest {
    ip_cidr: String,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhitelistReviewRequest {
    approve: bool,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct WhitelistRemoveQuery {
    #[serde(default)]
    note: String,
}

#[derive(Deserialize, Default)]
pub struct WhitelistStatusQuery {
    status: Option<String>,
}

fn entry_json(e: LoginIpWhitelistEntry) -> Value {
    json!({
        "entry_id": e.entry_id,
        "school_id": e.school_id,
        "school_name": e.school_name,
        "ip_cidr": e.ip_cidr,
        "reason": e.reason,
        "status": e.status.as_key(),
        "requested_by": e.requested_by,
        "requested_by_name": e.requested_by_name,
        "reviewed_by": e.reviewed_by,
        "reviewed_by_name": e.reviewed_by_name,
        "reviewed_at": e.reviewed_at.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()),
        "review_note": e.review_note,
        "created_at": e.created_at.format("%Y-%m-%d %H:%M:%S").to_string(),
    })
}

/// GET /api/schools/:school_id/login-ip-whitelist —— 小管理员查看本校记录，大管理员也可查看。
pub async fn list_for_school(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let entries = state
        .login_ip_whitelists
        .list_for_school(&account, &school_id)
        .await?;
    Ok(Json(json!({
        "ok": true,
        "school_id": school_id,
        "entries": entries.into_iter().map(entry_json).collect::<Vec<_>>(),
    })))
}

/// POST /api/schools/:school_id/login-ip-whitelist-applications —— 小管理员申请本校出口 IP。
pub async fn apply(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<WhitelistApplyRequest>,
) -> Result<Json<Value>, ApiError> {
    let entry_id = state
        .login_ip_whitelists
        .submit_application(&account, &school_id, &input.ip_cidr, &input.reason)
        .await?;
    Ok(Json(json!({"ok": true, "entry_id": entry_id})))
}

/// GET /api/admin/login-ip-whitelist —— 大管理员按状态查看全部记录（默认 all）。
pub async fn admin_list(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Query(query): Query<WhitelistStatusQuery>,
) -> Result<Json<Value>, ApiError> {
    let entries = state
        .login_ip_whitelists
        .list_all(&account, query.status.as_deref())
        .await?;
    Ok(Json(json!({
        "ok": true,
        "entries": entries.into_iter().map(entry_json).collect::<Vec<_>>(),
    })))
}

/// POST /api/admin/login-ip-whitelist-applications/:entry_id/review —— 大管理员审批。
pub async fn admin_review(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(entry_id): Path<i64>,
    Json(input): Json<WhitelistReviewRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .login_ip_whitelists
        .review(&account, entry_id, input.approve, &input.note)
        .await?;
    Ok(Json(
        json!({"ok": true, "entry_id": entry_id, "status": if input.approve { "approved" } else { "rejected" }}),
    ))
}

/// POST /api/admin/schools/:school_id/login-ip-whitelist —— 大管理员直接添加并立即生效。
pub async fn admin_direct_add(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<WhitelistDirectAddRequest>,
) -> Result<Json<Value>, ApiError> {
    let entry_id = state
        .login_ip_whitelists
        .direct_add(&account, &school_id, &input.ip_cidr, &input.reason)
        .await?;
    Ok(Json(json!({"ok": true, "entry_id": entry_id})))
}

/// DELETE /api/admin/login-ip-whitelist/:entry_id?note=... —— 大管理员移除白名单并立即生效。
pub async fn admin_remove(
    State(state): State<AppState>,
    Teacher(account): Teacher,
    Path(entry_id): Path<i64>,
    Query(query): Query<WhitelistRemoveQuery>,
) -> Result<Json<Value>, ApiError> {
    state
        .login_ip_whitelists
        .remove(&account, entry_id, &query.note)
        .await?;
    Ok(Json(json!({"ok": true, "entry_id": entry_id})))
}

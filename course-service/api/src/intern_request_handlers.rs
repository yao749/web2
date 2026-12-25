use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::{Admin, Teacher};
use crate::state::AppState;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InternRequestInput {
    pub kind: String,
    pub reason: String,
    pub requested_expires_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InternReviewInput {
    pub approve: bool,
    pub approved_expires_at: Option<DateTime<Utc>>,
    pub note: Option<String>,
}

#[derive(Deserialize)]
pub struct InternListQuery {
    pub status: Option<String>,
    pub school: Option<String>,
}

pub async fn request(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Json(input): Json<InternRequestInput>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let kind = match input.kind.as_str() {
        "CONVERT" => domain::intern_request::InternRequestKind::Convert,
        "RENEW" => domain::intern_request::InternRequestKind::Renew,
        _ => return Err(domain::error::DomainError::invalid("申请类型无效").into()),
    };
    let row = st
        .intern_requests
        .request(&account, kind, &input.reason, input.requested_expires_at)
        .await?;
    Ok(Json(serde_json::json!({"ok": true, "request": row})))
}

pub async fn my_requests(
    State(st): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<serde_json::Value>, ApiError> {
    let rows = st.intern_requests.my_requests(&account).await?;
    Ok(Json(serde_json::json!({"requests": rows})))
}

pub async fn list(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Query(query): Query<InternListQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let rows = st
        .intern_requests
        .list(&admin, query.status.as_deref(), query.school.as_deref())
        .await?;
    Ok(Json(serde_json::json!({"requests": rows})))
}

pub async fn review(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<i64>,
    Json(input): Json<InternReviewInput>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.intern_requests
        .review(
            &admin,
            id,
            input.approve,
            input.approved_expires_at,
            input.note.as_deref(),
        )
        .await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

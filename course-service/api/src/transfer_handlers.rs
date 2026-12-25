//! 课程转让 HTTP 接口：教师发起 / 我的申请 / 名录；管理员审批。

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use domain::transfer::{CourseTransfer, TransferStatus};

use crate::error::ApiError;
use crate::middleware::{Admin, Teacher};
use crate::state::AppState;

fn transfer_json(t: &CourseTransfer) -> Value {
    json!({
        "id": t.id,
        "course_id": t.course_id,
        "course_title": t.course_title,
        "from_teacher": t.from_teacher,
        "from_name": t.from_name,
        "to_teacher": t.to_teacher,
        "to_name": t.to_name,
        "status": t.status.as_str(),
        "note": t.note,
        "review_note": t.review_note,
        "reviewed_by": t.reviewed_by,
        "reviewed_at": t.reviewed_at,
        "created_at": t.created_at,
    })
}

/// GET /api/teachers/directory —— 已审批教师名录（选接收方，排除自己）。
pub async fn directory(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let list = st.transfers.directory(&t).await?;
    Ok(Json(json!({
        "teachers": list.iter().map(|x| json!({ "id": x.id.as_str(), "name": x.real_name })).collect::<Vec<_>>(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct TransferBody {
    pub to_teacher: String,
    #[serde(default)]
    pub note: String,
}

/// POST /api/teacher/courses/:id/transfer —— 发起转让（待管理员审批）。
pub async fn request_transfer(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Path(id): Path<String>,
    Json(body): Json<TransferBody>,
) -> Result<Json<Value>, ApiError> {
    let tfr = st
        .transfers
        .request(&t, &id, &body.to_teacher, &body.note)
        .await?;
    Ok(Json(transfer_json(&tfr)))
}

/// GET /api/teacher/transfers —— 我的转让申请（转出 + 转入）。
pub async fn my_transfers(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let list = st.transfers.list_mine(&t).await?;
    Ok(Json(
        json!({ "transfers": list.iter().map(transfer_json).collect::<Vec<_>>() }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct TransferListQuery {
    #[serde(default)]
    pub status: String,
}

/// GET /api/schools/:school_id/transfers
pub async fn school_list_transfers(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Query(q): Query<TransferListQuery>,
) -> Result<Json<Value>, ApiError> {
    let status = match q.status.to_ascii_uppercase().as_str() {
        "PENDING" => Some(TransferStatus::Pending),
        "APPROVED" => Some(TransferStatus::Approved),
        "REJECTED" => Some(TransferStatus::Rejected),
        _ => None,
    };
    let list = st
        .transfers
        .list_for_school(&account, &school_id, status)
        .await?;
    Ok(Json(
        json!({ "transfers": list.iter().map(transfer_json).collect::<Vec<_>>() }),
    ))
}

async fn school_review_transfer(
    st: AppState,
    account: domain::user::TeacherAccount,
    school_id: String,
    id: String,
    approve: bool,
    note: String,
) -> Result<Json<Value>, ApiError> {
    let t = st
        .transfers
        .review_for_school(&account, &school_id, &id, approve, &note)
        .await?;
    st.caches.course_list.clear();
    Ok(Json(transfer_json(&t)))
}

pub async fn school_approve_transfer(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, id)): Path<(String, String)>,
    body: Option<Json<TransferReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    school_review_transfer(
        st,
        account,
        school_id,
        id,
        true,
        body.map(|b| b.note.clone()).unwrap_or_default(),
    )
    .await
}

pub async fn school_reject_transfer(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, id)): Path<(String, String)>,
    body: Option<Json<TransferReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    school_review_transfer(
        st,
        account,
        school_id,
        id,
        false,
        body.map(|b| b.note.clone()).unwrap_or_default(),
    )
    .await
}

/// GET /api/admin/transfers —— 管理员看转让申请（可按状态过滤）。
pub async fn admin_list_transfers(
    State(st): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<TransferListQuery>,
) -> Result<Json<Value>, ApiError> {
    let status = match q.status.to_ascii_uppercase().as_str() {
        "PENDING" => Some(TransferStatus::Pending),
        "APPROVED" => Some(TransferStatus::Approved),
        "REJECTED" => Some(TransferStatus::Rejected),
        _ => None,
    };
    let list = st.transfers.list_for_admin(status).await?;
    Ok(Json(
        json!({ "transfers": list.iter().map(transfer_json).collect::<Vec<_>>() }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct TransferReviewBody {
    #[serde(default)]
    pub note: String,
}

/// POST /api/admin/transfers/:id/approve —— 批准并变更课程归属。
pub async fn admin_approve_transfer(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    body: Option<Json<TransferReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    let note = body.map(|b| b.note.clone()).unwrap_or_default();
    let t = st.transfers.review(&admin, &id, true, &note).await?;
    // 归属变化影响学生端课程列表展示，清缓存
    st.caches.course_list.clear();
    Ok(Json(transfer_json(&t)))
}

/// POST /api/admin/transfers/:id/reject —— 拒绝（只改状态）。
pub async fn admin_reject_transfer(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    body: Option<Json<TransferReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    let note = body.map(|b| b.note.clone()).unwrap_or_default();
    let t = st.transfers.review(&admin, &id, false, &note).await?;
    Ok(Json(transfer_json(&t)))
}

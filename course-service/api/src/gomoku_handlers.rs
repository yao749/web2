//! 第五章五子棋的 HTTP 适配：按账号配对、邀请与共享棋局。
//!
//! 本文件只做协议转换（路径/请求体 → 用例调用 → JSON 响应）；
//! 配对/邀请/落子/胜负规则在 `domain::gomoku`，权限与事务编排在 `application::GomokuService`。

use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{error::ApiError, middleware::CurrentUser, state::AppState};

#[derive(Deserialize)]
pub struct PairRequest {
    pub target_account: String,
    #[serde(default = "default_accept")]
    pub accept: bool,
}

fn default_accept() -> bool {
    true
}

/// GET /api/courses/:id/materials/:mid/gomoku/state
pub async fn state(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
    Path((course_id, material_id)): Path<(String, String)>,
) -> Result<Json<domain::gomoku::GomokuSnapshot>, ApiError> {
    let snapshot = st.gomoku.state(&account, &course_id, &material_id).await?;
    Ok(Json(snapshot))
}

/// POST /api/courses/:id/materials/:mid/gomoku/invite
pub async fn invite(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
    Path((course_id, material_id)): Path<(String, String)>,
    Json(req): Json<PairRequest>,
) -> Result<Json<Value>, ApiError> {
    st.gomoku
        .invite(&account, &course_id, &material_id, &req.target_account)
        .await?;
    Ok(Json(json!({"ok": true})))
}

/// POST /api/courses/:id/materials/:mid/gomoku/respond
pub async fn respond(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
    Path((course_id, material_id)): Path<(String, String)>,
    Json(req): Json<PairRequest>,
) -> Result<Json<Value>, ApiError> {
    let accepted = st
        .gomoku
        .respond(
            &account,
            &course_id,
            &material_id,
            &req.target_account,
            req.accept,
        )
        .await?;
    // 只返回操作结果，不泄露合并状态中的其他配对、邀请和棋局。
    Ok(Json(json!({"ok": true, "accepted": accepted})))
}

#[derive(Deserialize)]
pub struct MoveRequest {
    pub index: usize,
}

/// POST /api/courses/:id/materials/:mid/gomoku/move
pub async fn move_piece(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
    Path((course_id, material_id)): Path<(String, String)>,
    Json(req): Json<MoveRequest>,
) -> Result<Json<Value>, ApiError> {
    let updated = st
        .gomoku
        .play(&account, &course_id, &material_id, req.index)
        .await?;
    Ok(Json(json!({"ok": true, "state": updated})))
}

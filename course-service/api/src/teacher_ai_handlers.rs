//! 教师端课件 AI 助手接口：教师个人外部 AI / 本地 Agent 配置、测试与生成。
//! 学生端没有这些接口；所有请求都依赖教师的 Bearer 会话。

use axum::{extract::State, Json};
use serde_json::{json, Value};

use application::teacher_ai::{AssistInput, TeacherAiConfigInput};

use crate::error::ApiError;
use crate::middleware::Teacher;
use crate::state::AppState;

/// GET /api/teacher/ai/overview —— 配置、可用性、技能清单。
pub async fn overview(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let ov = st.teacher_ai.overview(&t).await?;
    Ok(Json(json!(ov)))
}

/// GET /api/teacher/ai/config —— 当前教师 AI 配置（密钥脱敏）。
pub async fn get_config(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let cfg = st.teacher_ai.get_config(&t).await?;
    Ok(Json(json!(cfg)))
}

/// PUT /api/teacher/ai/config —— 保存当前教师 AI 配置。
pub async fn save_config(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Json(input): Json<TeacherAiConfigInput>,
) -> Result<Json<Value>, ApiError> {
    let cfg = st.teacher_ai.save_config(&t, input).await?;
    Ok(Json(json!(cfg)))
}

/// POST /api/teacher/ai/config/test —— 保存前测试；密钥留空会沿用旧值。
pub async fn test_config(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Json(input): Json<TeacherAiConfigInput>,
) -> Result<Json<Value>, ApiError> {
    let v = st.teacher_ai.test_config(&t, input).await?;
    Ok(Json(v))
}

/// POST /api/teacher/ai/assist —— 调用外部 AI 或本地 Agent 生成课件补丁。
pub async fn assist(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Json(input): Json<AssistInput>,
) -> Result<Json<Value>, ApiError> {
    let result = st.teacher_ai.assist(&t, input).await?;
    Ok(Json(json!(result)))
}

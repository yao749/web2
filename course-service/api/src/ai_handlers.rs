//! AI 解题分析的 HTTP 接口。
//! 管理员：配置 / 测试 OpenAI 兼容接口；学生：按题获取解题分析。
//! 密钥只存服务端，学生端永远拿不到地址与 Key。

use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use application::ai::AiConfigInput;
use application::school_ai::{GenerateExamInput, SchoolAiConfigInput};

use crate::error::ApiError;
use crate::middleware::{Admin, CurrentUser, Teacher};
use crate::state::AppState;

/// 学生端公开状态：是否启用 + 模型名。
pub async fn ai_status(
    State(st): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let s = st.ai.status_for(Some(user.id.as_str())).await?;
    Ok(Json(json!({ "enabled": s.enabled, "model": s.model })))
}

/// 当前账号唯一有效学校；用于展示小管理员配置入口，不返回任何密钥。
pub async fn my_school_ai_scope(
    State(st): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let school_id = st.school_ai.resolve_school(user.id.as_str()).await?;
    Ok(Json(json!({ "school_id": school_id.as_str() })))
}

/// 小管理员读取本校 AI 配置；服务端校验 school_admin 角色。
pub async fn school_admin_get_ai_config(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let v = st.school_ai.get_config(&account, &school_id).await?;
    Ok(Json(json!(v)))
}

pub async fn school_admin_save_ai_config(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<SchoolAiConfigInput>,
) -> Result<Json<Value>, ApiError> {
    let v = st
        .school_ai
        .save_config(&account, &school_id, input)
        .await?;
    Ok(Json(json!(v)))
}

pub async fn school_admin_test_ai_config(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(input): Json<SchoolAiConfigInput>,
) -> Result<Json<Value>, ApiError> {
    // 返回主/备两条线路各自的测试结果与提示，前端据此显示是否已回退。
    let result = st
        .school_ai
        .test_config(&account, &school_id, input)
        .await?;
    Ok(Json(json!(result)))
}

/// 教师按本人课程课件生成试卷题目草稿；返回结构供预览编辑，不直接创建考试。
pub async fn teacher_generate_exam_questions(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(input): Json<GenerateExamInput>,
) -> Result<Json<Value>, ApiError> {
    let questions = st
        .school_ai
        .generate_exam(&account, &course_id, input)
        .await?;
    Ok(Json(json!({ "questions": questions })))
}

/// 管理员：读取配置（密钥脱敏）。
pub async fn admin_get_ai_config(
    State(st): State<AppState>,
    Admin(admin): Admin,
) -> Result<Json<Value>, ApiError> {
    let v = st.ai.get_config(&admin).await?;
    Ok(Json(json!(v)))
}

/// 管理员：保存配置。
pub async fn admin_save_ai_config(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Json(input): Json<AiConfigInput>,
) -> Result<Json<Value>, ApiError> {
    let v = st.ai.save_config(&admin, input).await?;
    Ok(Json(json!(v)))
}

/// 管理员：连通性测试。
pub async fn admin_test_ai_config(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Json(input): Json<AiConfigInput>,
) -> Result<Json<Value>, ApiError> {
    st.ai.test_config(&admin, input).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeBody {
    pub qid: String,
    /// 仅接受当前登录用户自身作答，不接受客户端指定其他学生 ID。
    #[serde(default)]
    pub answer: Option<String>,
}

/// 学生：对某道题获取 AI 解题分析。
pub async fn ai_analyze(
    State(st): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((course_id, material_id)): Path<(String, String)>,
    Json(body): Json<AnalyzeBody>,
) -> Result<Json<Value>, ApiError> {
    let text = st
        .ai
        .analyze_for(
            Some(user.id.as_str()),
            &course_id,
            &material_id,
            &body.qid,
            body.answer.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "analysis": text })))
}

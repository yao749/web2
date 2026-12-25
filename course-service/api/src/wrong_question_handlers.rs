//! 错题本 HTTP 接口（学生侧）：
//! GET    /api/wrong-questions?course_id=&student_id=&student_name=  我的错题（可按课程过滤）
//! POST   /api/wrong-questions                                       自主录入一条错题
//! DELETE /api/wrong-questions/:id                                   从我的错题本移除
//! POST   /api/wrong-questions/:id/ai-analysis                       AI 讲解本人一条错题
//! 考试/课件判错由判分流程自动入本，不经过这里。
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use application::wrong_question::ManualWrongQuestionInput;
use domain::wrong_question::WrongQuestion;

use crate::error::ApiError;
use crate::middleware::{CurrentUser, OptionalStudent};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct WrongQuestionQuery {
    #[serde(default)]
    pub course_id: Option<String>,
    #[serde(default)]
    pub student_id: Option<String>,
    #[serde(default)]
    pub student_name: Option<String>,
}

fn q_json(q: &WrongQuestion) -> Value {
    let options: Vec<String> = q
        .options_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    json!({
        "id": q.id,
        "course_id": q.course_id,
        "source": q.source,
        "source_id": q.source_id,
        "question_id": q.question_id,
        "q_type": q.q_type,
        "stem": q.stem,
        "options": options,
        "correct_answer": q.correct_answer,
        "explanation": q.explanation,
        "my_answer": q.my_answer,
        "created_at": q.created_at,
    })
}

/// GET /api/wrong-questions —— 登录学生只查本人；匿名通道必须学号+姓名，且姓名要与记录一致。
pub async fn list(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Query(q): Query<WrongQuestionQuery>,
) -> Result<Json<Value>, ApiError> {
    let cid = q
        .course_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (key, expect_name) = match student {
        Some(a) => (a.id.as_str().to_string(), None),
        None => {
            let sid = q.student_id.clone().unwrap_or_default();
            let name = q.student_name.clone().unwrap_or_default();
            if sid.trim().is_empty() || name.trim().is_empty() {
                return Err(ApiError(domain::error::DomainError::invalid(
                    "请先填写学号和姓名",
                )));
            }
            (sid, Some(name))
        }
    };
    let rows = st
        .wrong_questions
        .list(&key, cid, expect_name.as_deref())
        .await?;
    let items: Vec<Value> = rows.iter().map(q_json).collect();
    Ok(Json(json!({ "items": items, "total": items.len() })))
}

#[derive(Debug, Deserialize)]
pub struct AddWrongQuestionBody {
    #[serde(default)]
    pub student_id: String,
    #[serde(default)]
    pub student_name: String,
    #[serde(default)]
    pub course_id: Option<String>,
    pub stem: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub correct_answer: String,
    #[serde(default)]
    pub my_answer: String,
    #[serde(default)]
    pub explanation: String,
}

/// POST /api/wrong-questions —— 学生自主录入错题（source=manual，不参与自动统计）。
pub async fn add(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Json(body): Json<AddWrongQuestionBody>,
) -> Result<Json<Value>, ApiError> {
    let (sid, sname) = match student {
        Some(a) => (a.id.as_str().to_string(), a.real_name.clone()),
        None => (body.student_id, body.student_name),
    };
    let item = st
        .wrong_questions
        .add_manual(
            &sid,
            &sname,
            ManualWrongQuestionInput {
                course_id: body.course_id,
                stem: body.stem,
                options: body.options,
                correct_answer: body.correct_answer,
                my_answer: body.my_answer,
                explanation: body.explanation,
            },
        )
        .await?;
    Ok(Json(q_json(&item)))
}

/// POST /api/wrong-questions/:id/ai-analysis —— 登录学生 AI 讲解自己的错题。
pub async fn ai_analysis(
    State(st): State<AppState>,
    CurrentUser(actor): CurrentUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let item = st
        .wrong_questions
        .get_for_student(actor.id.as_str(), id)
        .await?;
    let analysis = st
        .school_ai
        .analyze_wrong_question(actor.id.as_str(), &item)
        .await?;
    Ok(Json(json!({ "analysis": analysis })))
}

/// DELETE /api/wrong-questions/:id —— 只允许移除自己的错题（标记 removed）。
pub async fn remove(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path(id): Path<i64>,
    Query(q): Query<WrongQuestionQuery>,
) -> Result<Json<Value>, ApiError> {
    let key = match student {
        Some(a) => a.id.as_str().to_string(),
        None => {
            let sid = q.student_id.unwrap_or_default();
            let name = q.student_name.unwrap_or_default();
            if sid.trim().is_empty() || name.trim().is_empty() {
                return Err(ApiError(domain::error::DomainError::invalid(
                    "请先填写学号和姓名",
                )));
            }
            // 匿名通道：先按姓名核对记录归属，再允许移除
            st.wrong_questions
                .list(&sid, None, Some(name.as_str()))
                .await?;
            sid
        }
    };
    st.wrong_questions.remove(&key, id).await?;
    Ok(Json(json!({ "removed": true, "id": id })))
}

use crate::{
    error::ApiError,
    middleware::{Admin, CurrentUser, Teacher},
    state::AppState,
};
use axum::{extract::State, http::StatusCode, Json};
use domain::programming::NewProgrammingProblem;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitPracticeRequest {
    problem_id: i64,
    course_id: String,
    request_key: String,
    language_key: String,
    source_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapRosterRequest {
    student_id: String,
    roster_student_id: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignCourseRequest {
    course_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateProblemRequest {
    title: String,
    description: Option<String>,
    difficulty: i8,
    time_limit_ms: i32,
    memory_limit_mb: i32,
    language_key: String,
}

impl CreateProblemRequest {
    fn into_problem(self) -> NewProgrammingProblem {
        NewProgrammingProblem {
            title: self.title,
            description: self.description,
            difficulty: self.difficulty,
            time_limit_ms: self.time_limit_ms,
            memory_limit_mb: self.memory_limit_mb,
            language_key: self.language_key,
            is_public: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestCaseInput {
    input: String,
    expected_output: String,
    score: i32,
    is_sample: bool,
}

impl From<TestCaseInput> for domain::programming::ProgrammingTestCase {
    fn from(c: TestCaseInput) -> Self {
        Self {
            input: c.input,
            expected_output: c.expected_output,
            score: c.score,
            is_sample: c.is_sample,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplaceTestCasesRequest {
    cases: Vec<TestCaseInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateProblemRequest {
    title: String,
    description: Option<String>,
    difficulty: i8,
    time_limit_ms: i32,
    memory_limit_mb: i32,
    language_key: String,
}

impl UpdateProblemRequest {
    fn into_problem(self) -> NewProgrammingProblem {
        NewProgrammingProblem {
            title: self.title,
            description: self.description,
            difficulty: self.difficulty,
            time_limit_ms: self.time_limit_ms,
            memory_limit_mb: self.memory_limit_mb,
            language_key: self.language_key,
            is_public: false,
        }
    }
}

pub async fn map_roster_identity(
    State(state): State<AppState>,
    Admin(actor): Admin,
    Json(input): Json<MapRosterRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .programming
        .map_roster_identity(&actor, &input.student_id, input.roster_student_id)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn unmap_roster_identity(
    State(state): State<AppState>,
    Admin(actor): Admin,
    axum::extract::Path(student_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    state
        .programming
        .unmap_roster_identity(&actor, &student_id)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn unassign_from_course(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path((id, course_id)): axum::extract::Path<(i64, String)>,
) -> Result<Json<Value>, ApiError> {
    state
        .programming
        .unassign_from_course(&actor, id, &course_id)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn list_course_assignments(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let course_ids = state.programming.course_assignments(&actor, id).await?;
    Ok(Json(json!({"ok": true, "course_ids": course_ids})))
}

pub async fn assign_to_course(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(input): Json<AssignCourseRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .programming
        .assign_to_course(&actor, id, &input.course_id)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn submit_practice(
    State(state): State<AppState>,
    CurrentUser(actor): CurrentUser,
    Json(input): Json<SubmitPracticeRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let request = domain::programming::NewProgrammingSubmission {
        problem_id: domain::programming::ProblemId::new(input.problem_id)?,
        course_id: input.course_id,
        request_key: input.request_key,
        language_key: input.language_key,
        source_code: input.source_code,
    };
    let view = state.programming.submit_practice(&actor, request).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"ok": true, "submission": {
            "submission_id": view.submission_id, "problem_id": view.problem_id,
            "course_id": view.course_id, "language_key": view.language_key,
            "status": view.status, "score": view.score, "total": view.total,
            "created_at": view.created_at
        }})),
    ))
}

pub async fn student_submission(
    State(state): State<AppState>,
    CurrentUser(actor): CurrentUser,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let view = state.programming.my_submission(&actor, id).await?;
    let cases = view
        .cases
        .iter()
        .map(|c| {
            json!({
                "case_no": c.case_no, "status": c.status,
                "exec_time_ms": c.exec_time_ms, "exec_memory_kb": c.exec_memory_kb,
                "score": c.score
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({"ok": true, "submission": {
        "submission_id": view.submission_id, "problem_id": view.problem_id,
        "course_id": view.course_id, "language_key": view.language_key,
        "status": view.status, "score": view.score, "total": view.total,
        "created_at": view.created_at, "compile_log": view.compile_log,
        "cases": cases
    }})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgrammingAiAnalysisRequest {
    course_id: String,
    language_key: String,
    #[serde(default)]
    source_code: String,
}

/// 学生编程练习 AI 分析：调用本校小管理员配置的学校 AI 接口。
pub async fn student_ai_analysis(
    State(state): State<AppState>,
    CurrentUser(actor): CurrentUser,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(input): Json<ProgrammingAiAnalysisRequest>,
) -> Result<Json<Value>, ApiError> {
    let (problem, samples) = state
        .programming
        .ai_context_for_student(&actor, &input.course_id, id)
        .await?;
    let text = state
        .school_ai
        .analyze_programming(
            actor.id.as_str(),
            &problem.title,
            problem.description.as_deref(),
            &input.language_key,
            &input.source_code,
            &samples,
        )
        .await?;
    Ok(Json(json!({ "analysis": text })))
}

pub async fn student_list(
    State(state): State<AppState>,
    CurrentUser(actor): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let items = state.programming.list_for_student(&actor).await?;
    Ok(Json(
        json!({"ok": true, "items": items.iter().map(|p| json!({
        "problem_id": p.id.get(), "title": p.title, "description": p.description,
        "difficulty": p.difficulty, "time_limit_ms": p.time_limit_ms,
        "memory_limit_mb": p.memory_limit_mb, "language_key": p.language_key,
        "course_id": p.course_id
    })).collect::<Vec<_>>()}),
    ))
}

pub async fn student_samples(
    State(state): State<AppState>,
    CurrentUser(actor): CurrentUser,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let cases = state.programming.samples_for_student(&actor, id).await?;
    Ok(Json(
        json!({"ok": true, "samples": cases.iter().map(|c| json!({
        "input": c.input, "expected_output": c.expected_output
    })).collect::<Vec<_>>()}),
    ))
}

pub async fn list_mine(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
) -> Result<Json<Value>, ApiError> {
    let items = state.programming.list_mine(&actor, 200).await?;
    Ok(Json(
        json!({"ok": true, "items": items.iter().map(|p| json!({
        "problem_id": p.id.get(), "title": p.title, "description": p.description,
        "difficulty": p.difficulty, "time_limit_ms": p.time_limit_ms,
        "memory_limit_mb": p.memory_limit_mb, "language_key": p.language_key,
        "created_at": p.created_at
    })).collect::<Vec<_>>()}),
    ))
}

pub async fn create(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    Json(input): Json<CreateProblemRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let id = state
        .programming
        .create(&actor, input.into_problem())
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"ok": true, "problem_id": id})),
    ))
}

pub async fn list_test_cases(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let cases = state.programming.list_test_cases_mine(&actor, id).await?;
    Ok(Json(
        json!({"ok": true, "cases": cases.iter().map(|c| json!({
        "input": c.input, "expected_output": c.expected_output,
        "score": c.score, "is_sample": c.is_sample, "is_private": !c.is_sample
    })).collect::<Vec<_>>()}),
    ))
}

pub async fn replace_test_cases(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(input): Json<ReplaceTestCasesRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .programming
        .replace_test_cases(
            &actor,
            id,
            input.cases.into_iter().map(Into::into).collect(),
        )
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn detail(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let p = state.programming.get_mine(&actor, id).await?;
    Ok(Json(json!({"ok": true, "item": {
        "problem_id": p.id.get(), "title": p.title, "description": p.description,
        "difficulty": p.difficulty, "time_limit_ms": p.time_limit_ms,
        "memory_limit_mb": p.memory_limit_mb, "language_key": p.language_key,
        "created_at": p.created_at
    }})))
}

pub async fn update(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(input): Json<UpdateProblemRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .programming
        .update_mine(&actor, id, input.into_problem())
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn archive(
    State(state): State<AppState>,
    Teacher(actor): Teacher,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    state.programming.archive_mine(&actor, id).await?;
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn practice_request_rejects_identity_result_and_exam_overrides() {
        let payload = json!({"problem_id":1,"course_id":"course-1","request_key":"retry-1","language_key":"cpp","source_code":"int main() {}"});
        assert!(serde_json::from_value::<SubmitPracticeRequest>(payload.clone()).is_ok());
        for field in [
            "student_id",
            "score",
            "status",
            "exam_id",
            "expected_output",
        ] {
            let mut tampered = payload.clone();
            tampered[field] = json!("injected");
            assert!(serde_json::from_value::<SubmitPracticeRequest>(tampered).is_err());
        }
    }

    #[test]
    fn create_and_update_requests_reject_identity_and_visibility_overrides() {
        let payload = json!({
            "title": "求和", "difficulty": 1, "time_limit_ms": 1000,
            "memory_limit_mb": 256, "language_key": "cpp"
        });
        assert!(serde_json::from_value::<CreateProblemRequest>(payload.clone()).is_ok());
        assert!(serde_json::from_value::<UpdateProblemRequest>(payload.clone()).is_ok());
        for (field, value) in [
            ("creator_id", json!("other-teacher")),
            ("is_public", json!(true)),
        ] {
            let mut tampered = payload.clone();
            tampered[field] = value;
            assert!(serde_json::from_value::<CreateProblemRequest>(tampered.clone()).is_err());
            assert!(serde_json::from_value::<UpdateProblemRequest>(tampered).is_err());
        }
    }
}

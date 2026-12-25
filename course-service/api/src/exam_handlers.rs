//! 考试模块 HTTP 接口。
//! 教师：设置考试 / 上传试卷识别出题 / 查看成绩；学生：考试列表 / 开考(倒计时) / 交卷 / 查分。
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use application::exam::{ExamUpdate, SaveDraftInput};
use domain::exam::{Exam, ExamStatus, ExamSubmission};

use crate::error::ApiError;
use crate::middleware::{CurrentUser, OptionalStudent, Teacher};
use crate::state::AppState;

fn question_count(doc_json: &str) -> usize {
    application::deck::parse_deck_json(doc_json)
        .map(|d| {
            d.all_blocks()
                .into_iter()
                .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
                .count()
        })
        .unwrap_or(0)
}

fn exam_json(e: &Exam) -> Value {
    json!({
        "id": e.id,
        "course_id": e.course_id,
        "title": e.title,
        "duration_min": e.duration_min,
        "status": e.status.as_str(),
        "question_count": question_count(&e.doc_json),
        "paper_file_id": e.paper_file_id,
        "created_at": e.created_at,
    })
}

fn sub_json(s: &ExamSubmission) -> Value {
    json!({
        "submission_id": s.id,
        "student_key": s.student_key,
        "student_name": s.student_name,
        "score": s.score,
        "total": s.total,
        "late": s.late,
        "auto_submitted": s.auto_submitted,
        "started_at": s.started_at,
        "submitted_at": s.submitted_at,
    })
}

// ---------------- 教师 ----------------

pub async fn list_exams(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (exams, submitted_counts) = st
        .exams
        .list_teacher_with_submitted_counts(&account, &course_id)
        .await?;
    let mut out = Vec::with_capacity(exams.len());
    for exam in &exams {
        let mut v = exam_json(exam);
        v["submitted_count"] = json!(submitted_counts.get(&exam.id).copied().unwrap_or(0));
        out.push(v);
    }
    Ok(Json(json!({ "exams": out })))
}

#[derive(Debug, Deserialize)]
pub struct CreateExamBody {
    pub title: String,
    pub duration_min: u32,
    pub doc_json: String,
}

pub async fn create_exam(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(body): Json<CreateExamBody>,
) -> Result<Json<Value>, ApiError> {
    let e = st
        .exams
        .create(
            &account,
            &course_id,
            &body.title,
            body.duration_min,
            &body.doc_json,
        )
        .await?;
    Ok(Json(exam_json(&e)))
}

#[derive(Debug, Deserialize)]
pub struct UpdateExamBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub duration_min: Option<u32>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub doc_json: Option<String>,
}

pub async fn update_exam(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(exam_id): Path<String>,
    Json(body): Json<UpdateExamBody>,
) -> Result<Json<Value>, ApiError> {
    let e = st
        .exams
        .update(
            &account,
            &exam_id,
            ExamUpdate {
                title: body.title,
                duration_min: body.duration_min,
                status: body.status.map(|s| ExamStatus::parse(&s)),
                doc_json: body.doc_json,
            },
        )
        .await?;
    Ok(Json(exam_json(&e)))
}

pub async fn delete_exam(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(exam_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    st.exams.delete(&account, &exam_id).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn exam_submissions(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(exam_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let subs = st.exams.submissions(&account, &exam_id).await?;
    Ok(Json(
        json!({ "submissions": subs.iter().map(sub_json).collect::<Vec<_>>() }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ParsePaperBody {
    pub file_id: String,
}

pub async fn parse_paper(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(body): Json<ParsePaperBody>,
) -> Result<Json<Value>, ApiError> {
    let doc = st
        .exams
        .parse_paper(&account, &course_id, &body.file_id)
        .await?;
    Ok(Json(
        json!({ "doc_json": doc, "question_count": question_count(&doc) }),
    ))
}

// ---------------- 学生 ----------------

#[derive(Debug, Deserialize)]
pub struct StudentQuery {
    #[serde(default)]
    pub student_id: Option<String>,
    /// 匿名通道的二次校验：姓名需与提交记录一致
    #[serde(default)]
    pub student_name: Option<String>,
}

pub async fn student_exams(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path(course_id): Path<String>,
    Query(q): Query<StudentQuery>,
) -> Result<Json<Value>, ApiError> {
    // 登录学生只查本人；匿名需学号+姓名匹配，否则“我的成绩”一栏留空
    let (sid, expect_name) = match student {
        Some(a) => (Some(a.id.as_str().to_string()), None),
        None => (q.student_id.clone(), q.student_name.as_deref()),
    };
    let list = st
        .exams
        .list_student(&course_id, sid.as_deref(), expect_name)
        .await?;
    let out: Vec<Value> = list
        .iter()
        .map(|(e, mine)| {
            let mut v = exam_json(e);
            v["my"] = match mine {
                Some(s) if s.is_submitted() => json!({
                    "submitted": true, "score": s.score, "total": s.total, "late": s.late,
                }),
                Some(_) => json!({ "submitted": false }),
                None => Value::Null,
            };
            v
        })
        .collect();
    Ok(Json(json!({ "exams": out })))
}

#[derive(Debug, Deserialize)]
pub struct StartExamBody {
    pub student_id: String,
    pub student_name: String,
}

pub async fn start_exam(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path((course_id, exam_id)): Path<(String, String)>,
    Json(body): Json<StartExamBody>,
) -> Result<Json<Value>, ApiError> {
    let (sid, sname) = match student {
        Some(a) => (a.id.as_str().to_string(), a.real_name.clone()),
        None => (body.student_id, body.student_name),
    };
    let s = st.exams.start(&course_id, &exam_id, &sid, &sname).await?;
    let questions: Value = serde_json::from_str(&s.questions_json)
        .map_err(|e| ApiError::from(domain::error::DomainError::internal(e.to_string())))?;
    let draft_answers: Value =
        serde_json::from_str(&s.submission.draft_answers_json).unwrap_or_else(|_| json!([]));
    Ok(Json(json!({
        "submission_id": s.submission.id,
        "duration_min": s.duration_min,
        "ends_at": s.ends_at,
        "questions": questions,
        "draft_answers": draft_answers,
        "draft_saved_at": s.submission.draft_saved_at,
        "draft_version": s.submission.draft_version,
    })))
}

#[derive(Debug, Deserialize)]
pub struct ExamAnswerItem {
    #[serde(default)]
    pub qid: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Deserialize)]
pub struct SubmitExamBody {
    pub submission_id: String,
    pub student_id: String,
    /// 匿名通道的二次校验：姓名需与开考时登记的一致
    #[serde(default)]
    pub student_name: String,
    #[serde(default)]
    pub answers: Vec<ExamAnswerItem>,
}

pub async fn submit_exam(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path((course_id, exam_id)): Path<(String, String)>,
    Json(body): Json<SubmitExamBody>,
) -> Result<Json<Value>, ApiError> {
    let (sid, sname) = match student {
        Some(a) => (a.id.as_str().to_string(), a.real_name.clone()),
        None => (body.student_id, body.student_name),
    };
    let items: Vec<(String, String)> = body.answers.into_iter().map(|a| (a.qid, a.value)).collect();
    let r = st
        .exams
        .submit(
            &course_id,
            &exam_id,
            &body.submission_id,
            &sid,
            &sname,
            &items,
        )
        .await?;
    Ok(Json(json!({
        "score": r.score,
        "total": r.total,
        "late": r.late,
        "auto_submitted": r.auto_submitted,
        "submitted_at": r.submitted_at,
    })))
}

#[derive(Debug, Deserialize)]
pub struct SaveDraftBody {
    pub submission_id: String,
    #[serde(default)]
    pub student_id: String,
    #[serde(default)]
    pub student_name: String,
    #[serde(default)]
    pub answers: Vec<ExamAnswerItem>,
    /// 客户端上一次拿到的草稿版本；服务端据此拒绝乱序/重复请求。
    #[serde(default)]
    pub version: i64,
}

pub async fn save_exam_draft(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path((course_id, exam_id)): Path<(String, String)>,
    Json(body): Json<SaveDraftBody>,
) -> Result<Json<Value>, ApiError> {
    let (sid, sname) = match student {
        Some(a) => (a.id.as_str().to_string(), a.real_name.clone()),
        None => (body.student_id, body.student_name),
    };
    let items: Vec<(String, String)> = body.answers.into_iter().map(|a| (a.qid, a.value)).collect();
    let r = st
        .exams
        .save_draft(SaveDraftInput {
            course_id,
            exam_id,
            submission_id: body.submission_id,
            student_key: sid,
            student_name: sname,
            items,
            expected_version: body.version,
        })
        .await?;
    Ok(Json(json!({
        "saved": true,
        "version": r.version,
        "saved_at": r.saved_at,
    })))
}

pub async fn my_exam_result(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path((course_id, exam_id)): Path<(String, String)>,
    Query(q): Query<StudentQuery>,
) -> Result<Json<Value>, ApiError> {
    // 登录学生只查本人；匿名必须有姓名且与提交记录一致，否则按“无记录”处理
    let (key, expect_name) = match student {
        Some(a) => (a.id.as_str().to_string(), None),
        None => {
            let sid = q.student_id.unwrap_or_default();
            let name = q.student_name.unwrap_or_default();
            if sid.trim().is_empty() || name.trim().is_empty() {
                return Ok(Json(
                    json!({ "need_login": true, "submitted": false, "message": "登录后可查看历史成绩" }),
                ));
            }
            (sid, Some(name))
        }
    };
    let mine = st
        .exams
        .my_result(&course_id, &exam_id, &key, expect_name.as_deref())
        .await?;
    Ok(Json(match mine {
        Some(s) => sub_json(&s),
        None => json!({ "submitted": false }),
    }))
}

/// POST /api/courses/:id/exams/:eid/ai-analysis —— 学生交卷后对本人考试生成 AI 分析。
pub async fn student_exam_ai_analysis(
    State(st): State<AppState>,
    CurrentUser(actor): CurrentUser,
    Path((course_id, exam_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let context = st
        .exams
        .ai_context_for_student(&actor, &course_id, &exam_id)
        .await?;
    let analysis = st
        .school_ai
        .analyze_exam(actor.id.as_str(), &context)
        .await?;
    Ok(Json(json!({ "analysis": analysis })))
}

/// POST /api/teacher/exams/:id/ai-analysis —— 教师端班级考试 AI 分析（仅聚合数据）。
pub async fn teacher_exam_ai_analysis(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(exam_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let context = st.exams.teacher_ai_context(&account, &exam_id).await?;
    let analysis = st
        .school_ai
        .analyze_exam_class(account.id.as_str(), &context)
        .await?;
    Ok(Json(json!({ "analysis": analysis })))
}

/// POST /api/teacher/exams/:id/submissions/:sid/ai-analysis —— 单份提交的主观题 AI 评分建议（不改分）。
pub async fn teacher_submission_ai_analysis(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((exam_id, submission_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let context = st
        .exams
        .subjective_ai_context(&account, &exam_id, &submission_id)
        .await?;
    let analysis = st
        .school_ai
        .analyze_subjective_grading(account.id.as_str(), &context)
        .await?;
    Ok(Json(
        json!({ "analysis": analysis, "submission_id": submission_id }),
    ))
}

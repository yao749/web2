use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use application::deck::{StudentInfo, SubmitItem};
use application::discussion::MessageView;
use application::teaching::{LiveView, PageCommand};
use domain::discussion::QuestionRef;
use domain::file::CourseFile;
use domain::lesson::{Lesson, LiveSession, Material, MaterialKind};

use crate::cache::{CachedJson, DiscShared};
use crate::dto::FileJson;
use crate::error::ApiError;
use crate::middleware::{CurrentUser, OptionalStudent, Teacher};
use crate::state::AppState;

use std::sync::Arc;

#[derive(Debug, Deserialize)]
pub struct MoveRequest {
    /// -1 上移，1 下移
    pub dir: i32,
}

#[derive(Debug, Deserialize)]
pub struct AttachClassRequest {
    pub class_id: String,
}

async fn invalidate_course_cache(st: &AppState, course_id: &str) {
    st.caches.invalidate_course(course_id).await;
    st.deck.invalidate_board_cache(course_id);
}

fn course_class_json(c: &domain::class::SchoolClass) -> serde_json::Value {
    serde_json::json!({
        "id": c.id,
        "class_name": c.class_name,
        "class_type": c.class_type,
        "enrollment_year": c.enrollment_year,
        "status": c.status.as_str(),
        "expires_at": c.expires_at,
        "student_count": c.student_count,
    })
}

#[derive(Debug, Serialize)]
pub struct LessonJson {
    pub id: String,
    pub course_id: String,
    pub title: String,
    pub summary: String,
    pub sort_no: i32,
    pub visible: bool,
    pub created_at: DateTime<Utc>,
}

impl From<&Lesson> for LessonJson {
    fn from(l: &Lesson) -> Self {
        Self {
            id: l.id.clone(),
            course_id: l.course_id.to_string(),
            title: l.title.clone(),
            summary: l.summary.clone(),
            sort_no: l.sort_no,
            visible: l.visible,
            created_at: l.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct MaterialJson {
    pub id: String,
    pub course_id: String,
    pub lesson_id: Option<String>,
    pub title: String,
    pub kind: String,
    pub content: Option<String>,
    /// 学生版正文（仅教师端接口返回；学生接口下发时已并入 content）
    pub student_content: Option<String>,
    /// 编辑器结构 JSON（仅教师端，用于二次编辑）
    pub editor_json: Option<String>,
    pub file: Option<FileJson>,
    pub sort_no: i32,
    pub visible: bool,
    pub created_at: DateTime<Utc>,
}

impl MaterialJson {
    pub fn from_domain(m: &Material, file: Option<&CourseFile>) -> Self {
        Self {
            id: m.id.clone(),
            course_id: m.course_id.to_string(),
            lesson_id: m.lesson_id.clone(),
            title: m.title.clone(),
            kind: m.kind.as_str().to_string(),
            content: if m.kind == MaterialKind::Page {
                Some(m.content.clone())
            } else {
                None
            },
            student_content: if m.kind == MaterialKind::Page {
                m.student_content.clone()
            } else {
                None
            },
            editor_json: if m.kind == MaterialKind::Page {
                m.editor_json.clone()
            } else {
                None
            },
            file: file.map(FileJson::from_domain),
            sort_no: m.sort_no,
            visible: m.visible,
            created_at: m.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LiveJson {
    pub session_id: String,
    pub course_id: String,
    pub class_id: Option<String>,
    pub lesson_id: Option<String>,
    pub lesson_title: Option<String>,
    pub material_id: Option<String>,
    pub material: Option<MaterialJson>,
    pub status: String,
    pub follow_enabled: bool,
    pub stage_fullscreen: bool,
    pub started_at: DateTime<Utc>,
}

impl LiveJson {
    pub fn from_view(v: &LiveView) -> Self {
        let material = v
            .material
            .as_ref()
            .map(|m| MaterialJson::from_domain(m, v.material_file.as_ref()));
        Self {
            session_id: v.session.id.clone(),
            course_id: v.session.course_id.to_string(),
            class_id: v.session.class_id.clone(),
            lesson_id: v.session.lesson_id.clone(),
            lesson_title: v.lesson_title.clone(),
            material_id: v.session.material_id.clone(),
            material,
            status: v.session.status.as_str().to_string(),
            follow_enabled: v.session.follow_enabled,
            stage_fullscreen: v.session.stage_fullscreen,
            started_at: v.session.started_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SessionJson {
    pub session_id: String,
    pub course_id: String,
    pub class_id: Option<String>,
    pub lesson_id: Option<String>,
    pub material_id: Option<String>,
    pub status: String,
    pub follow_enabled: bool,
    pub stage_fullscreen: bool,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

impl From<&LiveSession> for SessionJson {
    fn from(s: &LiveSession) -> Self {
        Self {
            session_id: s.id.clone(),
            course_id: s.course_id.to_string(),
            class_id: s.class_id.clone(),
            lesson_id: s.lesson_id.clone(),
            material_id: s.material_id.clone(),
            status: s.status.as_str().to_string(),
            follow_enabled: s.follow_enabled,
            stage_fullscreen: s.stage_fullscreen,
            started_at: s.started_at,
            ended_at: s.ended_at,
        }
    }
}

// ---------------- 请求体 ----------------

#[derive(Debug, Deserialize)]
pub struct CreateLessonRequest {
    pub title: String,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateLessonRequest {
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub visible: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct CreatePageRequest {
    #[serde(default)]
    pub lesson_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub content: String,
    /// 学生版正文（可选，不带则学生看 content）
    #[serde(default)]
    pub student_content: Option<String>,
    /// 编辑器结构 JSON（可选，仅用于二次编辑）
    #[serde(default)]
    pub editor_json: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdatePageRequest {
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub student_content: Option<String>,
    #[serde(default)]
    pub editor_json: Option<String>,
    #[serde(default)]
    pub visible: Option<bool>,
    /// 三态：字段缺失＝不改；null/空串＝取消挂课时；有值＝改到该课时
    #[serde(default, deserialize_with = "deserialize_some")]
    pub lesson_id: Option<Option<String>>,
}

/// 让 Option<Option<T>> 能区分“字段缺失”和“显式 null”
fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize)]
pub struct AttachFileRequest {
    #[serde(default)]
    pub lesson_id: Option<String>,
    #[serde(default)]
    pub title: String,
    pub file_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartSessionRequest {
    #[serde(default)]
    pub lesson_id: Option<String>,
    /// 本次上课班级；省略或 null 表示旧课程整门课课堂。
    #[serde(default)]
    pub class_id: Option<String>,
    #[serde(default)]
    pub material_id: Option<String>,
    #[serde(default = "default_follow_enabled")]
    pub follow_enabled: bool,
}

fn default_follow_enabled() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct GotoRequest {
    #[serde(default)]
    pub material_id: Option<String>,
    #[serde(default)]
    pub follow_enabled: Option<bool>,
    /// 教师端「全屏课件」开关；单独传时只切换全屏状态，不动当前投屏课件。
    #[serde(default)]
    pub stage_fullscreen: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct VisibleRequest {
    pub visible: bool,
}

// ---------------- handler ----------------

pub async fn list_lessons(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st.teaching.list_lessons(&account, &course_id).await?;
    let items: Vec<LessonJson> = list.iter().map(LessonJson::from).collect();
    Ok(Json(serde_json::json!({ "lessons": items })))
}

pub async fn create_lesson(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<CreateLessonRequest>,
) -> Result<Json<LessonJson>, ApiError> {
    let lesson = st
        .teaching
        .create_lesson(&account, &course_id, &req.title, &req.summary)
        .await?;
    invalidate_course_cache(&st, lesson.course_id.as_str()).await;
    Ok(Json(LessonJson::from(&lesson)))
}

pub async fn update_lesson(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<UpdateLessonRequest>,
) -> Result<Json<LessonJson>, ApiError> {
    let lesson = st
        .teaching
        .update_lesson(&account, &id, &req.title, &req.summary, req.visible)
        .await?;
    invalidate_course_cache(&st, lesson.course_id.as_str()).await;
    Ok(Json(LessonJson::from(&lesson)))
}

pub async fn delete_lesson(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let lesson = st.teaching.delete_lesson(&account, &id).await?;
    invalidate_course_cache(&st, lesson.course_id.as_str()).await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn move_lesson(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<MoveRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st.teaching.move_lesson(&account, &id, req.dir).await?;
    if let Some(first) = list.first() {
        invalidate_course_cache(&st, first.course_id.as_str()).await;
    }
    let lessons: Vec<LessonJson> = list.iter().map(LessonJson::from).collect();
    Ok(Json(serde_json::json!({ "ok": true, "lessons": lessons })))
}

pub async fn move_material(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<MoveRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st.teaching.move_material(&account, &id, req.dir).await?;
    if let Some(first) = list.first() {
        invalidate_course_cache(&st, first.course_id.as_str()).await;
    }
    let items = materials_json(&st, &list).await?;
    Ok(Json(serde_json::json!({ "ok": true, "materials": items })))
}

async fn material_json(st: &AppState, m: &Material) -> Result<MaterialJson, ApiError> {
    let file = match &m.file_id {
        Some(fid) => st.uploads.find_file(fid).await?,
        None => None,
    };
    Ok(MaterialJson::from_domain(m, file.as_ref()))
}

/// 批量拼课件列表：一次取回该课程全部文件元信息再按 file_id 匹配，
/// 消掉逐条 find_file 的 N+1（课件多时原来每条一次往返）。
async fn materials_json(st: &AppState, list: &[Material]) -> Result<Vec<MaterialJson>, ApiError> {
    let mut items = Vec::with_capacity(list.len());
    if list.is_empty() {
        return Ok(items);
    }
    // 只查询当前列表实际引用的 ID，避免把课程全部历史文件都拉回来。
    let ids: Vec<String> = list
        .iter()
        .filter_map(|m| m.file_id.clone())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    let files = st.uploads.find_files(&ids).await?;
    let by_id: std::collections::HashMap<&str, &CourseFile> =
        files.iter().map(|f| (f.id.as_str(), f)).collect();
    for m in list {
        let file = m.file_id.as_deref().and_then(|fid| by_id.get(fid).copied());
        items.push(MaterialJson::from_domain(m, file));
    }
    Ok(items)
}

pub async fn list_materials(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st.teaching.list_materials(&account, &course_id).await?;
    let items = materials_json(&st, &list).await?;
    Ok(Json(serde_json::json!({ "materials": items })))
}

pub async fn create_page(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<CreatePageRequest>,
) -> Result<Json<MaterialJson>, ApiError> {
    let m = st
        .teaching
        .create_page(
            &account,
            PageCommand {
                course_id,
                lesson_id: req.lesson_id,
                title: req.title,
                content: req.content,
                student_content: req.student_content,
                editor_json: req.editor_json,
            },
        )
        .await?;
    let j = material_json(&st, &m).await?;
    invalidate_course_cache(&st, m.course_id.as_str()).await;
    Ok(Json(j))
}

pub async fn update_material(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<UpdatePageRequest>,
) -> Result<Json<MaterialJson>, ApiError> {
    let lesson_id = req.lesson_id.map(|v| {
        v.and_then(|s| {
            let t = s.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        })
    });
    let m = st
        .teaching
        .update_page(
            &account,
            &id,
            application::teaching::PageUpdate {
                title: &req.title,
                content: &req.content,
                student_content: req.student_content.as_deref(),
                editor_json: req.editor_json.as_deref(),
                visible: req.visible,
                lesson_id,
            },
        )
        .await?;
    let j = material_json(&st, &m).await?;
    invalidate_course_cache(&st, m.course_id.as_str()).await;
    Ok(Json(j))
}

pub async fn toggle_material(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<VisibleRequest>,
) -> Result<Json<MaterialJson>, ApiError> {
    let m = st
        .teaching
        .set_material_visible(&account, &id, req.visible)
        .await?;
    let j = material_json(&st, &m).await?;
    invalidate_course_cache(&st, m.course_id.as_str()).await;
    Ok(Json(j))
}

pub async fn delete_material(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let m = st.teaching.delete_material(&account, &id).await?;
    invalidate_course_cache(&st, m.course_id.as_str()).await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn attach_file(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<AttachFileRequest>,
) -> Result<Json<MaterialJson>, ApiError> {
    let m = st
        .teaching
        .attach_file(
            &account,
            &course_id,
            req.lesson_id,
            &req.title,
            &req.file_id,
        )
        .await?;
    let j = material_json(&st, &m).await?;
    invalidate_course_cache(&st, m.course_id.as_str()).await;
    Ok(Json(j))
}

pub async fn start_session(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<StartSessionRequest>,
) -> Result<Json<LiveJson>, ApiError> {
    let s = st
        .teaching
        .start(
            &account,
            &course_id,
            req.lesson_id,
            req.material_id,
            req.follow_enabled,
            req.class_id,
        )
        .await?;
    let view = st.teaching.teacher_live(&account, &course_id).await?;
    let _ = s;
    st.caches.invalidate_live(&course_id).await;
    match view {
        Some(v) => Ok(Json(LiveJson::from_view(&v))),
        None => Err(ApiError(domain::error::DomainError::internal(
            "会话创建后读取失败",
        ))),
    }
}

pub async fn teacher_live(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match st.teaching.teacher_live(&account, &course_id).await? {
        Some(v) => Ok(Json(serde_json::json!({ "live": LiveJson::from_view(&v) }))),
        None => Ok(Json(serde_json::json!({ "live": null }))),
    }
}

pub async fn goto_material(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<GotoRequest>,
) -> Result<Json<SessionJson>, ApiError> {
    let mut s = if req.material_id.is_some() {
        st.teaching
            .goto(&account, &id, req.material_id.clone())
            .await?
    } else if let Some(follow) = req.follow_enabled {
        st.teaching.set_follow(&account, &id, follow).await?
    } else if let Some(stage) = req.stage_fullscreen {
        st.teaching
            .set_stage_fullscreen(&account, &id, stage)
            .await?
    } else {
        // 兼容旧客户端：空 PATCH 仍按原来的 goto(None) 处理。
        st.teaching.goto(&account, &id, None).await?
    };
    if let Some(follow_enabled) = req.follow_enabled {
        if s.follow_enabled != follow_enabled {
            s = st
                .teaching
                .set_follow(&account, &id, follow_enabled)
                .await?;
        }
    }
    if let Some(stage_fullscreen) = req.stage_fullscreen {
        if s.stage_fullscreen != stage_fullscreen {
            s = st
                .teaching
                .set_stage_fullscreen(&account, &id, stage_fullscreen)
                .await?;
        }
    }
    st.caches.invalidate_live(s.course_id.as_str()).await;
    Ok(Json(SessionJson::from(&s)))
}

pub async fn end_session(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
) -> Result<Json<SessionJson>, ApiError> {
    let s = st.teaching.end(&account, &id).await?;
    st.caches.invalidate_live(s.course_id.as_str()).await;
    Ok(Json(SessionJson::from(&s)))
}

// ---------------- 课堂课件：学生作答 / 教师统计 ----------------

#[derive(Debug, Deserialize)]
pub struct AnswerItem {
    #[serde(default)]
    pub qid: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Deserialize)]
pub struct SubmitAnswersRequest {
    #[serde(default)]
    pub student_id: String,
    #[serde(default)]
    pub student_name: String,
    #[serde(default)]
    pub answers: Vec<AnswerItem>,
}

/// POST /api/courses/:id/materials/:mid/answers —— 学生提交答案。
/// 带有效学生 token 时学号姓名以账号为准（防冒名）；未登录保留匿名自报兼容，但匿名不得 reclaim 他人占位。
pub async fn submit_answers(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path((course_id, material_id)): Path<(String, String)>,
    Json(req): Json<SubmitAnswersRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (sid, sname, authenticated) = match student {
        Some(a) => (a.id.as_str().to_string(), a.real_name.clone(), true),
        None => (req.student_id, req.student_name, false),
    };
    let outcome = st
        .deck
        .submit(
            &course_id,
            &material_id,
            StudentInfo {
                key: sid,
                name: sname,
                authenticated,
            },
            req.answers
                .into_iter()
                .map(|a| SubmitItem {
                    question_id: a.qid,
                    value: a.value,
                })
                .collect(),
        )
        .await?;
    let results: Vec<serde_json::Value> = outcome
        .results
        .iter()
        .map(|r| serde_json::json!({ "qid": r.question_id, "correct": r.correct }))
        .collect();
    Ok(Json(serde_json::json!({
        "ok": true,
        "accepted": outcome.accepted,
        "results": results,
    })))
}

#[derive(Debug, Deserialize)]
pub struct MyAnswersQuery {
    #[serde(default)]
    pub student_id: String,
    /// 匿名通道的二次校验：姓名需与该学号提交时记录的一致
    #[serde(default)]
    pub student_name: String,
}

/// GET /api/courses/:id/materials/:mid/answers?student_id=xxx
/// 学生复习时回显自己填过的答案与对错（只返回本人，不含标准答案）
pub async fn my_answers(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path((course_id, material_id)): Path<(String, String)>,
    Query(q): Query<MyAnswersQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // 登录学生只能查本人，忽略 query 里自报的学号；匿名则必须学号+姓名都对得上
    let (sid, expect_name) = match student {
        Some(a) => (a.id.as_str().to_string(), None),
        None => {
            if q.student_name.trim().is_empty() {
                return Err(ApiError(domain::error::DomainError::invalid(
                    "请先填写学号和姓名",
                )));
            }
            (q.student_id, Some(q.student_name.as_str()))
        }
    };
    let list = st
        .deck
        .my_answers(&course_id, &material_id, &sid, expect_name)
        .await?;
    let items: Vec<serde_json::Value> = list
        .iter()
        .map(|a| {
            serde_json::json!({
                "qid": a.question_id,
                "value": a.answer,
                "correct": a.correct,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "answers": items })))
}

/// GET /api/teacher/materials/:mid/answers —— 教师查看某份课件的作答统计
pub async fn answer_stats(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(material_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let s = st.deck.stats(&account, &material_id).await?;
    let questions: Vec<serde_json::Value> = s
        .questions
        .iter()
        .map(|q| {
            serde_json::json!({
                "qid": q.question_id,
                "type": q.q_type,
                "question": q.question,
                "total": q.total,
                "correct": q.correct,
            })
        })
        .collect();
    let students: Vec<serde_json::Value> = s
        .students
        .iter()
        .map(|stu| {
            serde_json::json!({
                "student_key": stu.student_key,
                "student_name": stu.student_name,
                "updated_at": stu.updated_at,
                "items": stu.items.iter().map(|i| serde_json::json!({
                    "qid": i.question_id,
                    "answer": i.answer,
                    "correct": i.correct,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "material_id": s.material_id,
        "course_id": s.course_id,
        "title": s.title,
        "questions": questions,
        "students": students,
    })))
}

// ---------------- 课堂看板 ----------------

#[derive(Debug, Deserialize)]
pub struct BoardQuery {
    #[serde(default)]
    pub lesson_id: Option<String>,
}

fn pct(part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        0
    } else {
        (part * 100 / whole).clamp(0, 100)
    }
}

/// GET /api/teacher/courses/:id/board?lesson_id=xxx —— 一节课的完成度/正确率看板
pub async fn lesson_board(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Query(q): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let b = st
        .deck
        .board(&account, &course_id, q.lesson_id.as_deref())
        .await?;
    let materials: Vec<serde_json::Value> = b
        .materials
        .iter()
        .map(|m| {
            serde_json::json!({
                "id": m.id,
                "title": m.title,
                "question_count": m.question_count,
                "questions": m.questions.iter().map(|q| serde_json::json!({
                    "qid": q.question_id,
                    "type": q.q_type,
                    "question": q.question,
                    "total": q.total,
                    "correct": q.correct,
                })).collect::<Vec<_>>(),
                "students": m.students,
            })
        })
        .collect();
    let students: Vec<serde_json::Value> = b
        .students
        .iter()
        .map(|s| {
            serde_json::json!({
                "student_key": s.student_key,
                "student_name": s.student_name,
                "total": s.total,
                "answered": s.answered,
                "correct": s.correct,
                "completion": pct(s.answered, s.total),
                "accuracy": pct(s.correct, s.answered),
            })
        })
        .collect();
    let missing: Vec<serde_json::Value> = b
        .missing
        .iter()
        .map(|m| serde_json::json!({ "student_key": m.key, "student_name": m.name }))
        .collect();
    Ok(Json(serde_json::json!({
        "course_id": b.course_id,
        "lesson_id": b.lesson_id,
        "roster_total": b.roster_total,
        "missing": missing,
        "total_questions": b.total_questions,
        "answered_slots": b.answered_slots,
        "correct_slots": b.correct_slots,
        "completion": pct(b.answered_slots, b.total_questions * (b.students.len() as i64).max(1)),
        "accuracy": pct(b.correct_slots, b.answered_slots),
        "materials": materials,
        "students": students,
    })))
}

// ---------------- 成长曲线 ----------------

/// GET /api/teacher/courses/:id/growth —— 班级一条线 + 每个学生一条线。
pub async fn growth_curve(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let g = st.deck.growth(&account, &course_id).await?;
    let points: Vec<serde_json::Value> = g
        .points
        .iter()
        .map(|p| {
            serde_json::json!({
                "material_id": p.material_id,
                "title": p.title,
                "lesson_title": p.lesson_title,
                "questions": p.questions,
                "answered": p.answered,
                "correct": p.correct,
                "students": p.students,
            })
        })
        .collect();
    let students: Vec<serde_json::Value> = g
        .students
        .iter()
        .map(|s| {
            serde_json::json!({
                "key": s.key,
                "name": s.name,
                "answered": s.answered,
                "correct": s.correct,
                "accuracy": pct(s.correct, s.answered),
                "rates": s.rates,
                "trend": s.trend,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "course_id": g.course_id,
        "points": points,
        "class_rates": g.class_rates,
        "students": students,
        "roster_total": g.roster_total,
    })))
}

/// GET /api/courses/:id/my-growth?student_id=xxx —— 学生自己的班级排名进退步。
/// 匿名可查（与 my-answers 同口径），只回传本人名次，不含其他同学分数。
pub async fn my_growth(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path(course_id): Path<String>,
    Query(q): Query<MyAnswersQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (sid, expect_name) = match student {
        Some(a) => (a.id.as_str().to_string(), None),
        None => {
            if q.student_name.trim().is_empty() {
                return Err(ApiError(domain::error::DomainError::invalid(
                    "请先填写学号和姓名",
                )));
            }
            (q.student_id, Some(q.student_name.as_str()))
        }
    };
    let g = st
        .deck
        .student_growth(&course_id, &sid, expect_name)
        .await?;
    let points: Vec<serde_json::Value> = g
        .points
        .iter()
        .map(|p| {
            serde_json::json!({
                "material_id": p.material_id,
                "title": p.title,
                "lesson_title": p.lesson_title,
                "questions": p.questions,
                "rank": p.rank,
                "total": p.total,
                "answered": p.answered,
                "correct": p.correct,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "course_id": g.course_id,
        "student_key": g.student_key,
        "points": points,
        "trend": g.trend,
        "recent": g.recent,
        "roster_total": g.roster_total,
    })))
}

// ---------------- 讨论区 ----------------

#[derive(Debug, Deserialize)]
pub struct SetDiscussionRequest {
    pub open: bool,
}

#[derive(Debug, Deserialize)]
pub struct TeacherReplyRequest {
    pub body: String,
    /// 可选：针对哪条发言回复（学生端会显示引用）
    #[serde(default)]
    pub reply_to: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct PostDiscussionRequest {
    #[serde(default)]
    pub student_id: String,
    #[serde(default)]
    pub student_name: String,
    #[serde(default)]
    pub body: String,
    /// “就这道错题提问”时带上：课件 / 题号 / 题干 / 学生自己的答案
    #[serde(default)]
    pub material_id: Option<String>,
    #[serde(default)]
    pub question_id: Option<String>,
    #[serde(default)]
    pub question_text: Option<String>,
    #[serde(default)]
    pub student_answer: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DiscussionQuery {
    /// 兼容旧客户端字段；服务端始终忽略它并使用当前登录账号。
    #[serde(rename = "student_id", default)]
    #[allow(dead_code)]
    pub student_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LikeDiscussionRequest {
    #[serde(default)]
    pub student_id: String,
    /// 匿名通道的二次校验：姓名需与名册/历史发言一致
    #[serde(default)]
    pub student_name: String,
    /// true = 点赞，false = 取消
    pub liked: bool,
}

fn discussion_json(v: &MessageView) -> serde_json::Value {
    let m = &v.message;
    serde_json::json!({
        "id": m.id,
        "student_key": m.student_key,
        "student_name": m.student_name,
        "body": m.body,
        "material_id": m.material_id,
        "question_id": m.question_id,
        "question_text": m.question_text,
        "student_answer": m.student_answer,
        "reply_to": m.reply_to,
        "is_teacher": m.is_teacher,
        "likes": v.likes,
        "created_at": m.created_at,
    })
}

// ---------------- 学生端高频读：进程缓存 + 版本号 ----------------
//
// 5000 个学生每 4 秒轮询一次「投屏 + 讨论区」，聚合起来是 ~2500 rps。
// 这里的做法是：
//   1) 内容没变 → 版本号相同 → 只回 {"unchanged":true}（几十字节，不查库）；
//   2) 内容变了 → 同一门课的并发请求合并成一次查询（单飞 + 短 TTL）；
//   3) 命中时直接拼字节，不做二次序列化。

use axum::response::Response;

use crate::cache::json_bytes_response as json_response;

fn push_raw(out: &mut Vec<u8>, raw: &str) {
    out.extend_from_slice(raw.as_bytes());
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    match serde_json::to_vec(s) {
        Ok(v) => out.extend_from_slice(&v),
        Err(_) => out.extend_from_slice(b"\"\""),
    }
}

fn push_liked(out: &mut Vec<u8>, ids: &[i64]) {
    push_raw(out, ",\"liked\":[");
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(id.to_string().as_bytes());
    }
    out.push(b']');
}

/// 学生端「当前投屏」的值字节：`null` 或一个对象（不含 `"live":` 前缀）
async fn cached_live(st: &AppState, course_id: &str) -> Result<Arc<Vec<u8>>, ApiError> {
    let caches = st.caches.clone();
    let svc = st.teaching.clone();
    let cid = course_id.to_string();
    caches
        .live
        .get_or_load(cid.clone(), move || {
            let svc = svc.clone();
            let cid = cid.clone();
            async move {
                let bytes = match svc.public_live(&cid).await? {
                    Some(v) => serde_json::to_vec(&LiveJson::from_view(&v)).map_err(|e| {
                        ApiError(domain::error::DomainError::internal(e.to_string()))
                    })?,
                    None => b"null".to_vec(),
                };
                Ok::<Arc<Vec<u8>>, ApiError>(Arc::new(bytes))
            }
        })
        .await
}

/// 讨论区共享部分：开关 + 已序列化的消息数组（不含个人点赞状态）
async fn cached_disc(st: &AppState, course_id: &str) -> Result<Arc<DiscShared>, ApiError> {
    let caches = st.caches.clone();
    let svc = st.discussion.clone();
    let cid = course_id.to_string();
    caches
        .disc
        .get_or_load(cid.clone(), move || {
            let svc = svc.clone();
            let cid = cid.clone();
            async move {
                let (open, views) = svc.public_shared(&cid, 200).await?;
                let items: Vec<serde_json::Value> = views.iter().map(discussion_json).collect();
                let bytes = serde_json::to_vec(&items)
                    .map_err(|e| ApiError(domain::error::DomainError::internal(e.to_string())))?;
                Ok::<Arc<DiscShared>, ApiError>(Arc::new(DiscShared {
                    open,
                    messages: Arc::new(bytes),
                }))
            }
        })
        .await
}

/// 某人在本课赞过的消息 id（很少变，缓存久一点）
async fn cached_liked(
    st: &AppState,
    course_id: &str,
    student_key: &str,
) -> Result<Arc<Vec<i64>>, ApiError> {
    let key = format!("{course_id}|{}", student_key.trim().to_lowercase());
    let caches = st.caches.clone();
    let svc = st.discussion.clone();
    let cid = course_id.to_string();
    let sk = student_key.to_string();
    caches
        .liked
        .get_or_load(key, move || {
            let svc = svc.clone();
            async move {
                let ids = svc.liked_ids(&cid, &sk).await?;
                Ok::<Arc<Vec<i64>>, ApiError>(Arc::new(ids))
            }
        })
        .await
}

/// 共享课堂快照按课程缓存；班级授权必须逐账号校验，不能把某个学生的 null 写进共享缓存。
async fn live_for_student(
    st: &AppState,
    course_id: &str,
    platform_user_id: &str,
) -> Result<Arc<Vec<u8>>, ApiError> {
    let bytes = cached_live(st, course_id).await?;
    if bytes.as_slice() == b"null" {
        return Ok(bytes);
    }
    let live: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError(domain::error::DomainError::internal(e.to_string())))?;
    let class_id = live.get("class_id").and_then(|v| v.as_str());
    if !st
        .teaching
        .student_can_see_session(course_id, class_id, platform_user_id)
        .await?
    {
        return Ok(Arc::new(b"null".to_vec()));
    }
    Ok(bytes)
}

/// GET /api/courses/:id/follow?v=&student_id=
///
/// 学生端唯一的轮询入口：一次拿「当前投屏 + 讨论区」。
/// 原来两个接口各查 5 次库，现在合并成一个，且内容没变时只回 `{"unchanged":true}`。
pub async fn public_follow(
    State(st): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(course_id): Path<String>,
    Query(q): Query<FollowQuery>,
) -> Result<Response, ApiError> {
    let ver = st.caches.version(&course_id).await;
    if q.v.as_deref() == Some(ver.as_str()) {
        let mut out = Vec::with_capacity(48);
        out.push(b'{');
        push_raw(&mut out, "\"v\":");
        push_str(&mut out, &ver);
        push_raw(&mut out, ",\"unchanged\":true}");
        return Ok(json_response(out));
    }

    let live = live_for_student(&st, &course_id, user.id.as_str()).await?;
    let disc = cached_disc(&st, &course_id).await?;
    // 点赞状态是账号级隐私数据：只读取当前登录账号，忽略客户端 student_id。
    let liked = cached_liked(&st, &course_id, user.id.as_str()).await?;

    let mut out = Vec::with_capacity(live.len() + disc.messages.len() + 96);
    out.push(b'{');
    push_raw(&mut out, "\"v\":");
    push_str(&mut out, &ver);
    push_raw(&mut out, ",\"unchanged\":false,\"live\":");
    out.extend_from_slice(&live);
    push_raw(&mut out, ",\"open\":");
    push_raw(&mut out, if disc.open { "true" } else { "false" });
    push_raw(&mut out, ",\"messages\":");
    out.extend_from_slice(&disc.messages);
    push_liked(&mut out, &liked);
    out.push(b'}');
    Ok(json_response(out))
}

#[derive(Debug, Deserialize)]
pub struct FollowQuery {
    /// 客户端上次拿到的版本号；与服务器一致就只回「没变」
    #[serde(default)]
    pub v: Option<String>,
    /// 兼容旧客户端字段；服务端始终忽略它并使用当前登录账号。
    #[serde(rename = "student_id", default)]
    #[allow(dead_code)]
    pub student_id: Option<String>,
}

/// GET /api/courses/:id/discussion —— 学生端：开关状态 + 消息（含赞数）
pub async fn public_discussion(
    State(st): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(course_id): Path<String>,
    Query(_q): Query<DiscussionQuery>,
) -> Result<Response, ApiError> {
    let disc = cached_disc(&st, &course_id).await?;
    // 点赞状态是账号级隐私数据：只读取当前登录账号，忽略客户端 student_id。
    let liked = cached_liked(&st, &course_id, user.id.as_str()).await?;
    let mut out = Vec::with_capacity(disc.messages.len() + 64);
    out.push(b'{');
    push_raw(&mut out, "\"open\":");
    push_raw(&mut out, if disc.open { "true" } else { "false" });
    push_raw(&mut out, ",\"messages\":");
    out.extend_from_slice(&disc.messages);
    push_liked(&mut out, &liked);
    out.push(b'}');
    Ok(json_response(out))
}

/// POST /api/courses/:id/discussion —— 学生发言（必须老师已开放）
pub async fn post_discussion(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path(course_id): Path<String>,
    Json(req): Json<PostDiscussionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (sid, sname, authenticated) = match student {
        Some(a) => (a.id.as_str().to_string(), a.real_name.clone(), true),
        None => (req.student_id, req.student_name, false),
    };
    let msg = st
        .discussion
        .post(
            &course_id,
            StudentInfo {
                key: sid,
                name: sname,
                authenticated,
            },
            &req.body,
            QuestionRef {
                material_id: req.material_id,
                question_id: req.question_id,
                question_text: req.question_text,
                student_answer: req.student_answer,
            },
        )
        .await?;
    st.caches.invalidate_discussion(&course_id).await;
    Ok(Json(serde_json::json!({
        "ok": true,
        "message": discussion_json(&MessageView {
            message: msg,
            likes: 0,
            liked_by_me: false,
        }),
    })))
}

/// POST /api/courses/:id/discussion/:mid/like —— 学生对某条发言点赞 / 取消
pub async fn like_discussion(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Path((course_id, message_id)): Path<(String, i64)>,
    Json(req): Json<LikeDiscussionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (sid, sname, authenticated) = match student {
        Some(a) => (a.id.as_str().to_string(), a.real_name.clone(), true),
        None => (req.student_id, req.student_name, false),
    };
    let (liked, likes) = st
        .discussion
        .like(
            &course_id,
            message_id,
            StudentInfo {
                key: sid,
                name: sname,
                authenticated,
            },
            req.liked,
        )
        .await?;
    st.caches.invalidate_discussion(&course_id).await;
    Ok(Json(serde_json::json!({
        "ok": true,
        "liked": liked,
        "likes": likes,
    })))
}

/// GET /api/teacher/courses/:id/discussion —— 教师端：开关状态 + 消息
pub async fn teacher_discussion(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (open, list) = st.discussion.teacher_view(&account, &course_id).await?;
    let messages: Vec<serde_json::Value> = list.iter().map(discussion_json).collect();
    Ok(Json(
        serde_json::json!({ "open": open, "messages": messages }),
    ))
}

/// POST /api/teacher/courses/:id/discussion —— 教师开关讨论区
pub async fn set_discussion(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<SetDiscussionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let open = st
        .discussion
        .set_open(&account, &course_id, req.open)
        .await?;
    st.caches.invalidate_discussion(&course_id).await;
    Ok(Json(serde_json::json!({ "ok": true, "open": open })))
}

/// POST /api/teacher/courses/:id/discussion/reply —— 教师在讨论区发言
pub async fn teacher_reply(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<TeacherReplyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let msg = st
        .discussion
        .teacher_post(&account, &course_id, &req.body, req.reply_to)
        .await?;
    st.caches.invalidate_discussion(&course_id).await;
    Ok(Json(serde_json::json!({
        "ok": true,
        "message": discussion_json(&MessageView {
            message: msg,
            likes: 0,
            liked_by_me: false,
        }),
    })))
}

/// DELETE /api/teacher/courses/:id/discussion/:mid —— 教师删掉一条发言（连同点赞）
pub async fn delete_discussion(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((course_id, message_id)): Path<(String, i64)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.discussion
        .teacher_delete(&account, &course_id, message_id)
        .await?;
    st.caches.invalidate_discussion(&course_id).await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// 学生端：课时 + 课件清单（只返回可见内容）
/// 学生端「课时 + 课件」。老师改课件才变，缓存 30 秒并在写操作处主动失效；
/// 一次查询后全校共享，5000 人同时进课时不会产生 5000×4 次 SQL。
pub async fn public_lessons(
    State(st): State<AppState>,
    _user: CurrentUser,
    Path(course_id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    let caches = st.caches.clone();
    let svc = st.teaching.clone();
    let uploads = st.uploads.clone();
    let cid = course_id.clone();
    let c = caches
        .lessons
        .get_or_load(cid.clone(), move || {
            let svc = svc.clone();
            let uploads = uploads.clone();
            let cid = cid.clone();
            async move {
                let (lessons, materials) = svc.public_materials(&cid).await?;
                let lessons_json: Vec<LessonJson> = lessons.iter().map(LessonJson::from).collect();
                // 一次取回本课程文件元信息，避免每份文件型课件都单独查一次库
                let files = uploads.list_files(&cid).await?;
                let file_map: std::collections::HashMap<&str, &CourseFile> =
                    files.iter().map(|f| (f.id.as_str(), f)).collect();
                let mut materials_json = Vec::with_capacity(materials.len());
                for m in &materials {
                    let file = m
                        .file_id
                        .as_deref()
                        .and_then(|fid| file_map.get(fid).copied());
                    materials_json.push(MaterialJson::from_domain(m, file));
                }
                let bytes = serde_json::to_vec(&serde_json::json!({
                    "lessons": lessons_json,
                    "materials": materials_json,
                }))
                .map_err(|e| ApiError(domain::error::DomainError::internal(e.to_string())))?;
                Ok::<CachedJson, ApiError>(CachedJson::new(bytes))
            }
        })
        .await?;
    let inm = headers
        .get(axum::http::header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok());
    Ok(crate::cache::cached_json_response(&c, inm))
}

#[derive(Debug, Deserialize)]
pub struct RosterBody {
    /// 教师粘贴的原始文本：每行“学号”或“学号,姓名”
    #[serde(default)]
    pub text: String,
}

/// GET /api/teacher/courses/:id/roster —— 读取班级自动成员和课程例外学生
pub async fn get_roster(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let entries = st.deck.roster_entries(&account, &course_id).await?;
    let mut class_students = Vec::new();
    let mut exception_students = Vec::new();
    for (student, source) in entries {
        let value = serde_json::json!({
            "student_key": student.key,
            "student_name": student.name,
        });
        if source == "class_member" {
            class_students.push(value);
        } else {
            exception_students.push(value);
        }
    }
    Ok(Json(serde_json::json!({
        "class_students": class_students,
        "exception_students": exception_students,
        // 兼容旧客户端；总名单仍包含两个来源。
        "students": class_students.iter().chain(exception_students.iter()).collect::<Vec<_>>(),
    })))
}

/// PUT /api/teacher/courses/:id/roster —— 整份替换课程例外名单（粘贴导入）
pub async fn save_roster(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<RosterBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st.deck.save_roster(&account, &course_id, &req.text).await?;
    invalidate_course_cache(&st, &course_id).await;
    let students: Vec<serde_json::Value> = list
        .iter()
        .map(|s| serde_json::json!({ "student_key": s.key, "student_name": s.name }))
        .collect();
    Ok(Json(
        serde_json::json!({ "ok": true, "count": list.len(), "students": students }),
    ))
}

/// GET /api/teacher/courses/:id/classes —— 课程下已挂的教学班
pub async fn get_course_classes(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _ = st.courses.teacher_detail(&account, &course_id).await?;
    let list = st
        .students
        .list_course_classes(&course_id, account.id.as_str())
        .await?;
    let classes: Vec<serde_json::Value> = list.iter().map(course_class_json).collect();
    Ok(Json(serde_json::json!({
        "course_id": course_id,
        "classes": classes,
    })))
}

/// POST /api/teacher/courses/:id/classes —— 给课程添加一个教学班
pub async fn attach_course_class(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Json(req): Json<AttachClassRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let class_id = req.class_id.trim();
    if class_id.is_empty() {
        return Err(ApiError(domain::error::DomainError::invalid(
            "班级编号不能为空",
        )));
    }
    let _ = st.courses.teacher_detail(&account, &course_id).await?;
    st.students
        .attach_course_class(&course_id, class_id, account.id.as_str())
        .await?;
    st.caches.invalidate_course_list();
    invalidate_course_cache(&st, &course_id).await;
    let list = st
        .students
        .list_course_classes(&course_id, account.id.as_str())
        .await?;
    let classes: Vec<serde_json::Value> = list.iter().map(course_class_json).collect();
    Ok(Json(serde_json::json!({ "ok": true, "classes": classes })))
}

/// DELETE /api/teacher/courses/:id/classes/:class_id —— 从课程移出一个教学班
pub async fn detach_course_class(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((course_id, class_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _ = st.courses.teacher_detail(&account, &course_id).await?;
    st.students
        .detach_course_class(&course_id, &class_id, account.id.as_str())
        .await?;
    st.caches.invalidate_course_list();
    invalidate_course_cache(&st, &course_id).await;
    let list = st
        .students
        .list_course_classes(&course_id, account.id.as_str())
        .await?;
    let classes: Vec<serde_json::Value> = list.iter().map(course_class_json).collect();
    Ok(Json(serde_json::json!({ "ok": true, "classes": classes })))
}

/// 学生端：正在上课 → 当前课件；没在上课 → live: null
pub async fn public_live(
    State(st): State<AppState>,
    user: CurrentUser,
    Path(course_id): Path<String>,
) -> Result<Response, ApiError> {
    // 学生端已经改用 /follow 合并轮询，这里保留给旧客户端和调试用，同样做班级授权。
    let live = live_for_student(&st, &course_id, user.0.id.as_str()).await?;
    let mut out = Vec::with_capacity(live.len() + 10);
    push_raw(&mut out, "{\"live\":");
    out.extend_from_slice(&live);
    out.push(b'}');
    Ok(json_response(out))
}

#[cfg(test)]
mod live_session_tests {
    use super::{GotoRequest, StartSessionRequest};

    #[test]
    fn goto_request_accepts_stage_fullscreen_flag() {
        let only_stage: GotoRequest = serde_json::from_str(r#"{"stage_fullscreen":true}"#).unwrap();
        assert_eq!(only_stage.stage_fullscreen, Some(true));
        assert!(only_stage.material_id.is_none());
        assert!(only_stage.follow_enabled.is_none());

        let with_material: GotoRequest = serde_json::from_str(
            r#"{"material_id":"m1","follow_enabled":false,"stage_fullscreen":false}"#,
        )
        .unwrap();
        assert_eq!(with_material.material_id.as_deref(), Some("m1"));
        assert_eq!(with_material.follow_enabled, Some(false));
        assert_eq!(with_material.stage_fullscreen, Some(false));
    }

    #[test]
    fn start_session_accepts_optional_class_and_rejects_unknown_fields() {
        let request: StartSessionRequest =
            serde_json::from_str(r#"{"class_id":"class-1","follow_enabled":false}"#).unwrap();
        assert_eq!(request.class_id.as_deref(), Some("class-1"));
        assert!(!request.follow_enabled);

        let legacy: StartSessionRequest = serde_json::from_str("{}").unwrap();
        assert!(legacy.class_id.is_none());
        assert!(legacy.follow_enabled);

        assert!(serde_json::from_str::<StartSessionRequest>(r#"{"teacher_id":"other"}"#).is_err());
    }
}

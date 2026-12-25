//! 成绩台账 HTTP 接口：
//! 教师侧
//!   GET  /api/teacher/grades/classes               可见班级（班主任/任课/小管理员/管理员）
//!   GET  /api/teacher/grades/exams?class_id=       班级成绩台账里的考试批次
//!   GET  /api/teacher/grades/analysis?class_id=&exam_name=&subject=&exam_date=
//!                                                  单场考试水平比较（班内/全校名次、班级平均分全校排名、学生进退步）
//!   GET  /api/teacher/grades/trend?class_id=&subject=&exam_name=
//!                                                  纵向趋势（班级平均分跨批次、学生个人系列）
//!   POST /api/teacher/grades/import                线下成绩 Excel 导入（multipart）
//! 学生侧
//!   GET  /api/my-grades?student_id=&student_name=  本人各次成绩、名次与进退步
//! 班主任指派
//!   PUT  /api/schools/:school_id/classes/:class_id/head-teacher   小管理员指派/取消（{teacher_id})
//!   PUT  /api/admin/classes/:class_id/head-teacher                平台管理员指派/取消
//!   GET  /api/schools/:school_id/teachers                         本校可选班主任教师
use axum::extract::{Multipart, Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use application::grade::{
    AnalysisStudent, AnalysisView, ClassAvgRow, ExamBatchView, GradeImportForm, StudentGradeItem,
    TrendView,
};
use domain::error::DomainError;
use domain::grade::ProgressLabel;
use domain::user::Role;

use crate::error::ApiError;
use crate::middleware::{Admin, OptionalStudent, Teacher};
use crate::state::AppState;

fn progress_str(p: ProgressLabel) -> &'static str {
    match p {
        ProgressLabel::Up => "up",
        ProgressLabel::Down => "down",
        ProgressLabel::Flat => "flat",
        ProgressLabel::First => "first",
    }
}

fn batch_json(b: &ExamBatchView) -> Value {
    json!({
        "exam_name": b.exam_name,
        "subject": b.subject,
        "exam_date": b.exam_date,
        "source": b.source,
        "student_count": b.student_count,
        "avg_score_rate": b.avg_rate,
        "full_score": b.full_score,
    })
}

fn student_json(s: &AnalysisStudent) -> Value {
    json!({
        "student_key": s.student_key,
        "student_name": s.student_name,
        "score": s.score,
        "full_score": s.full_score,
        "score_rate": s.score_rate,
        "class_rank": s.class_rank,
        "school_rank": s.school_rank,
        "school_total": s.school_total,
        "prev_exam_name": s.prev_exam_name,
        "prev_exam_date": s.prev_exam_date,
        "prev_rate": s.prev_rate,
        "delta": s.delta,
        "progress": progress_str(s.progress),
    })
}

fn class_avg_json(c: &ClassAvgRow) -> Value {
    json!({
        "class_id": c.class_id,
        "class_name": c.class_name,
        "avg_score_rate": c.avg_rate,
        "student_count": c.student_count,
        "rank": c.rank,
    })
}

fn analysis_json(v: &AnalysisView) -> Value {
    json!({
        "exam": {
            "exam_name": v.exam_name,
            "subject": v.subject,
            "exam_date": v.exam_date,
            "source": v.source,
            "full_score": v.full_score,
        },
        "class": {
            "id": v.class_id,
            "class_name": v.class_name,
            "avg_score_rate": v.class_avg_rate,
            "avg_score": v.class_avg_score,
            "rank_in_school": v.class_rank_in_school,
            "school_class_total": v.school_class_total,
        },
        "school": { "student_total": v.school_student_total },
        "students": v.students.iter().map(student_json).collect::<Vec<_>>(),
        "classes": v.classes.iter().map(class_avg_json).collect::<Vec<_>>(),
    })
}

fn trend_json(v: &TrendView) -> Value {
    json!({
        "class_id": v.class_id,
        "class_name": v.class_name,
        "points": v.points.iter().map(|p| json!({
            "exam_name": p.exam_name,
            "subject": p.subject,
            "exam_date": p.exam_date,
            "avg_score_rate": p.avg_rate,
            "student_count": p.student_count,
            "delta": p.delta,
        })).collect::<Vec<_>>(),
        "students": v.students.iter().map(|s| json!({
            "student_key": s.student_key,
            "student_name": s.student_name,
            "rates": s.rates,
            "recent_delta": s.recent_delta,
            "progress": progress_str(s.progress),
        })).collect::<Vec<_>>(),
    })
}

fn item_json(i: &StudentGradeItem) -> Value {
    json!({
        "exam_name": i.exam_name,
        "subject": i.subject,
        "exam_date": i.exam_date,
        "source": i.source,
        "score": i.score,
        "full_score": i.full_score,
        "score_rate": i.score_rate,
        "class_name": i.class_name,
        "class_rank": i.class_rank,
        "class_total": i.class_total,
        "school_rank": i.school_rank,
        "school_total": i.school_total,
        "prev_rate": i.prev_rate,
        "delta": i.delta,
        "progress": progress_str(i.progress),
    })
}

/// GET /api/teacher/grades/classes
pub async fn my_classes(
    State(st): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let list = st.grades.accessible_classes(&account).await?;
    let items: Vec<Value> = list
        .iter()
        .map(|a| {
            json!({
                "id": a.class.id,
                "class_name": a.class.class_name,
                "class_type": a.class.class_type,
                "enrollment_year": a.class.enrollment_year,
                "school_id": a.class.school_id,
                "owner_id": a.class.owner_id,
                "head_teacher_id": a.class.head_teacher_id,
                "head_teacher_name": a.class.head_teacher_name,
                "student_count": a.class.student_count,
                "status": a.class.status.as_str(),
                "relations": a.relations,
                "subjects": a.subjects,
                "is_head_teacher": a.relations.iter().any(|r| r == "head_teacher"),
            })
        })
        .collect();
    Ok(Json(json!({ "classes": items })))
}

#[derive(Debug, Deserialize)]
pub struct ClassIdQuery {
    pub class_id: String,
}

/// GET /api/teacher/grades/exams?class_id=
pub async fn exams(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Query(q): Query<ClassIdQuery>,
) -> Result<Json<Value>, ApiError> {
    let (class, list) = st.grades.class_exams(&account, &q.class_id).await?;
    Ok(Json(json!({
        "class_id": class.id,
        "class_name": class.class_name,
        "exams": list.iter().map(batch_json).collect::<Vec<_>>(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct AnalysisQuery {
    pub class_id: String,
    pub exam_name: String,
    #[serde(default)]
    pub subject: String,
    pub exam_date: String,
}

/// GET /api/teacher/grades/analysis —— 水平比较 + 学生进退步。
pub async fn analysis(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Query(q): Query<AnalysisQuery>,
) -> Result<Json<Value>, ApiError> {
    let v = st
        .grades
        .analysis(
            &account,
            &q.class_id,
            &q.exam_name,
            &q.subject,
            &q.exam_date,
        )
        .await?;
    Ok(Json(analysis_json(&v)))
}

#[derive(Debug, Deserialize)]
pub struct TrendQuery {
    pub class_id: String,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub exam_name: Option<String>,
}

/// GET /api/teacher/grades/trend —— 纵向比较（班级平均分趋势 + 学生个人系列）。
pub async fn trend(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Query(q): Query<TrendQuery>,
) -> Result<Json<Value>, ApiError> {
    let v = st
        .grades
        .trend(
            &account,
            &q.class_id,
            q.subject.as_deref(),
            q.exam_name.as_deref(),
        )
        .await?;
    Ok(Json(trend_json(&v)))
}

/// POST /api/teacher/grades/import —— multipart：class_id / exam_name / subject / exam_date / full_score + file
pub async fn import_offline(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let mut form = GradeImportForm::default();
    let mut file_name = String::new();
    let mut bytes: Vec<u8> = Vec::new();
    let limit = st.max_upload_bytes.min(12 * 1024 * 1024);
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError(DomainError::invalid(format!("表单读取失败：{e}"))))?
    {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "class_id" | "exam_name" | "subject" | "exam_date" | "full_score" => {
                let text = field
                    .text()
                    .await
                    .map_err(|e| ApiError(DomainError::invalid(format!("表单读取失败：{e}"))))?;
                match name.as_str() {
                    "class_id" => form.class_id = text,
                    "exam_name" => form.exam_name = text,
                    "subject" => form.subject = text,
                    "exam_date" => form.exam_date = text,
                    "full_score" => form.full_score = text,
                    _ => {}
                }
            }
            "file" => {
                file_name = field.file_name().unwrap_or("grades.xlsx").to_string();
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError(DomainError::invalid(format!("文件读取失败：{e}"))))?;
                if data.len() > limit {
                    return Err(ApiError(DomainError::invalid(format!(
                        "文件过大，最大 {} MB",
                        limit / 1024 / 1024
                    ))));
                }
                bytes = data.to_vec();
            }
            _ => {
                // 丢弃未识别字段，避免大字段占内存
                let _ = field.bytes().await;
            }
        }
    }
    if bytes.is_empty() {
        return Err(ApiError(DomainError::invalid(
            "请选择成绩 Excel 文件（.xlsx）",
        )));
    }
    let res = st
        .grades
        .import_offline(&account, form, &file_name, &bytes)
        .await?;
    Ok(Json(json!({
        "ok": true,
        "class_id": res.class_id,
        "class_name": res.class_name,
        "exam_name": res.exam_name,
        "subject": res.subject,
        "exam_date": res.exam_date,
        "written": res.written,
        "errors": res.errors,
    })))
}

#[derive(Debug, Deserialize)]
pub struct MyGradesQuery {
    #[serde(default)]
    pub student_id: Option<String>,
    #[serde(default)]
    pub student_name: Option<String>,
}

/// GET /api/my-grades —— 登录学生只查本人；匿名通道必须学号+姓名且与台账记录一致。
pub async fn my_grades(
    State(st): State<AppState>,
    OptionalStudent(student): OptionalStudent,
    Query(q): Query<MyGradesQuery>,
) -> Result<Json<Value>, ApiError> {
    let (key, expect_name) = match student {
        Some(a) => (a.id.as_str().to_string(), None),
        None => {
            let sid = q.student_id.clone().unwrap_or_default();
            let name = q.student_name.clone().unwrap_or_default();
            if sid.trim().is_empty() || name.trim().is_empty() {
                return Err(ApiError(DomainError::invalid("请先填写学号和姓名")));
            }
            (sid, Some(name))
        }
    };
    let view = st
        .grades
        .student_grades(&key, expect_name.as_deref())
        .await?;
    let items: Vec<Value> = view.items.iter().map(item_json).collect();
    Ok(Json(json!({
        "student_key": view.student_key,
        "student_name": view.student_name,
        "items": items,
        "total": items.len(),
    })))
}

// ---------------- 班主任指派 ----------------

fn class_json(c: &domain::class::SchoolClass) -> Value {
    json!({
        "id": c.id,
        "class_name": c.class_name,
        "class_type": c.class_type,
        "enrollment_year": c.enrollment_year,
        "owner_id": c.owner_id,
        "school_id": c.school_id,
        "status": c.status.as_str(),
        "head_teacher_id": c.head_teacher_id,
        "head_teacher_name": c.head_teacher_name,
        "student_count": c.student_count,
    })
}

#[derive(Debug, Deserialize)]
pub struct HeadTeacherBody {
    #[serde(default)]
    pub teacher_id: Option<String>,
}

/// PUT /api/schools/:school_id/classes/:class_id/head-teacher —— 小管理员指派/取消班主任。
pub async fn school_set_head_teacher(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, class_id)): Path<(String, String)>,
    Json(body): Json<HeadTeacherBody>,
) -> Result<Json<Value>, ApiError> {
    let c = st
        .students
        .school_set_head_teacher(&account, &school_id, &class_id, body.teacher_id.as_deref())
        .await?;
    Ok(Json(json!({ "ok": true, "class": class_json(&c) })))
}

/// PUT /api/admin/classes/:class_id/head-teacher —— 平台管理员指派/取消班主任。
pub async fn admin_set_head_teacher(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(class_id): Path<String>,
    Json(body): Json<HeadTeacherBody>,
) -> Result<Json<Value>, ApiError> {
    let c = st
        .students
        .admin_set_head_teacher(&admin, &class_id, body.teacher_id.as_deref())
        .await?;
    Ok(Json(json!({ "ok": true, "class": class_json(&c) })))
}

/// GET /api/schools/:school_id/teachers —— 本校可选班主任教师（下拉选择用）。
pub async fn school_teacher_options(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if account.role != Role::Teacher && account.role != Role::Admin {
        return Err(ApiError(DomainError::Forbidden));
    }
    let list = st
        .students
        .list_school_teachers(&account, &school_id)
        .await?;
    Ok(Json(json!({
        "school_id": school_id,
        "teachers": list.iter().map(|t| json!({
            "user_id": t.user_id,
            "real_name": t.real_name,
        })).collect::<Vec<_>>(),
    })))
}

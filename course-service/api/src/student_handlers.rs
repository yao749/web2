//! 学生名册 Excel 导入 / 审批的 HTTP 接口。
//! 教师：只能上传 xlsx 送审；管理员：审批、直接导入、浏览/纠错学生库。

use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use application::student_import::MAX_XLSX_BYTES;
use domain::error::DomainError;
use domain::student::{ImportBatch, ImportStatus, RetentionApplication, Student};

use crate::error::ApiError;
use crate::middleware::{Admin, Teacher};
use crate::state::AppState;

fn batch_json(b: &ImportBatch, with_rows: bool) -> Value {
    let mut v = json!({
        "id": b.id,
        "teacher_id": b.teacher_id,
        "teacher_name": b.teacher_name,
        "file_name": b.file_name,
        "status": b.status.as_str(),
        "row_count": b.rows.len(),
        "review_note": b.review_note,
        "reviewed_by": b.reviewed_by,
        "reviewed_at": b.reviewed_at,
        "created_at": b.created_at,
        "school_id": b.school_id,
    });
    if with_rows {
        // 预览最多带前 200 行，避免一次吐几千行
        let preview: Vec<&_> = b.rows.iter().take(200).collect();
        v["rows_preview"] = json!(preview);
    }
    v
}

fn student_json(s: &Student) -> Value {
    json!({
        "id": s.id,
        "school_id": s.school_id,
        "student_no": s.row.student_no,
        "student_name": s.row.student_name,
        "enrollment_year": s.row.enrollment_year,
        "current_cohort_year": s.effective_cohort_year(),
        "class_name": s.row.class_name,
        "class_id": s.class_id,
        "created_at": s.created_at,
    })
}

struct ImportUpload {
    name: String,
    bytes: Vec<u8>,
    school_id: Option<String>,
}

/// 从 multipart 读取文件及管理员选择的学校；学校导入仍兼容仅上传文件。
async fn read_import_upload(mut multipart: Multipart) -> Result<ImportUpload, ApiError> {
    let mut file = None;
    let mut school_id = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError(DomainError::invalid(format!("读取上传失败：{e}"))))?
    {
        match field.name() {
            Some("file") => {
                let name = field.file_name().unwrap_or("students.xlsx").to_string();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError(DomainError::invalid(format!("读取上传失败：{e}"))))?;
                if bytes.len() > MAX_XLSX_BYTES {
                    return Err(ApiError(DomainError::invalid(
                        "Excel 文件太大（上限 10MB）",
                    )));
                }
                file = Some((name, bytes.to_vec()));
            }
            Some("school_id") => {
                let value = field
                    .text()
                    .await
                    .map_err(|e| ApiError(DomainError::invalid(format!("读取上传失败：{e}"))))?
                    .trim()
                    .to_string();
                if !value.is_empty() {
                    school_id = Some(value);
                }
            }
            _ => {}
        }
    }
    let (name, bytes) =
        file.ok_or_else(|| ApiError(DomainError::invalid("没有收到文件（字段名应为 file）")))?;
    Ok(ImportUpload {
        name,
        bytes,
        school_id,
    })
}

async fn read_admin_upload(multipart: Multipart) -> Result<(String, Vec<u8>, String), ApiError> {
    let upload = read_import_upload(multipart).await?;
    let school_id = upload
        .school_id
        .ok_or_else(|| ApiError(DomainError::invalid("管理员导入前必须选择学校")))?;
    Ok((upload.name, upload.bytes, school_id))
}

/// 从 multipart 里取出唯一的文件字段（文件名 + 字节）。
pub(crate) async fn read_upload(multipart: Multipart) -> Result<(String, Vec<u8>), ApiError> {
    let upload = read_import_upload(multipart).await?;
    Ok((upload.name, upload.bytes))
}

/// POST /api/teacher/students/imports —— 教师上传 Excel，生成待审批次。
pub async fn teacher_submit(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let (name, bytes) = read_upload(multipart).await?;
    let batch = st.students.submit(&account, &name, &bytes).await?;
    Ok(Json(batch_json(&batch, false)))
}

/// GET /api/teacher/students/imports —— 教师看自己的批次与审批状态。
pub async fn teacher_list(
    State(st): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let list = st.students.list_mine(&account).await?;
    Ok(Json(
        json!({ "imports": list.iter().map(|b| batch_json(b, false)).collect::<Vec<_>>() }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct AdminListQuery {
    pub status: Option<String>,
}

/// GET /api/admin/students/imports —— 管理员看批次（含行预览）。
pub async fn admin_list_imports(
    State(st): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<AdminListQuery>,
) -> Result<Json<Value>, ApiError> {
    let status = match q.status.as_deref() {
        None | Some("") | Some("all") => None,
        Some(s) => Some(ImportStatus::parse(&s.to_ascii_uppercase())?),
    };
    let list = st.students.list_for_admin(status).await?;
    Ok(Json(
        json!({ "imports": list.iter().map(|b| batch_json(b, true)).collect::<Vec<_>>() }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ReviewBody {
    #[serde(default)]
    pub note: String,
}

/// POST /api/admin/students/imports/:id/approve
pub async fn admin_approve(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    body: Option<Json<ReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    let note = body.map(|b| b.note.clone()).unwrap_or_default();
    let batch = st.students.review(&admin, &id, true, &note).await?;
    Ok(Json(batch_json(&batch, false)))
}

/// POST /api/admin/students/imports/:id/reject
pub async fn admin_reject(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    body: Option<Json<ReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    let note = body.map(|b| b.note.clone()).unwrap_or_default();
    let batch = st.students.review(&admin, &id, false, &note).await?;
    Ok(Json(batch_json(&batch, false)))
}

/// POST /api/schools/:school_id/students/import —— 本校小管理员直接导入学生。
pub async fn school_import_students(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let (name, bytes) = read_upload(multipart).await?;
    let batch = st
        .students
        .school_import(&account, &school_id, &name, &bytes)
        .await?;
    Ok(Json(batch_json(&batch, false)))
}

/// GET /api/schools/:school_id/students —— 本校小管理员查看学生。
pub async fn school_list_students(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Query(q): Query<StudentListQuery>,
) -> Result<Json<Value>, ApiError> {
    let (total, list) = st
        .students
        .list_school_students(&account, &school_id, &q.keyword, q.limit, q.offset)
        .await?;
    Ok(Json(json!({
        "school_id": school_id,
        "total": total,
        "students": list.iter().map(student_json).collect::<Vec<_>>(),
    })))
}

/// POST /api/schools/:school_id/students/delete —— 本校小管理员纠错删除。
pub async fn school_delete_students(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Json(body): Json<DeleteStudentsBody>,
) -> Result<Json<Value>, ApiError> {
    let n = st
        .students
        .delete_school_students(&account, &school_id, &body.ids)
        .await?;
    Ok(Json(json!({"deleted": n})))
}

/// POST /api/schools/:school_id/students/imports —— 小管理员看本校历史导入批次。
pub async fn school_list_imports(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let list = st
        .students
        .list_school_imports(&account, &school_id, None)
        .await?;
    Ok(Json(json!({
        "school_id": school_id,
        "imports": list.iter().map(|b| batch_json(b, false)).collect::<Vec<_>>(),
    })))
}

/// POST /api/schools/:school_id/teachers/import —— 小管理员导入本校教师。
pub async fn school_import_teachers(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let (name, bytes) = read_upload(multipart).await?;
    let report = st
        .teacher_imports
        .school_import(&account, &school_id, &name, &bytes)
        .await?;
    Ok(Json(json!({
        "created": report.created,
        "skipped": report.skipped,
        "errors": report.errors,
        "used_default_password": report.used_default_password,
        "default_password": if report.used_default_password {
            Some(application::teacher_import::DEFAULT_TEACHER_PASSWORD)
        } else { None },
    })))
}

/// POST /api/admin/students/import —— 管理员直接导入（立即入库）。
pub async fn admin_import(
    State(st): State<AppState>,
    Admin(admin): Admin,
    multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let (name, bytes, school_id) = read_admin_upload(multipart).await?;
    let batch = st
        .students
        .import_direct(&admin, &school_id, &name, &bytes)
        .await?;
    Ok(Json(batch_json(&batch, false)))
}

#[derive(Debug, Deserialize)]
pub struct StudentListQuery {
    #[serde(default)]
    pub keyword: String,
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

fn default_limit() -> i64 {
    50
}

/// GET /api/admin/students —— 学生库浏览（搜索 + 分页）。
pub async fn admin_list_students(
    State(st): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<StudentListQuery>,
) -> Result<Json<Value>, ApiError> {
    let (total, list) = st
        .students
        .list_students(&q.keyword, q.limit, q.offset)
        .await?;
    Ok(Json(json!({
        "total": total,
        "students": list.iter().map(student_json).collect::<Vec<_>>(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct DeleteStudentsBody {
    pub ids: Vec<i64>,
}

/// POST /api/admin/students/delete —— 按主键批量删除（纠错）。
pub async fn admin_delete_students(
    State(st): State<AppState>,
    Admin(_): Admin,
    Json(body): Json<DeleteStudentsBody>,
) -> Result<Json<Value>, ApiError> {
    let n = st.students.delete_students(&body.ids).await?;
    Ok(Json(json!({ "deleted": n })))
}

/// DELETE /api/admin/students/imports/:id —— 删除批次记录（不影响已入库学生）。
pub async fn admin_delete_batch(
    State(st): State<AppState>,
    Admin(_): Admin,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    st.students.delete_batch(&id).await?;
    Ok(Json(json!({ "ok": true })))
}

fn class_json(c: &domain::class::SchoolClass) -> Value {
    json!({
        "id": c.id,
        "class_name": c.class_name,
        "enrollment_year": c.enrollment_year,
        "owner_id": c.owner_id,
        "school_id": c.school_id,
        "head_teacher_id": c.head_teacher_id,
        "head_teacher_name": c.head_teacher_name,
        "class_type": c.class_type,
        "status": c.status.as_str(),
        "created_at": c.created_at,
        "expires_at": c.expires_at,
        "expired_at": c.expired_at,
        "student_count": c.student_count,
    })
}

/// GET /api/schools/:school_id/classes —— 小管理员查看本校行政班。
pub async fn school_admin_list_classes(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let list = st
        .students
        .list_school_classes(&account, &school_id)
        .await?;
    Ok(Json(
        json!({"classes": list.iter().map(class_json).collect::<Vec<_>>()}),
    ))
}

/// GET /api/schools/:school_id/classes —— 本校教师查看行政班（留级目标班级）。
pub async fn teacher_school_list_classes(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let list = st
        .students
        .list_teacher_school_classes(&account, &school_id)
        .await?;
    Ok(Json(
        json!({"classes": list.iter().map(class_json).collect::<Vec<_>>()}),
    ))
}

/// GET /api/admin/classes —— 管理员看全部班级（含有效期/状态/人数）。
pub async fn admin_list_classes(
    State(st): State<AppState>,
    Admin(_): Admin,
) -> Result<Json<Value>, ApiError> {
    let list = st.students.list_classes(None).await?;
    Ok(Json(
        json!({ "classes": list.iter().map(class_json).collect::<Vec<_>>() }),
    ))
}

/// GET /api/teacher/classes —— 科任老师看自己名下的班级（同样一年有效期）。
pub async fn teacher_list_classes(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let list = st.students.list_classes(Some(t.id.as_str())).await?;
    Ok(Json(
        json!({ "classes": list.iter().map(class_json).collect::<Vec<_>>() }),
    ))
}

/// GET /api/teacher/classes/attachable —— 可挂到自己课程的候选班级。
/// 放开 owner 限制后：本人名下 + 所属学校（在职教师/小管理员）全部活跃班级。
pub async fn teacher_attachable_classes(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let list = st.students.list_attachable_classes(&t).await?;
    Ok(Json(
        json!({ "classes": list.iter().map(class_json).collect::<Vec<_>>() }),
    ))
}

/// POST /api/admin/classes/:id/members —— 管理员上传 Excel 重调某班级成员。
pub async fn admin_update_class_members(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let (name, bytes) = read_upload(multipart).await?;
    let (n, active_id) = st
        .students
        .update_class_members(&admin, &id, &name, &bytes)
        .await?;
    Ok(Json(json!({ "updated": n, "class_id": active_id })))
}

/// POST /api/admin/classes/sweep —— 手动触发到期清扫（后台也会每小时自动扫）。
pub async fn admin_sweep_classes(
    State(st): State<AppState>,
    Admin(_): Admin,
) -> Result<Json<Value>, ApiError> {
    let (expired, unbound) = st.students.sweep_classes().await?;
    Ok(Json(json!({ "expired": expired, "unbound": unbound })))
}

/// GET /api/students/template.xlsx —— 下载导入模板（公开）。
pub async fn template(State(st): State<AppState>) -> Response {
    let path = st.static_dir.join("student_template.xlsx");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (
                    header::CONTENT_TYPE,
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                ),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"student_template.xlsx\"",
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "template missing").into_response(),
    }
}

fn csv_value(v: &str) -> String {
    let mut s = String::with_capacity(v.len() + 2);
    s.push('"');
    for ch in v.chars() {
        if ch == '"' {
            s.push('"');
        }
        s.push(ch);
    }
    s.push('"');
    s
}

fn retention_json(a: &RetentionApplication) -> Value {
    json!({
        "id": a.id,
        "student_id": a.student_id,
        "student_no": a.student_no,
        "student_name": a.student_name,
        "school_id": a.school_id,
        "applicant_id": a.applicant_id,
        "applicant_name": a.applicant_name,
        "reason": a.reason,
        "current_cohort": a.current_cohort,
        "target_cohort": a.target_cohort,
        "target_class_id": a.target_class_id,
        "target_class_name": a.target_class_name,
        "status": a.status.as_str(),
        "reviewer_id": a.reviewer_id,
        "reviewer_name": a.reviewer_name,
        "review_note": a.review_note,
        "reviewed_at": a.reviewed_at,
        "applied_cohort": a.applied_cohort,
        "created_at": a.created_at,
    })
}

#[derive(Debug, Deserialize)]
pub struct StudentExportQuery {
    pub school_id: Option<String>,
    pub enrollment_year: Option<i32>,
    pub class_id: Option<String>,
}

/// GET /api/admin/students/export.csv —— 平台管理员按学校、入学年份、班级导出。
pub async fn admin_export_students(
    State(st): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<StudentExportQuery>,
) -> Result<Response, ApiError> {
    let school = q
        .school_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let list = st
        .students
        .export_students(
            school,
            q.enrollment_year,
            q.class_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        )
        .await?;
    let mut csv = String::from(
        "\u{feff}学校编号,学号,姓名,原始入学年份,当前届别,当前行政班编号,当前行政班\n",
    );
    for s in &list {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            csv_value(s.school_id.as_deref().unwrap_or("")),
            csv_value(&s.row.student_no),
            csv_value(&s.row.student_name),
            s.row.enrollment_year,
            s.effective_cohort_year(),
            csv_value(s.class_id.as_deref().unwrap_or("")),
            csv_value(&s.row.class_name)
        ));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"students.csv\"",
            ),
        ],
        csv,
    )
        .into_response())
}

/// GET /api/schools/:school_id/students/export.csv —— 小管理员导出本校名册。
pub async fn school_export_students(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Query(q): Query<StudentExportQuery>,
) -> Result<Response, ApiError> {
    let list = st
        .students
        .export_school_students(
            &account,
            &school_id,
            q.enrollment_year,
            q.class_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        )
        .await?;
    let mut csv = String::from(
        "\u{feff}学校编号,学号,姓名,原始入学年份,当前届别,当前行政班编号,当前行政班\n",
    );
    for s in &list {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            csv_value(s.school_id.as_deref().unwrap_or("")),
            csv_value(&s.row.student_no),
            csv_value(&s.row.student_name),
            s.row.enrollment_year,
            s.effective_cohort_year(),
            csv_value(s.class_id.as_deref().unwrap_or("")),
            csv_value(&s.row.class_name)
        ));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"students.csv\"",
            ),
        ],
        csv,
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
pub struct RetentionApplyBody {
    pub school_id: String,
    /// 二选一：内部学生主键，或本校业务学号。
    #[serde(default)]
    pub student_id: Option<i64>,
    #[serde(default)]
    pub student_no: Option<String>,
    pub target_cohort: i32,
    pub target_class_id: String,
    pub reason: String,
}

/// POST /api/teacher/retentions —— 教师提交留级特批申请。
pub async fn teacher_apply_retention(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Json(body): Json<RetentionApplyBody>,
) -> Result<Json<Value>, ApiError> {
    let app = if let Some(student_id) = body.student_id {
        st.students
            .apply_retention(
                &account,
                &body.school_id,
                student_id,
                body.target_cohort,
                &body.target_class_id,
                &body.reason,
            )
            .await?
    } else {
        let student_no = body.student_no.as_deref().unwrap_or("").trim();
        st.students
            .apply_retention_by_no(
                &account,
                &body.school_id,
                student_no,
                body.target_cohort,
                &body.target_class_id,
                &body.reason,
            )
            .await?
    };
    Ok(Json(retention_json(&app)))
}

/// GET /api/teacher/retentions —— 教师查看本人申请。
pub async fn teacher_list_retentions(
    State(st): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<Value>, ApiError> {
    let list = st.students.list_teacher_retention(&account).await?;
    Ok(Json(
        json!({"retentions": list.iter().map(retention_json).collect::<Vec<_>>()}),
    ))
}

/// GET /api/schools/:school_id/retentions —— 小管理员查看本校申请。
pub async fn school_list_retentions(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let list = st
        .students
        .list_school_retention_for_admin(&account, &school_id)
        .await?;
    Ok(Json(
        json!({"retentions": list.iter().map(retention_json).collect::<Vec<_>>()}),
    ))
}

/// GET /api/admin/retentions —— 平台管理员查看全部申请。
pub async fn admin_list_retentions(
    State(st): State<AppState>,
    Admin(_): Admin,
) -> Result<Json<Value>, ApiError> {
    let list = st.students.list_admin_retention().await?;
    Ok(Json(
        json!({"retentions": list.iter().map(retention_json).collect::<Vec<_>>()}),
    ))
}

#[derive(Debug, Deserialize)]
pub struct RetentionReviewBody {
    #[serde(default)]
    pub note: String,
}

/// POST /api/admin/retentions/:id/approve —— 平台管理员批准并调整当前届别和行政班。
pub async fn admin_approve_retention(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<i64>,
    body: Option<Json<RetentionReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    let app = st
        .students
        .review_retention(
            &admin,
            id,
            true,
            body.map(|b| b.note.clone()).as_deref().unwrap_or(""),
        )
        .await?;
    Ok(Json(retention_json(&app)))
}

/// POST /api/admin/retentions/:id/reject —— 平台管理员驳回，学生档案保持不变。
pub async fn admin_reject_retention(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<i64>,
    body: Option<Json<RetentionReviewBody>>,
) -> Result<Json<Value>, ApiError> {
    let app = st
        .students
        .review_retention(
            &admin,
            id,
            false,
            body.map(|b| b.note.clone()).as_deref().unwrap_or(""),
        )
        .await?;
    Ok(Json(retention_json(&app)))
}

/// POST /api/admin/teachers/import —— 管理员 Excel 批量导入教师（直接批准）。
pub async fn admin_import_teachers(
    State(st): State<AppState>,
    Admin(_): Admin,
    multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let (name, bytes, school_id) = read_admin_upload(multipart).await?;
    let report = st.teacher_imports.import(&school_id, &name, &bytes).await?;
    Ok(Json(json!({
        "created": report.created,
        "skipped": report.skipped,
        "errors": report.errors,
        "used_default_password": report.used_default_password,
        "default_password": if report.used_default_password {
            Some(application::teacher_import::DEFAULT_TEACHER_PASSWORD)
        } else { None },
    })))
}

/// GET /api/teachers/template.xlsx —— 教师批量导入模板（公开）。
pub async fn teacher_template(State(st): State<AppState>) -> Response {
    let path = st.static_dir.join("teacher_template.xlsx");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (
                    header::CONTENT_TYPE,
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                ),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"teacher_template.xlsx\"",
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "template missing").into_response(),
    }
}

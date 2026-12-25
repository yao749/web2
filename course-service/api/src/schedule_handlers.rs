//! 教师课表 HTTP 接口：上传/读取/手动保存/删除/原图预览。

use axum::body::Body;
use axum::extract::{Multipart, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use domain::schedule::{ScheduleEntry, TeacherSchedule};

use crate::error::ApiError;
use crate::middleware::Teacher;
use crate::state::AppState;

fn schedule_json(s: &TeacherSchedule) -> Value {
    json!({
        "teacher_id": s.teacher_id,
        "title": s.title,
        "source_kind": s.source_kind,
        "original_name": s.original_name,
        "file_size": s.size,
        "has_file": s.has_file(),
        "remind_minutes": s.remind_minutes,
        "entries": s.entries,
        "updated_at": s.updated_at,
    })
}

/// GET /api/teacher/schedule —— 当前教师课表；没上传过返回 null。
pub async fn get_schedule(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let schedule = st.schedules.get(&t).await?;
    Ok(Json(json!({
        "schedule": schedule.as_ref().map(schedule_json),
    })))
}

#[derive(Debug, Deserialize)]
pub struct ScheduleSaveBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub entries: Vec<ScheduleEntry>,
    #[serde(default = "default_remind")]
    pub remind_minutes: i32,
}

fn default_remind() -> i32 {
    15
}

/// PUT /api/teacher/schedule —— 保存手动补的节次与提醒分钟。
pub async fn save_schedule(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Json(body): Json<ScheduleSaveBody>,
) -> Result<Json<Value>, ApiError> {
    let schedule = st
        .schedules
        .save_entries(&t, body.title, body.entries, body.remind_minutes)
        .await?;
    Ok(Json(json!({ "schedule": schedule_json(&schedule) })))
}

/// POST /api/teacher/schedule/upload —— multipart 上传 Excel 或图片课表。
pub async fn upload_schedule(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let _upload_slot = st.upload_gate.clone().try_acquire_owned().map_err(|_| {
        ApiError(domain::error::DomainError::TooManyRequests(
            "上传任务过多，请稍后重试".into(),
        ))
    })?;
    let mut file_name = String::new();
    let mut bytes = None;
    let mut title = None;
    while let Some(field) = multipart.next_field().await.map_err(|e| {
        ApiError(domain::error::DomainError::invalid(format!(
            "表单解析失败：{e}"
        )))
    })? {
        match field.name() {
            Some("file") => {
                file_name = crate::handlers::normalize_multipart_filename(
                    field.file_name().unwrap_or("课表"),
                );
                bytes = Some(field.bytes().await.map_err(|e| {
                    ApiError(domain::error::DomainError::invalid(format!(
                        "读取文件失败：{e}"
                    )))
                })?);
            }
            Some("title") => {
                title = Some(field.text().await.map_err(|e| {
                    ApiError(domain::error::DomainError::invalid(format!(
                        "读取标题失败：{e}"
                    )))
                })?);
            }
            _ => {}
        }
    }
    let Some(bytes) = bytes else {
        return Err(ApiError(domain::error::DomainError::invalid(
            "没有收到课表文件（字段名应为 file）",
        )));
    };
    if file_name.is_empty() {
        file_name = "课表.xlsx".to_string();
    }
    let schedule = st
        .schedules
        .upload(
            &t,
            application::schedule::ScheduleUpload {
                file_name,
                bytes,
                title,
            },
        )
        .await?;
    Ok(Json(json!({ "schedule": schedule_json(&schedule) })))
}

/// DELETE /api/teacher/schedule —— 删除课表记录与磁盘文件。
pub async fn delete_schedule(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    st.schedules.delete(&t).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct RawQuery {
    #[serde(default)]
    pub download: bool,
}

/// GET /api/teacher/schedule/raw —— 图片预览 / Excel 下载（带教师 token）。
pub async fn schedule_raw(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Query(q): Query<RawQuery>,
) -> Result<Response, ApiError> {
    let (schedule, bytes) = st.schedules.content(&t).await?;
    let mime = mime_guess::from_path(&schedule.original_name)
        .first_or_octet_stream()
        .to_string();
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_str(&mime)
                .unwrap_or(HeaderValue::from_static("application/octet-stream")),
        )
        .header(header::CONTENT_LENGTH, bytes.len())
        .header(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
    if q.download {
        let encoded = percent_encode(&schedule.original_name);
        builder = builder.header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{encoded}"),
        );
    }
    builder
        .body(Body::from(bytes))
        .map_err(|_| ApiError(domain::error::DomainError::internal("构建响应失败")))
}

fn percent_encode(raw: &str) -> String {
    let mut out = String::new();
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

//! 教师证书库 HTTP 接口：上传、列表、改名/改分类、删除、原文件预览/下载。

use axum::body::Body;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use domain::certificate::TeacherCertificate;

use crate::error::ApiError;
use crate::middleware::Teacher;
use crate::state::AppState;

fn certificate_json(c: &TeacherCertificate) -> Value {
    json!({
        "id": c.id,
        "title": c.title,
        "category": c.category,
        "original_name": c.original_name,
        "file_size": c.size,
        "kind": c.kind(),
        "created_at": c.created_at,
        "updated_at": c.updated_at,
    })
}

/// GET /api/teacher/certificates —— 当前教师全部证书 + 已有分类。
pub async fn list_certificates(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let certificates = st.certificates.list(&t).await?;
    let categories: Vec<String> = {
        let mut set = std::collections::BTreeSet::new();
        for c in &certificates {
            set.insert(c.category.clone());
        }
        set.into_iter().collect()
    };
    Ok(Json(json!({
        "certificates": certificates.iter().map(certificate_json).collect::<Vec<_>>(),
        "categories": categories,
    })))
}

/// POST /api/teacher/certificates/upload —— multipart 上传证书图片/PDF。
pub async fn upload_certificate(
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
    let mut category = None;
    while let Some(field) = multipart.next_field().await.map_err(|e| {
        ApiError(domain::error::DomainError::invalid(format!(
            "表单解析失败：{e}"
        )))
    })? {
        match field.name() {
            Some("file") => {
                file_name = crate::handlers::normalize_multipart_filename(
                    field.file_name().unwrap_or("证书"),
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
                        "读取证书名称失败：{e}"
                    )))
                })?);
            }
            Some("category") => {
                category = Some(field.text().await.map_err(|e| {
                    ApiError(domain::error::DomainError::invalid(format!(
                        "读取证书分类失败：{e}"
                    )))
                })?);
            }
            _ => {}
        }
    }
    let Some(bytes) = bytes else {
        return Err(ApiError(domain::error::DomainError::invalid(
            "没有收到证书文件（字段名应为 file）",
        )));
    };
    if file_name.is_empty() {
        file_name = "证书.png".to_string();
    }
    let cert = st
        .certificates
        .upload(
            &t,
            application::certificate::CertificateUpload {
                file_name,
                bytes,
                title,
                category,
            },
        )
        .await?;
    Ok(Json(json!({ "certificate": certificate_json(&cert) })))
}

#[derive(Debug, Deserialize)]
pub struct CertificateUpdateBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
}

/// PATCH /api/teacher/certificates/:id —— 改名 / 调分类。
pub async fn update_certificate(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Path(id): Path<String>,
    Json(body): Json<CertificateUpdateBody>,
) -> Result<Json<Value>, ApiError> {
    let cert = st
        .certificates
        .update_meta(&t, &id, body.title, body.category)
        .await?;
    Ok(Json(json!({ "certificate": certificate_json(&cert) })))
}

/// DELETE /api/teacher/certificates/:id —— 删除记录与未被共用的原文件。
pub async fn delete_certificate(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    st.certificates.delete(&t, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct CertificateRawQuery {
    #[serde(default)]
    pub download: bool,
}

/// GET /api/teacher/certificates/:id/raw —— 图片/PDF 预览，或下载原文件。
pub async fn certificate_raw(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Path(id): Path<String>,
    Query(q): Query<CertificateRawQuery>,
) -> Result<Response, ApiError> {
    let (cert, bytes) = st.certificates.content(&t, &id).await?;
    let mime = mime_guess::from_path(&cert.original_name)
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
        let encoded = percent_encode(&cert.original_name);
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

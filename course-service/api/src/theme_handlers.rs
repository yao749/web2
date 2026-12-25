//! 全角色个人界面个性化 HTTP 接口：教师、实习生、管理员和学生按账号隔离。

use axum::body::Body;
use axum::extract::{Multipart, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use application::theme::{KeyImageUpload, ThemeSettings, ThemeUpload};
use domain::theme::TeacherTheme;

use crate::error::ApiError;
use crate::middleware::CurrentUser;
use crate::state::AppState;

fn asset_json(path: Option<&str>, name: Option<&str>, size: i64) -> Value {
    json!({ "has_image": path.is_some(), "original_name": name, "size": size })
}

fn theme_json(t: &TeacherTheme) -> Value {
    json!({
        "has_background": t.background.stored_path.is_some(),
        "fit": t.fit.as_str(),
        "dim": t.dim,
        "background": asset_json(t.background.stored_path.as_ref().map(|p| p.as_str()), t.background.original_name.as_deref(), t.background.size),
        "original_name": t.background.original_name,
        "size": t.background.size,
        "accent_color": t.accent_color,
        "button_color": t.button_color,
        "button_text_color": t.button_text_color,
        "has_key_image": t.key_image.stored_path.is_some(),
        "key_image": asset_json(t.key_image.stored_path.as_ref().map(|p| p.as_str()), t.key_image.original_name.as_deref(), t.key_image.size),
        "key_scale": t.key_scale,
        "font_scale": t.font_scale,
        "card_radius": t.card_radius,
        "sidebar_width": t.sidebar_width,
        "updated_at": t.updated_at,
    })
}

pub async fn get_theme(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let theme = st.themes.get(&t).await?;
    Ok(Json(json!({
        "theme": theme.as_ref().map(theme_json),
        "default_dim": 18,
        "default_key_scale": 24,
        "default_font_scale": 100,
        "default_card_radius": 12,
        "default_sidebar_width": 296,
    })))
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError(domain::error::DomainError::invalid(message))
}

/// POST /api/teacher/theme/upload —— multipart：file + 可选 fit/dim。
pub async fn upload_theme(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let _upload_slot = st.upload_gate.clone().try_acquire_owned().map_err(|_| {
        ApiError(domain::error::DomainError::TooManyRequests(
            "上传任务过多，请稍后重试".into(),
        ))
    })?;
    let mut file_name = String::new();
    let mut bytes = None;
    let mut fit = "cover".to_string();
    let mut dim = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| invalid(format!("表单解析失败：{e}")))?
    {
        match field.name() {
            Some("file") => {
                file_name = crate::handlers::normalize_multipart_filename(
                    field.file_name().unwrap_or("背景图"),
                );
                bytes = Some(
                    field
                        .bytes()
                        .await
                        .map_err(|e| invalid(format!("读取背景图失败：{e}")))?,
                );
            }
            Some("fit") => {
                fit = field
                    .text()
                    .await
                    .map_err(|e| invalid(format!("读取铺法失败：{e}")))?;
            }
            Some("dim") => {
                dim = field
                    .text()
                    .await
                    .map_err(|e| invalid(format!("读取遮罩失败：{e}")))?
                    .trim()
                    .parse::<i32>()
                    .ok();
            }
            _ => {}
        }
    }
    let bytes = bytes.ok_or_else(|| invalid("没有收到背景图文件（字段名应为 file）"))?;
    if file_name.is_empty() {
        file_name = "背景图.png".into();
    }
    let theme = st
        .themes
        .upload(
            &t,
            ThemeUpload {
                file_name,
                bytes,
                fit,
                dim,
            },
        )
        .await?;
    Ok(Json(json!({ "theme": theme_json(&theme) })))
}

#[derive(Debug, Deserialize, Default)]
pub struct ThemeSettingsBody {
    pub fit: Option<String>,
    pub dim: Option<i32>,
    pub accent_color: Option<String>,
    pub button_color: Option<String>,
    pub button_text_color: Option<String>,
    pub key_scale: Option<i32>,
    pub font_scale: Option<i32>,
    pub card_radius: Option<i32>,
    pub sidebar_width: Option<i32>,
}

pub async fn update_theme_settings(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
    Json(body): Json<ThemeSettingsBody>,
) -> Result<Json<Value>, ApiError> {
    let theme = st
        .themes
        .update_settings(
            &t,
            ThemeSettings {
                fit: body.fit,
                dim: body.dim,
                accent_color: body.accent_color,
                button_color: body.button_color,
                button_text_color: body.button_text_color,
                key_scale: body.key_scale,
                font_scale: body.font_scale,
                card_radius: body.card_radius,
                sidebar_width: body.sidebar_width,
            },
        )
        .await?;
    Ok(Json(json!({ "theme": theme_json(&theme) })))
}

/// POST /api/teacher/theme/key-image —— multipart：file。
pub async fn upload_key_image(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let _upload_slot = st.upload_gate.clone().try_acquire_owned().map_err(|_| {
        ApiError(domain::error::DomainError::TooManyRequests(
            "上传任务过多，请稍后重试".into(),
        ))
    })?;
    let mut file_name = String::new();
    let mut bytes = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| invalid(format!("表单解析失败：{e}")))?
    {
        if field.name() == Some("file") {
            file_name = crate::handlers::normalize_multipart_filename(
                field.file_name().unwrap_or("按键图片"),
            );
            bytes = Some(
                field
                    .bytes()
                    .await
                    .map_err(|e| invalid(format!("读取按键图片失败：{e}")))?,
            );
        }
    }
    let bytes = bytes.ok_or_else(|| invalid("没有收到按键图片文件（字段名应为 file）"))?;
    if file_name.is_empty() {
        file_name = "按键图片.png".into();
    }
    let theme = st
        .themes
        .upload_key_image(&t, KeyImageUpload { file_name, bytes })
        .await?;
    Ok(Json(json!({ "theme": theme_json(&theme) })))
}

pub async fn remove_key_image(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let theme = st.themes.remove_key_image(&t).await?;
    Ok(Json(json!({ "theme": theme_json(&theme) })))
}

pub async fn remove_background(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let theme = st.themes.remove_background(&t).await?;
    Ok(Json(json!({ "theme": theme_json(&theme) })))
}

pub async fn delete_theme(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    st.themes.delete(&t).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn image_response(
    st: AppState,
    t: domain::user::TeacherAccount,
    kind: &'static str,
) -> Result<Response, ApiError> {
    let (theme, bytes) = st.themes.content(&t, kind).await?;
    let name = match kind {
        "background" => theme.background.original_name.as_deref(),
        _ => theme.key_image.original_name.as_deref(),
    }
    .unwrap_or("image.png");
    let mime = mime_guess::from_path(name)
        .first_or_octet_stream()
        .to_string();
    Response::builder()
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
        )
        .header("X-Content-Type-Options", "nosniff")
        .body(Body::from(bytes))
        .map_err(|_| ApiError(domain::error::DomainError::internal("构建响应失败")))
}

pub async fn theme_raw(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
) -> Result<Response, ApiError> {
    image_response(st, t, "background").await
}
pub async fn key_image_raw(
    State(st): State<AppState>,
    CurrentUser(t): CurrentUser,
) -> Result<Response, ApiError> {
    image_response(st, t, "key").await
}

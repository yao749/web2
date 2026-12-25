//! PPTX 导入接口：教师上传 .pptx，后端解析成课件文档返回给前端编辑器。
//! 这里只做 HTTP 适配（multipart / JSON），业务编排在 `application::deck_import`。
use axum::extract::{Multipart, Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::handlers::normalize_multipart_filename;
use crate::middleware::Teacher;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct ImportQuery {
    /// "1" = 按 PPT 的节拆成多份课件
    #[serde(default)]
    split: Option<String>,
}

/// POST /api/teacher/courses/:id/pptx-import[?split=1]
///
/// 返回 `{ title, doc, summary, decks }`：
///   - `doc` 是课件 v2 结构，前端直接塞进编辑器（整份导入或拆分后的第一份）；
///   - `decks` 是全部份数（整份 = 1 份；split=1 且有节时 = N 份，前端批量保存）；
///   - 不建 material、不写库，教师确认后走原有保存流程，
///     这样导入失败不会留下半截课件。
pub async fn import_pptx(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Query(q): Query<ImportQuery>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let mut payload = None;
    while let Some(field) = multipart.next_field().await.map_err(|e| {
        ApiError(domain::error::DomainError::invalid(format!(
            "表单解析失败：{e}"
        )))
    })? {
        if field.name() != Some("file") {
            continue;
        }
        let raw_name = field.file_name().unwrap_or("deck.pptx");
        let file_name = normalize_multipart_filename(raw_name);
        let bytes = field.bytes().await.map_err(|e| {
            ApiError(domain::error::DomainError::invalid(format!(
                "读取文件失败：{e}"
            )))
        })?;
        payload = Some((file_name, bytes));
        break;
    }
    let (file_name, bytes) = payload.ok_or(ApiError(domain::error::DomainError::invalid(
        "没有收到文件（字段名应为 file）",
    )))?;

    let split = q.split.as_deref() == Some("1");
    let out = st
        .deck_import
        .import(&account, &course_id, &file_name, bytes, split)
        .await?;
    let summary_json = |s: &application::deck_import::ImportSummary| {
        json!({
            "pages": s.pages,
            "texts": s.texts,
            "images": s.images,
            "questions": s.questions,
            "notes": s.notes,
            "skipped": s.skipped,
            "columns": s.columns,
        })
    };
    let decks: Vec<Value> = out
        .decks
        .iter()
        .map(|d| {
            json!({
                "title": d.title,
                "doc": d.doc,
                "summary": summary_json(&d.summary),
            })
        })
        .collect();
    let first = out
        .decks
        .first()
        .ok_or(ApiError(domain::error::DomainError::invalid(
            "没有可导入的内容",
        )))?;
    Ok(Json(json!({
        "title": first.title,
        "doc": first.doc,
        "summary": summary_json(&first.summary),
        "decks": decks,
    })))
}

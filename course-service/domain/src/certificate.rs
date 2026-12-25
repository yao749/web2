//! 教师证书库：教师私有的证书图片/PDF，支持分类归档与原文件下载。
//! 与课表一样属于教师级资产，不挂在某门课程下。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

pub const UNCATEGORIZED: &str = "未分类";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeacherCertificate {
    pub id: String,
    pub teacher_id: String,
    pub title: String,
    pub category: String,
    pub original_name: String,
    pub stored_path: String,
    pub size: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl TeacherCertificate {
    pub const MAX_FILE_BYTES: i64 = 20 * 1024 * 1024;

    pub fn kind(&self) -> &'static str {
        certificate_kind(&self.original_name)
    }

    pub fn has_file(&self) -> bool {
        !self.stored_path.trim().is_empty()
    }

    pub fn validate(&self) -> DomainResult<()> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err(DomainError::invalid("证书名称不能为空"));
        }
        if title.chars().count() > 80 {
            return Err(DomainError::invalid("证书名称不能超过 80 个字"));
        }
        let category = self.category.trim();
        if category.is_empty() {
            return Err(DomainError::invalid("证书分类不能为空"));
        }
        if category.chars().count() > 30 {
            return Err(DomainError::invalid("证书分类不能超过 30 个字"));
        }
        if self.size <= 0 || self.size > Self::MAX_FILE_BYTES {
            return Err(DomainError::invalid("证书文件大小需在 20MB 以内"));
        }
        Ok(())
    }
}

/// 证书分类名：去空白；留空时归到“未分类”。
pub fn normalize_category(raw: &str) -> DomainResult<String> {
    let s = raw.trim();
    let s = if s.is_empty() { UNCATEGORIZED } else { s };
    if s.chars().count() > 30 {
        return Err(DomainError::invalid("证书分类不能超过 30 个字"));
    }
    Ok(s.to_string())
}

/// 证书类型：image / pdf / file。
pub fn certificate_kind(file_name: &str) -> &'static str {
    let ext = std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => "image",
        "pdf" => "pdf",
        _ => "file",
    }
}

/// 只接受证书常见格式：图片或 PDF。
pub fn ensure_supported(file_name: &str) -> DomainResult<()> {
    if certificate_kind(file_name) == "file" {
        return Err(DomainError::invalid(
            "证书只支持图片（png/jpg/jpeg/webp/gif/bmp）或 PDF",
        ));
    }
    Ok(())
}

pub fn title_from_file(file_name: &str) -> String {
    let stem = std::path::Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("证书")
        .trim();
    if stem.is_empty() {
        "证书".to_string()
    } else {
        stem.chars().take(80).collect()
    }
}

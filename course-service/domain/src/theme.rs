//! 教师端个性化设计：背景、主题色、按键颜色、自定义按键图片及界面显示。
//! 与课件背景不同，这里作用于教师端控制台本身，不进入课程课件 JSON。

use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};
use crate::file::RelativePath;
use crate::user::UserId;

/// 背景图上限：12MB。
pub const MAX_BACKGROUND_BYTES: i64 = 12 * 1024 * 1024;
/// 按键图片上限：2MB，按钮图片只需要一张小图。
pub const MAX_KEY_IMAGE_BYTES: i64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundFit {
    #[default]
    Cover,
    Contain,
}

impl BackgroundFit {
    pub fn parse(raw: &str) -> DomainResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "cover" | "crop" | "fill" => Ok(Self::Cover),
            "contain" | "fit" | "full" => Ok(Self::Contain),
            _ => Err(DomainError::invalid("背景铺法只支持 cover 或 contain")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Contain => "contain",
        }
    }
}

/// 背景与按键图片均允许为空，因此路径不能是强制的 RelativePath。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalAsset {
    pub stored_path: Option<RelativePath>,
    pub original_name: Option<String>,
    pub size: i64,
}

impl OptionalAsset {
    pub fn empty() -> Self {
        Self {
            stored_path: None,
            original_name: None,
            size: 0,
        }
    }
}

/// 教师个性化设计，一位教师一行。颜色统一存 #RRGGBB。
#[derive(Debug, Clone)]
pub struct TeacherTheme {
    pub teacher_id: UserId,
    pub background: OptionalAsset,
    pub fit: BackgroundFit,
    pub dim: u8,
    pub accent_color: String,
    pub button_color: String,
    pub button_text_color: String,
    pub key_image: OptionalAsset,
    pub key_scale: u8,
    /// 正文字号百分比，100 为默认。
    pub font_scale: u8,
    /// 工作台卡片圆角，单位 px。
    pub card_radius: u8,
    /// 教师端侧边栏宽度，单位 px。
    pub sidebar_width: u16,
    pub updated_at: DateTime<Utc>,
}

impl TeacherTheme {
    pub fn new(teacher_id: UserId) -> Self {
        Self {
            teacher_id,
            background: OptionalAsset::empty(),
            fit: BackgroundFit::Cover,
            dim: 18,
            accent_color: "#2f6b4f".into(),
            button_color: "#2f6b4f".into(),
            button_text_color: "#ffffff".into(),
            key_image: OptionalAsset::empty(),
            key_scale: 24,
            font_scale: 100,
            card_radius: 12,
            sidebar_width: 296,
            updated_at: Utc::now(),
        }
    }

    pub fn validate(&self) -> DomainResult<()> {
        validate_asset(&self.background, MAX_BACKGROUND_BYTES, "背景图")?;
        validate_asset(&self.key_image, MAX_KEY_IMAGE_BYTES, "按键图片")?;
        normalize_color(&self.accent_color)?;
        normalize_color(&self.button_color)?;
        normalize_color(&self.button_text_color)?;
        if self.dim > 80 {
            return Err(DomainError::invalid("背景遮罩需在 0~80% 之间"));
        }
        if !(8..=80).contains(&self.key_scale) {
            return Err(DomainError::invalid("按键图片高度需在 8~80% 之间"));
        }
        if !(80..=140).contains(&self.font_scale) {
            return Err(DomainError::invalid("正文字号需在 80~140% 之间"));
        }
        if self.card_radius > 28 {
            return Err(DomainError::invalid("卡片圆角需在 0~28px 之间"));
        }
        if !(240..=360).contains(&self.sidebar_width) {
            return Err(DomainError::invalid("侧边栏宽度需在 240~360px 之间"));
        }
        Ok(())
    }
}

fn validate_asset(asset: &OptionalAsset, max: i64, label: &str) -> DomainResult<()> {
    if asset.stored_path.is_none() {
        return Ok(());
    }
    let name = asset.original_name.as_deref().unwrap_or("");
    ensure_theme_image(name)?;
    if asset.size <= 0 || asset.size > max {
        return Err(DomainError::invalid(format!(
            "{label}大小需在 0~{}MB 以内",
            max / 1024 / 1024
        )));
    }
    Ok(())
}

/// 只允许常见位图；SVG 可能带脚本，不作为主题上传格式。
pub fn ensure_theme_image(file_name: &str) -> DomainResult<()> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => Ok(()),
        _ => Err(DomainError::invalid(
            "图片只支持 png/jpg/jpeg/webp/gif/bmp 格式",
        )),
    }
}

pub fn normalize_color(raw: &str) -> DomainResult<String> {
    let value = raw.trim();
    if value.len() == 4 && value.starts_with('#') {
        return Ok(format!(
            "#{0}{0}{1}{1}{2}{2}",
            &value[1..2],
            &value[2..3],
            &value[3..4]
        )
        .to_ascii_lowercase());
    }
    if value.len() == 7
        && value.starts_with('#')
        && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(value.to_ascii_lowercase());
    }
    Err(DomainError::invalid("颜色必须使用 #RRGGBB 格式"))
}

/// 规范化遮罩百分比：0~80，缺省 18。
pub fn normalize_dim(raw: Option<i32>) -> DomainResult<u8> {
    let v = raw.unwrap_or(18);
    if !(0..=80).contains(&v) {
        return Err(DomainError::invalid("背景遮罩需在 0~80% 之间"));
    }
    Ok(v as u8)
}

pub fn normalize_key_scale(raw: Option<i32>) -> DomainResult<u8> {
    normalize_optional(raw, 8, 80, 24, "按键图片高度需在 8~80% 之间").map(|v| v as u8)
}

pub fn normalize_font_scale(raw: Option<i32>) -> DomainResult<u8> {
    normalize_optional(raw, 80, 140, 100, "正文字号需在 80~140% 之间").map(|v| v as u8)
}

pub fn normalize_card_radius(raw: Option<i32>) -> DomainResult<u8> {
    normalize_optional(raw, 0, 28, 12, "卡片圆角需在 0~28px 之间").map(|v| v as u8)
}

pub fn normalize_sidebar_width(raw: Option<i32>) -> DomainResult<u16> {
    normalize_optional(raw, 240, 360, 296, "侧边栏宽度需在 240~360px 之间").map(|v| v as u16)
}

fn normalize_optional(
    raw: Option<i32>,
    min: i32,
    max: i32,
    fallback: i32,
    message: &str,
) -> DomainResult<i32> {
    let value = raw.unwrap_or(fallback);
    if !(min..=max).contains(&value) {
        return Err(DomainError::invalid(message));
    }
    Ok(value)
}

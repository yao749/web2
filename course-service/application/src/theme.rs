//! 教师端个性化设计用例：背景、主题色、按钮颜色和按键图片。

use std::sync::Arc;

use chrono::Utc;
use domain::error::{DomainError, DomainResult};
use domain::ports::FileStore;
use domain::repository::ThemeRepository;
use domain::theme::{
    ensure_theme_image, normalize_card_radius, normalize_color, normalize_dim,
    normalize_font_scale, normalize_key_scale, normalize_sidebar_width, BackgroundFit,
    OptionalAsset, TeacherTheme, MAX_BACKGROUND_BYTES, MAX_KEY_IMAGE_BYTES,
};
use domain::user::TeacherAccount;

pub struct ThemeService {
    themes: Arc<dyn ThemeRepository>,
    store: Arc<dyn FileStore>,
}

pub struct ThemeUpload {
    pub file_name: String,
    pub bytes: bytes::Bytes,
    pub fit: String,
    pub dim: Option<i32>,
}

#[derive(Default)]
pub struct ThemeSettings {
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

pub struct KeyImageUpload {
    pub file_name: String,
    pub bytes: bytes::Bytes,
}

impl ThemeService {
    pub fn new(themes: Arc<dyn ThemeRepository>, store: Arc<dyn FileStore>) -> Self {
        Self { themes, store }
    }

    pub async fn get(&self, teacher: &TeacherAccount) -> DomainResult<Option<TeacherTheme>> {
        self.themes.find_by_teacher(teacher.id.as_str()).await
    }

    pub async fn upload(
        &self,
        teacher: &TeacherAccount,
        cmd: ThemeUpload,
    ) -> DomainResult<TeacherTheme> {
        validate_upload(&cmd.file_name, &cmd.bytes, MAX_BACKGROUND_BYTES, "背景图")?;
        let mut theme = self
            .get(teacher)
            .await?
            .unwrap_or_else(|| TeacherTheme::new(teacher.id.clone()));
        let old = theme.background.stored_path.clone();
        let stored = self
            .store
            .put_teacher_asset(&teacher.id, "theme", &cmd.file_name, cmd.bytes.clone())
            .await?;
        theme.background = OptionalAsset {
            stored_path: Some(stored.relative_path.clone()),
            original_name: Some(cmd.file_name),
            size: cmd.bytes.len() as i64,
        };
        theme.fit = BackgroundFit::parse(&cmd.fit)?;
        theme.dim = normalize_dim(cmd.dim)?;
        theme.updated_at = Utc::now();
        theme.validate()?;
        if let Err(e) = self.themes.save(&theme).await {
            if old
                .as_ref()
                .map(|p| p.as_str() != stored.relative_path.as_str())
                .unwrap_or(true)
            {
                let _ = self.store.remove(&stored.relative_path).await;
            }
            return Err(e);
        }
        remove_old_asset(self.store.as_ref(), old, &theme.background).await;
        Ok(theme)
    }

    pub async fn update_settings(
        &self,
        teacher: &TeacherAccount,
        cmd: ThemeSettings,
    ) -> DomainResult<TeacherTheme> {
        let mut theme = self
            .get(teacher)
            .await?
            .unwrap_or_else(|| TeacherTheme::new(teacher.id.clone()));
        if let Some(fit) = cmd.fit {
            theme.fit = BackgroundFit::parse(&fit)?;
        }
        if let Some(dim) = cmd.dim {
            theme.dim = normalize_dim(Some(dim))?;
        }
        if let Some(color) = cmd.accent_color {
            theme.accent_color = normalize_color(&color)?;
        }
        if let Some(color) = cmd.button_color {
            theme.button_color = normalize_color(&color)?;
        }
        if let Some(color) = cmd.button_text_color {
            theme.button_text_color = normalize_color(&color)?;
        }
        if let Some(scale) = cmd.key_scale {
            theme.key_scale = normalize_key_scale(Some(scale))?;
        }
        if let Some(scale) = cmd.font_scale {
            theme.font_scale = normalize_font_scale(Some(scale))?;
        }
        if let Some(radius) = cmd.card_radius {
            theme.card_radius = normalize_card_radius(Some(radius))?;
        }
        if let Some(width) = cmd.sidebar_width {
            theme.sidebar_width = normalize_sidebar_width(Some(width))?;
        }
        theme.updated_at = Utc::now();
        theme.validate()?;
        self.themes.save(&theme).await?;
        Ok(theme)
    }

    pub async fn upload_key_image(
        &self,
        teacher: &TeacherAccount,
        cmd: KeyImageUpload,
    ) -> DomainResult<TeacherTheme> {
        validate_upload(&cmd.file_name, &cmd.bytes, MAX_KEY_IMAGE_BYTES, "按键图片")?;
        let mut theme = self
            .get(teacher)
            .await?
            .unwrap_or_else(|| TeacherTheme::new(teacher.id.clone()));
        let old = theme.key_image.stored_path.clone();
        let stored = self
            .store
            .put_teacher_asset(&teacher.id, "theme-keys", &cmd.file_name, cmd.bytes.clone())
            .await?;
        theme.key_image = OptionalAsset {
            stored_path: Some(stored.relative_path.clone()),
            original_name: Some(cmd.file_name),
            size: cmd.bytes.len() as i64,
        };
        theme.updated_at = Utc::now();
        theme.validate()?;
        if let Err(e) = self.themes.save(&theme).await {
            if old
                .as_ref()
                .map(|p| p.as_str() != stored.relative_path.as_str())
                .unwrap_or(true)
            {
                let _ = self.store.remove(&stored.relative_path).await;
            }
            return Err(e);
        }
        remove_old_asset(self.store.as_ref(), old, &theme.key_image).await;
        Ok(theme)
    }

    pub async fn remove_key_image(&self, teacher: &TeacherAccount) -> DomainResult<TeacherTheme> {
        let mut theme = self
            .get(teacher)
            .await?
            .unwrap_or_else(|| TeacherTheme::new(teacher.id.clone()));
        let old = theme.key_image.stored_path.clone();
        theme.key_image = OptionalAsset::empty();
        theme.updated_at = Utc::now();
        self.themes.save(&theme).await?;
        remove_old_asset(self.store.as_ref(), old, &theme.key_image).await;
        Ok(theme)
    }

    pub async fn remove_background(&self, teacher: &TeacherAccount) -> DomainResult<TeacherTheme> {
        let mut theme = self
            .get(teacher)
            .await?
            .unwrap_or_else(|| TeacherTheme::new(teacher.id.clone()));
        let old = theme.background.stored_path.clone();
        theme.background = OptionalAsset::empty();
        theme.updated_at = Utc::now();
        self.themes.save(&theme).await?;
        remove_old_asset(self.store.as_ref(), old, &theme.background).await;
        Ok(theme)
    }

    pub async fn content(
        &self,
        teacher: &TeacherAccount,
        kind: &str,
    ) -> DomainResult<(TeacherTheme, Vec<u8>)> {
        let theme = self.get(teacher).await?.ok_or(DomainError::NotFound)?;
        let path = match kind {
            "background" => theme.background.stored_path.as_ref(),
            "key" => theme.key_image.stored_path.as_ref(),
            _ => return Err(DomainError::invalid("图片类型不支持")),
        }
        .ok_or(DomainError::NotFound)?;
        let bytes = self.store.read(path).await?;
        Ok((theme, bytes))
    }

    pub async fn delete(&self, teacher: &TeacherAccount) -> DomainResult<()> {
        let old = self.get(teacher).await?;
        self.themes.delete(teacher.id.as_str()).await?;
        if let Some(theme) = old {
            for path in [&theme.background.stored_path, &theme.key_image.stored_path]
                .into_iter()
                .flatten()
            {
                let _ = self.store.remove(path).await;
            }
        }
        Ok(())
    }
}

fn validate_upload(name: &str, bytes: &[u8], max: i64, label: &str) -> DomainResult<()> {
    if bytes.is_empty() {
        return Err(DomainError::invalid(format!("上传的{label}是空的")));
    }
    if bytes.len() as i64 > max {
        return Err(DomainError::invalid(format!(
            "{label}太大（上限 {}MB）",
            max / 1024 / 1024
        )));
    }
    ensure_theme_image(name)
}

async fn remove_old_asset(
    store: &dyn FileStore,
    old: Option<domain::file::RelativePath>,
    new: &OptionalAsset,
) {
    if let Some(old) = old {
        if new
            .stored_path
            .as_ref()
            .map(|p| p.as_str() != old.as_str())
            .unwrap_or(true)
        {
            let _ = store.remove(&old).await;
        }
    }
}

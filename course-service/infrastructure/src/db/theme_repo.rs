//! 教师端个性化设计 MySQL 仓储。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::file::RelativePath;
use domain::repository::ThemeRepository;
use domain::theme::{normalize_color, BackgroundFit, OptionalAsset, TeacherTheme};
use domain::user::UserId;
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}
fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

pub struct MySqlThemeRepository {
    pool: MySqlPool,
}
impl MySqlThemeRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const COLS: &str = "teacher_id, stored_path, original_name, size, bg_fit, bg_dim,
    accent_color, button_color, button_text_color, key_image_path, key_image_name,
    key_image_size, key_scale, font_scale, card_radius, sidebar_width, updated_at";

fn optional_asset(
    path: Option<String>,
    name: Option<String>,
    size: i64,
) -> DomainResult<OptionalAsset> {
    Ok(match (path, name) {
        (Some(path), Some(name)) if !path.is_empty() && !name.is_empty() => OptionalAsset {
            stored_path: Some(
                RelativePath::new(&path)
                    .map_err(|e| DomainError::internal(format!("主题文件路径损坏：{e}")))?,
            ),
            original_name: Some(name),
            size,
        },
        _ => OptionalAsset::empty(),
    })
}

fn from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<TeacherTheme> {
    let teacher_id: String = r.try_get("teacher_id").map_err(map_err)?;
    Ok(TeacherTheme {
        teacher_id: UserId::new(&teacher_id)
            .map_err(|e| DomainError::internal(format!("主题教师账号损坏：{e}")))?,
        background: optional_asset(
            r.try_get("stored_path").map_err(map_err)?,
            r.try_get("original_name").map_err(map_err)?,
            r.try_get("size").map_err(map_err)?,
        )?,
        fit: BackgroundFit::parse(&r.try_get::<String, _>("bg_fit").map_err(map_err)?)
            .map_err(|e| DomainError::internal(format!("主题铺法配置损坏：{e}")))?,
        dim: r.try_get::<u8, _>("bg_dim").map_err(map_err)?.min(80),
        accent_color: normalize_color(&r.try_get::<String, _>("accent_color").map_err(map_err)?)
            .map_err(|e| DomainError::internal(e.to_string()))?,
        button_color: normalize_color(&r.try_get::<String, _>("button_color").map_err(map_err)?)
            .map_err(|e| DomainError::internal(e.to_string()))?,
        button_text_color: normalize_color(
            &r.try_get::<String, _>("button_text_color")
                .map_err(map_err)?,
        )
        .map_err(|e| DomainError::internal(e.to_string()))?,
        key_image: optional_asset(
            r.try_get("key_image_path").map_err(map_err)?,
            r.try_get("key_image_name").map_err(map_err)?,
            r.try_get("key_image_size").map_err(map_err)?,
        )?,
        key_scale: r
            .try_get::<u8, _>("key_scale")
            .map_err(map_err)?
            .clamp(8, 80),
        font_scale: r
            .try_get::<u8, _>("font_scale")
            .map_err(map_err)?
            .clamp(80, 140),
        card_radius: r.try_get::<u8, _>("card_radius").map_err(map_err)?.min(28),
        sidebar_width: r
            .try_get::<u16, _>("sidebar_width")
            .map_err(map_err)?
            .clamp(240, 360),
        updated_at: to_utc(r.try_get("updated_at").map_err(map_err)?),
    })
}

#[async_trait]
impl ThemeRepository for MySqlThemeRepository {
    async fn find_by_teacher(&self, teacher_id: &str) -> DomainResult<Option<TeacherTheme>> {
        let sql = format!("SELECT {COLS} FROM teacher_theme WHERE teacher_id = ?");
        let row = sqlx::query(&sql)
            .bind(teacher_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(from_row).transpose()
    }

    async fn save(&self, theme: &TeacherTheme) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO teacher_theme
               (teacher_id, stored_path, original_name, size, bg_fit, bg_dim,
                accent_color, button_color, button_text_color, key_image_path,
                key_image_name, key_image_size, key_scale, font_scale,
                card_radius, sidebar_width, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE
                stored_path = VALUES(stored_path), original_name = VALUES(original_name),
                size = VALUES(size), bg_fit = VALUES(bg_fit), bg_dim = VALUES(bg_dim),
                accent_color = VALUES(accent_color), button_color = VALUES(button_color),
                button_text_color = VALUES(button_text_color), key_image_path = VALUES(key_image_path),
                key_image_name = VALUES(key_image_name), key_image_size = VALUES(key_image_size),
                key_scale = VALUES(key_scale), font_scale = VALUES(font_scale),
                card_radius = VALUES(card_radius), sidebar_width = VALUES(sidebar_width),
                updated_at = VALUES(updated_at)",
        )
        .bind(theme.teacher_id.as_str())
        .bind(theme.background.stored_path.as_ref().map(|p| p.as_str()).unwrap_or(""))
        .bind(theme.background.original_name.as_deref().unwrap_or(""))
        .bind(theme.background.size)
        .bind(theme.fit.as_str())
        .bind(theme.dim as i32)
        .bind(&theme.accent_color)
        .bind(&theme.button_color)
        .bind(&theme.button_text_color)
        .bind(theme.key_image.stored_path.as_ref().map(|p| p.as_str()).unwrap_or(""))
        .bind(theme.key_image.original_name.as_deref().unwrap_or(""))
        .bind(theme.key_image.size)
        .bind(theme.key_scale as i32)
        .bind(theme.font_scale as i32)
        .bind(theme.card_radius as i32)
        .bind(theme.sidebar_width as i32)
        .bind(theme.updated_at.naive_utc())
        .execute(&self.pool).await.map_err(map_err)?;
        Ok(())
    }

    async fn delete(&self, teacher_id: &str) -> DomainResult<()> {
        sqlx::query("DELETE FROM teacher_theme WHERE teacher_id = ?")
            .bind(teacher_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }
}

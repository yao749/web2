use async_trait::async_trait;
use domain::ai::{AiConfig, SchoolAiConfigRepository};
use domain::error::{DomainError, DomainResult};
use domain::school_membership::SchoolId;
use sqlx::{MySqlPool, Row};

pub struct MySqlSchoolAiConfigRepository {
    pool: MySqlPool,
}

impl MySqlSchoolAiConfigRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

#[async_trait]
impl SchoolAiConfigRepository for MySqlSchoolAiConfigRepository {
    async fn load(&self, school_id: &SchoolId) -> DomainResult<Option<AiConfig>> {
        let row = sqlx::query(
            "SELECT enabled, base_url, api_key, model, system_prompt,
                    fallback_base_url, fallback_api_key, fallback_model
             FROM school_ai_config WHERE school_id=?",
        )
        .bind(school_id.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(AiConfig {
            enabled: row.try_get::<i8, _>("enabled").map_err(map_err)? != 0,
            base_url: row.try_get("base_url").map_err(map_err)?,
            api_key: row.try_get("api_key").map_err(map_err)?,
            model: row.try_get("model").map_err(map_err)?,
            system_prompt: row.try_get("system_prompt").map_err(map_err)?,
            fallback_base_url: row.try_get("fallback_base_url").map_err(map_err)?,
            fallback_api_key: row.try_get("fallback_api_key").map_err(map_err)?,
            fallback_model: row.try_get("fallback_model").map_err(map_err)?,
        }))
    }

    async fn save(&self, school_id: &SchoolId, cfg: &AiConfig) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO school_ai_config(school_id, enabled, base_url, api_key, model, system_prompt,
                                          fallback_base_url, fallback_api_key, fallback_model)
             VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE enabled=VALUES(enabled), base_url=VALUES(base_url),
               api_key=VALUES(api_key), model=VALUES(model), system_prompt=VALUES(system_prompt),
               fallback_base_url=VALUES(fallback_base_url), fallback_api_key=VALUES(fallback_api_key),
               fallback_model=VALUES(fallback_model)",
        )
        .bind(school_id.as_str())
        .bind(cfg.enabled as i8)
        .bind(cfg.base_url.trim())
        .bind(cfg.api_key.trim())
        .bind(cfg.model.trim())
        .bind(&cfg.system_prompt)
        .bind(cfg.fallback_base_url.trim())
        .bind(cfg.fallback_api_key.trim())
        .bind(cfg.fallback_model.trim())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }
}

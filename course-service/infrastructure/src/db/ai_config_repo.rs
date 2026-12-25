use async_trait::async_trait;
use domain::ai::AiConfig;
use domain::error::{DomainError, DomainResult};
use domain::repository::AiConfigRepository;
use sqlx::{MySqlPool, Row};

pub struct MySqlAiConfigRepository {
    pool: MySqlPool,
}

impl MySqlAiConfigRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

#[async_trait]
impl AiConfigRepository for MySqlAiConfigRepository {
    async fn load(&self) -> DomainResult<Option<AiConfig>> {
        let row = sqlx::query(
            "SELECT enabled, base_url, api_key, model, system_prompt FROM ai_config WHERE id = 1",
        )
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
            // 平台级配置只维护单线路；备用线路仅学校级配置使用。
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        }))
    }

    async fn save(&self, cfg: &AiConfig) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO ai_config (id, enabled, base_url, api_key, model, system_prompt)
             VALUES (1, ?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE enabled = VALUES(enabled), base_url = VALUES(base_url),
               api_key = VALUES(api_key), model = VALUES(model), system_prompt = VALUES(system_prompt)",
        )
        .bind(cfg.enabled as i8)
        .bind(cfg.base_url.trim())
        .bind(cfg.api_key.trim())
        .bind(cfg.model.trim())
        .bind(&cfg.system_prompt)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }
}

//! 教师个人 AI / 本地 Agent 配置 MySQL 仓储。

use async_trait::async_trait;
use domain::ai::{AiProvider, TeacherAiConfig};
use domain::error::{DomainError, DomainResult};
use domain::repository::TeacherAiConfigRepository;
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

pub struct MySqlTeacherAiConfigRepository {
    pool: MySqlPool,
}

impl MySqlTeacherAiConfigRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const COLS: &str = "teacher_id, enabled, provider, base_url, api_key, model, system_prompt, agent_url, agent_token, agent_name";

fn from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<TeacherAiConfig> {
    let provider: String = r.try_get("provider").map_err(map_err)?;
    let enabled: i8 = r.try_get("enabled").map_err(map_err)?;
    Ok(TeacherAiConfig {
        enabled: enabled != 0,
        provider: AiProvider::parse(&provider)
            .map_err(|e| DomainError::internal(format!("教师 AI 来源配置损坏：{e}")))?,
        base_url: r.try_get("base_url").map_err(map_err)?,
        api_key: r.try_get("api_key").map_err(map_err)?,
        model: r.try_get("model").map_err(map_err)?,
        system_prompt: r.try_get("system_prompt").map_err(map_err)?,
        agent_url: r.try_get("agent_url").map_err(map_err)?,
        agent_token: r.try_get("agent_token").map_err(map_err)?,
        agent_name: r.try_get("agent_name").map_err(map_err)?,
    })
}

#[async_trait]
impl TeacherAiConfigRepository for MySqlTeacherAiConfigRepository {
    async fn load(&self, teacher_id: &str) -> DomainResult<Option<TeacherAiConfig>> {
        let sql = format!("SELECT {COLS} FROM teacher_ai_config WHERE teacher_id = ?");
        let row = sqlx::query(&sql)
            .bind(teacher_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(from_row).transpose()
    }

    async fn save(&self, cfg: &TeacherAiConfig, teacher_id: &str) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO teacher_ai_config
               (teacher_id, enabled, provider, base_url, api_key, model, system_prompt,
                agent_url, agent_token, agent_name)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE
                enabled = VALUES(enabled), provider = VALUES(provider),
                base_url = VALUES(base_url), api_key = VALUES(api_key),
                model = VALUES(model), system_prompt = VALUES(system_prompt),
                agent_url = VALUES(agent_url), agent_token = VALUES(agent_token),
                agent_name = VALUES(agent_name)",
        )
        .bind(teacher_id)
        .bind(cfg.enabled as i8)
        .bind(cfg.provider.as_str())
        .bind(cfg.base_url.trim())
        .bind(&cfg.api_key)
        .bind(cfg.model.trim())
        .bind(&cfg.system_prompt)
        .bind(cfg.agent_url.trim())
        .bind(&cfg.agent_token)
        .bind(cfg.agent_name.trim())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }
}

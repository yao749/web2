//! 上网控制配置与访问规则 MySQL 仓储。
//! 设备密钥只存 SHA-256 指纹；生效目标唯一性由 active_slot + 唯一索引兜底。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::network::{NetworkAccessRule, NetworkControlConfig};
use domain::repository::NetworkControlRepository;
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn map_unique_err(e: sqlx::Error, conflict_msg: &str) -> DomainError {
    if let Some(db) = e.as_database_error() {
        if db.is_unique_violation() {
            return DomainError::conflict(conflict_msg);
        }
    }
    map_err(e)
}

fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

pub struct MySqlNetworkControlRepository {
    pool: MySqlPool,
}

impl MySqlNetworkControlRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const CONFIG_COLS: &str =
    "teacher_id, enabled, device_name, poll_interval_sec, default_allow, device_key_hash";
const RULE_COLS: &str = "id, teacher_id, target_type, target, target_label, allow, reason,
                         expires_at, created_at, revoked_at";

fn config_from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<NetworkControlConfig> {
    let enabled: i8 = r.try_get("enabled").map_err(map_err)?;
    let default_allow: i8 = r.try_get("default_allow").map_err(map_err)?;
    let poll_interval_sec: i32 = r.try_get("poll_interval_sec").map_err(map_err)?;
    let key_hash: String = r.try_get("device_key_hash").map_err(map_err)?;
    Ok(NetworkControlConfig {
        enabled: enabled != 0,
        device_name: r.try_get("device_name").map_err(map_err)?,
        // 读取时不回填明文密钥，避免把设备凭证带进应用层/日志。
        device_key: String::new(),
        has_device_key: !key_hash.trim().is_empty(),
        poll_interval_sec: poll_interval_sec.max(0) as u32,
        default_allow: default_allow != 0,
    })
}

fn rule_from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<NetworkAccessRule> {
    let id: String = r.try_get("id").map_err(map_err)?;
    let teacher_id: String = r.try_get("teacher_id").map_err(map_err)?;
    let target_type: String = r.try_get("target_type").map_err(map_err)?;
    let target: String = r.try_get("target").map_err(map_err)?;
    let label: String = r.try_get("target_label").map_err(map_err)?;
    let allow: i8 = r.try_get("allow").map_err(map_err)?;
    let reason: String = r.try_get("reason").map_err(map_err)?;
    let expires_at: Option<NaiveDateTime> = r.try_get("expires_at").map_err(map_err)?;
    let created_at: NaiveDateTime = r.try_get("created_at").map_err(map_err)?;
    let revoked_at: Option<NaiveDateTime> = r.try_get("revoked_at").map_err(map_err)?;
    NetworkAccessRule::rehydrate(
        id,
        teacher_id,
        &target_type,
        &target,
        &label,
        allow != 0,
        &reason,
        expires_at.map(to_utc),
        to_utc(created_at),
        revoked_at.map(to_utc),
    )
}

#[async_trait]
impl NetworkControlRepository for MySqlNetworkControlRepository {
    async fn load_config(&self, teacher_id: &str) -> DomainResult<Option<NetworkControlConfig>> {
        let sql = format!("SELECT {CONFIG_COLS} FROM network_control_config WHERE teacher_id = ?");
        let row = sqlx::query(&sql)
            .bind(teacher_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(config_from_row).transpose()
    }

    async fn save_config(
        &self,
        teacher_id: &str,
        cfg: &NetworkControlConfig,
        device_key_hash: &str,
    ) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO network_control_config
               (teacher_id, enabled, device_name, device_key_hash,
                poll_interval_sec, default_allow)
             VALUES (?, ?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE
                enabled = VALUES(enabled),
                device_name = VALUES(device_name),
                device_key_hash = IF(VALUES(device_key_hash) = '', device_key_hash, VALUES(device_key_hash)),
                poll_interval_sec = VALUES(poll_interval_sec),
                default_allow = VALUES(default_allow)",
        )
        .bind(teacher_id)
        .bind(cfg.enabled as i8)
        .bind(cfg.device_name.trim())
        .bind(device_key_hash.trim())
        .bind(cfg.poll_interval_sec)
        .bind(cfg.default_allow as i8)
        .execute(&self.pool)
        .await
        .map_err(|e| map_unique_err(e, "设备密钥已被其他教师使用，请换一个"))?;
        Ok(())
    }

    async fn find_config_by_key_hash(
        &self,
        device_key_hash: &str,
    ) -> DomainResult<Option<(String, NetworkControlConfig)>> {
        let sql = format!(
            "SELECT {CONFIG_COLS}
             FROM network_control_config
             WHERE device_key_hash = ? AND device_key_hash <> ''"
        );
        let row = sqlx::query(&sql)
            .bind(device_key_hash.trim())
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        match row {
            Some(r) => {
                let teacher_id: String = r.try_get("teacher_id").map_err(map_err)?;
                let cfg = config_from_row(r)?;
                Ok(Some((teacher_id, cfg)))
            }
            None => Ok(None),
        }
    }

    async fn insert_rules(&self, rules: &[NetworkAccessRule]) -> DomainResult<()> {
        let now = Utc::now();
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        // 先把该教师已过期但 active_slot 还挂着的规则清掉，释放唯一槽位。
        sqlx::query(
            "UPDATE network_access_rules
             SET active_slot = NULL
             WHERE teacher_id = ?
               AND active_slot = 1
               AND revoked_at IS NULL
               AND expires_at IS NOT NULL
               AND expires_at <= ?",
        )
        .bind(rules.first().map(|r| r.teacher_id.as_str()).unwrap_or(""))
        .bind(now.naive_utc())
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        for rule in rules {
            let slot = if rule.is_active(now) { Some(1i8) } else { None };
            sqlx::query(
                "INSERT INTO network_access_rules
                   (id, teacher_id, target_type, target, target_label, allow, reason,
                    expires_at, created_at, revoked_at, active_slot)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&rule.id)
            .bind(&rule.teacher_id)
            .bind(&rule.target_type)
            .bind(&rule.target)
            .bind(&rule.label)
            .bind(rule.allow as i8)
            .bind(&rule.reason)
            .bind(rule.expires_at.map(|d| d.naive_utc()))
            .bind(rule.created_at.naive_utc())
            .bind(rule.revoked_at.map(|d| d.naive_utc()))
            .bind(slot)
            .execute(&mut *tx)
            .await
            .map_err(|e| {
                map_unique_err(
                    e,
                    &format!("{} 已有生效规则，请先撤销后再下发", rule.target),
                )
            })?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn list_rules(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<NetworkAccessRule>> {
        let sql = format!(
            "SELECT {RULE_COLS} FROM network_access_rules
             WHERE teacher_id = ?
             ORDER BY created_at DESC, id DESC
             LIMIT ?"
        );
        let rows = sqlx::query(&sql)
            .bind(teacher_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(rule_from_row).collect()
    }

    async fn list_active_rules(
        &self,
        teacher_id: &str,
        now: DateTime<Utc>,
        limit: i64,
    ) -> DomainResult<Vec<NetworkAccessRule>> {
        let sql = format!(
            "SELECT {RULE_COLS} FROM network_access_rules
             WHERE teacher_id = ?
               AND revoked_at IS NULL
               AND (expires_at IS NULL OR expires_at > ?)
             ORDER BY created_at DESC, id DESC
             LIMIT ?"
        );
        let rows = sqlx::query(&sql)
            .bind(teacher_id)
            .bind(now.naive_utc())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(rule_from_row).collect()
    }

    async fn revoke_rule(
        &self,
        id: &str,
        teacher_id: &str,
        at: DateTime<Utc>,
    ) -> DomainResult<bool> {
        let result = sqlx::query(
            "UPDATE network_access_rules
             SET revoked_at = ?, active_slot = NULL
             WHERE id = ? AND teacher_id = ? AND revoked_at IS NULL",
        )
        .bind(at.naive_utc())
        .bind(id)
        .bind(teacher_id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(result.rows_affected() > 0)
    }
}

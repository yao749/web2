//! 第五章五子棋配对状态的 MySQL 仓储实现。
//!
//! 存储契约（`ai_course_pair_state`）：课程 + 课件 + 账号 唯一一行，`state_json` 存 `PairState` 文档。
//! 涉及双方的操作在单事务内按账号字典序建行并 `FOR UPDATE` 加锁，避免并发邀请/落子死锁。

use async_trait::async_trait;
use domain::error::{DomainError, DomainResult};
use domain::gomoku::{GomokuRepository, PairState, RosterEntry};
use sqlx::{MySqlPool, Row};

pub struct MySqlGomokuRepository {
    pool: MySqlPool,
}

impl MySqlGomokuRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

/// 解析存储行里的 JSON 文档；空串视为空状态，坏数据返回内部错误（事务内回滚）。
fn parse_state(raw: &str) -> DomainResult<PairState> {
    if raw.trim().is_empty() {
        return Ok(PairState::default());
    }
    serde_json::from_str::<PairState>(raw).map_err(|e| DomainError::internal(e.to_string()))
}

#[async_trait]
impl GomokuRepository for MySqlGomokuRepository {
    async fn roster_names(&self, course_id: &str) -> DomainResult<Vec<RosterEntry>> {
        let rows = sqlx::query(
            "SELECT u.user_id, u.real_name FROM `user` u
              WHERE u.role = 'STUDENT' AND u.approval_status = 'APPROVED' AND u.account_closed = 0
                AND u.user_id IN (SELECT student_key FROM v_course_roster WHERE course_id = ?)
              ORDER BY u.user_id",
        )
        .bind(course_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.into_iter()
            .map(|row| {
                Ok(RosterEntry {
                    account: row.try_get("user_id").map_err(map_err)?,
                    name: row.try_get("real_name").map_err(map_err)?,
                })
            })
            .collect()
    }

    async fn is_roster_member(&self, course_id: &str, account_id: &str) -> DomainResult<bool> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM `user`
              WHERE user_id = ? AND role = 'STUDENT' AND approval_status = 'APPROVED'
                AND account_closed = 0
                AND user_id IN (SELECT student_key FROM v_course_roster WHERE course_id = ?)",
        )
        .bind(account_id)
        .bind(course_id)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(exists > 0)
    }

    async fn read_state(
        &self,
        course_id: &str,
        material_id: &str,
        account_id: &str,
    ) -> DomainResult<PairState> {
        let row = sqlx::query(
            "SELECT CAST(state_json AS CHAR) AS state_json FROM ai_course_pair_state
              WHERE course_id = ? AND material_id = ? AND pair_key = ?",
        )
        .bind(course_id)
        .bind(material_id)
        .bind(account_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        // 单账号读取容错：无记录或内容无法解析时按空状态处理，不阻断页面。
        Ok(row
            .and_then(|row| {
                row.try_get::<Option<String>, _>("state_json")
                    .ok()
                    .flatten()
            })
            .and_then(|raw| serde_json::from_str::<PairState>(&raw).ok())
            .unwrap_or_default())
    }

    async fn mutate_state(
        &self,
        course_id: &str,
        material_id: &str,
        accounts: &[String],
        mutate: &(dyn for<'s> Fn(&'s mut PairState) -> DomainResult<()> + Send + Sync),
    ) -> DomainResult<PairState> {
        let mut keys: Vec<String> = accounts.to_vec();
        keys.sort();
        keys.dedup();

        let mut tx = self.pool.begin().await.map_err(map_err)?;
        // 每个账号一行；涉及双方的操作按账号字典序加锁，避免并发邀请/落子死锁。
        for account in &keys {
            sqlx::query(
                "INSERT INTO ai_course_pair_state (course_id, material_id, pair_key, state_json)
                 VALUES (?, ?, ?, '{}') ON DUPLICATE KEY UPDATE pair_key = VALUES(pair_key)",
            )
            .bind(course_id)
            .bind(material_id)
            .bind(account)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
            sqlx::query(
                "SELECT pair_key FROM ai_course_pair_state
                  WHERE course_id = ? AND material_id = ? AND pair_key = ? FOR UPDATE",
            )
            .bind(course_id)
            .bind(material_id)
            .bind(account)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_err)?;
        }

        let mut merged = PairState::default();
        for account in &keys {
            let row = sqlx::query(
                "SELECT CAST(state_json AS CHAR) AS state_json FROM ai_course_pair_state
                  WHERE course_id = ? AND material_id = ? AND pair_key = ?",
            )
            .bind(course_id)
            .bind(material_id)
            .bind(account)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_err)?;
            let raw: String = row.try_get("state_json").map_err(map_err)?;
            merged.merge_from(&parse_state(&raw)?);
        }

        // 领域规则在事务内执行；返回错误直接离开，tx 未提交自动回滚。
        mutate(&mut merged)?;

        let updated_raw =
            serde_json::to_string(&merged).map_err(|e| DomainError::internal(e.to_string()))?;
        for account in &keys {
            sqlx::query(
                "UPDATE ai_course_pair_state SET state_json = ?
                  WHERE course_id = ? AND material_id = ? AND pair_key = ?",
            )
            .bind(&updated_raw)
            .bind(course_id)
            .bind(material_id)
            .bind(account)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(merged)
    }
}

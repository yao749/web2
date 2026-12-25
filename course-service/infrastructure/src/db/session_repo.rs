use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::repository::UserSessionRepository;
use domain::session::UserSession;
use domain::user::{Role, UserId};
use sqlx::mysql::MySqlRow;
use sqlx::{MySqlPool, Row};

/// 登录会话仓储：user_session 一行 = 一台设备的一次登录。
pub struct MySqlUserSessionRepository {
    pool: MySqlPool,
}

impl MySqlUserSessionRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    if let sqlx::Error::Database(db) = &e {
        // sqlx 0.8 的 code() 返回 SQLSTATE，不再是 MySQL 数字码 1062；
        // is_unique_violation() 才是跨驱动可靠的判定。
        if db.is_unique_violation() {
            return DomainError::conflict("会话已存在");
        }
    }
    DomainError::internal(e.to_string())
}

fn utc(t: NaiveDateTime) -> DateTime<Utc> {
    DateTime::from_naive_utc_and_offset(t, Utc)
}

fn to_session(row: &MySqlRow) -> DomainResult<UserSession> {
    let role_raw: String = row.try_get("role").map_err(map_err)?;
    let created_at: NaiveDateTime = row.try_get("created_at").map_err(map_err)?;
    let last_seen_at: NaiveDateTime = row.try_get("last_seen_at").map_err(map_err)?;
    let expires_at: NaiveDateTime = row.try_get("expires_at").map_err(map_err)?;
    let trusted_until: Option<NaiveDateTime> = row.try_get("trusted_until").map_err(map_err)?;
    let revoked_at: Option<NaiveDateTime> = row.try_get("revoked_at").map_err(map_err)?;
    let remember: i8 = row.try_get("remember_me").map_err(map_err)?;
    Ok(UserSession {
        sid: row.try_get("sid").map_err(map_err)?,
        user_id: UserId::new(&row.try_get::<String, _>("user_id").map_err(map_err)?)?,
        role: Role::parse(&role_raw)?,
        device_id: row.try_get("device_id").map_err(map_err)?,
        device_label: row.try_get("device_label").map_err(map_err)?,
        ip: row.try_get("ip").map_err(map_err)?,
        ua: row.try_get("ua").map_err(map_err)?,
        created_at: utc(created_at),
        last_seen_at: utc(last_seen_at),
        expires_at: utc(expires_at),
        remember_me: remember != 0,
        trusted_until: trusted_until.map(utc),
        revoked_at: revoked_at.map(utc),
        revoked_by: row.try_get("revoked_by").map_err(map_err)?,
        revoke_reason: row.try_get("revoke_reason").map_err(map_err)?,
    })
}

const COLUMNS: &str = "sid, user_id, CAST(role AS CHAR) AS role, device_id, device_label, ip, ua,
     created_at, last_seen_at, expires_at, remember_me, trusted_until,
     revoked_at, revoked_by, revoke_reason";
const SESSION_COLUMNS: &str = "s.sid, s.user_id, CAST(s.role AS CHAR) AS role, s.device_id,
     s.device_label, s.ip, s.ua, s.created_at, s.last_seen_at, s.expires_at,
     s.remember_me, s.trusted_until, s.revoked_at, s.revoked_by, s.revoke_reason";

#[async_trait]
impl UserSessionRepository for MySqlUserSessionRepository {
    async fn insert(&self, s: &UserSession) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO user_session
                (sid, user_id, role, device_id, device_label, ip, ua,
                 created_at, last_seen_at, expires_at, remember_me, trusted_until)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&s.sid)
        .bind(s.user_id.as_str())
        .bind(s.role.as_str())
        .bind(&s.device_id)
        .bind(&s.device_label)
        .bind(&s.ip)
        .bind(&s.ua)
        .bind(s.created_at.naive_utc())
        .bind(s.last_seen_at.naive_utc())
        .bind(s.expires_at.naive_utc())
        .bind(if s.remember_me { 1i8 } else { 0i8 })
        .bind(s.trusted_until.map(|t| t.naive_utc()))
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn find_active(
        &self,
        sid: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<Option<UserSession>> {
        let row = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM user_session
              WHERE sid = ? AND revoked_at IS NULL AND expires_at > ?
              LIMIT 1"
        ))
        .bind(sid)
        .bind(now.naive_utc())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        row.as_ref().map(to_session).transpose()
    }

    async fn touch(
        &self,
        sid: &str,
        now: DateTime<Utc>,
        min_interval_secs: i64,
    ) -> DomainResult<()> {
        let cutoff = now - chrono::Duration::seconds(min_interval_secs.max(0));
        sqlx::query(
            "UPDATE user_session
                SET last_seen_at = ?
              WHERE sid = ? AND revoked_at IS NULL AND last_seen_at < ?",
        )
        .bind(now.naive_utc())
        .bind(sid)
        .bind(cutoff.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn list_active(&self, user_id: &UserId) -> DomainResult<Vec<UserSession>> {
        let rows = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM user_session
              WHERE user_id = ? AND revoked_at IS NULL AND expires_at > ?
              ORDER BY last_seen_at DESC, id DESC
              LIMIT 50"
        ))
        .bind(user_id.as_str())
        .bind(Utc::now().naive_utc())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.iter().map(to_session).collect()
    }

    async fn list_active_all(
        &self,
        user_id: Option<&UserId>,
        limit: i64,
    ) -> DomainResult<Vec<UserSession>> {
        let limit = limit.clamp(1, 500);
        let rows = match user_id {
            Some(id) => {
                sqlx::query(&format!(
                    "SELECT {COLUMNS} FROM user_session
                      WHERE user_id = ? AND revoked_at IS NULL AND expires_at > ?
                      ORDER BY last_seen_at DESC, id DESC
                      LIMIT ?"
                ))
                .bind(id.as_str())
                .bind(Utc::now().naive_utc())
                .bind(limit)
                .fetch_all(&self.pool)
                .await
            }
            None => {
                sqlx::query(&format!(
                    "SELECT {COLUMNS} FROM user_session
                      WHERE revoked_at IS NULL AND expires_at > ?
                      ORDER BY last_seen_at DESC, id DESC
                      LIMIT ?"
                ))
                .bind(Utc::now().naive_utc())
                .bind(limit)
                .fetch_all(&self.pool)
                .await
            }
        }
        .map_err(map_err)?;
        rows.iter().map(to_session).collect()
    }

    async fn revoke(
        &self,
        sid: &str,
        user_id: &UserId,
        by: &str,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<bool> {
        let affected = sqlx::query(
            "UPDATE user_session
                SET revoked_at = ?, revoked_by = ?, revoke_reason = ?
              WHERE sid = ? AND user_id = ? AND revoked_at IS NULL",
        )
        .bind(now.naive_utc())
        .bind(by)
        .bind(reason)
        .bind(sid)
        .bind(user_id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?
        .rows_affected();
        Ok(affected > 0)
    }

    async fn revoke_by_sid(
        &self,
        sid: &str,
        by: &str,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<bool> {
        let affected = sqlx::query(
            "UPDATE user_session
                SET revoked_at = ?, revoked_by = ?, revoke_reason = ?
              WHERE sid = ? AND revoked_at IS NULL",
        )
        .bind(now.naive_utc())
        .bind(by)
        .bind(reason)
        .bind(sid)
        .execute(&self.pool)
        .await
        .map_err(map_err)?
        .rows_affected();
        Ok(affected > 0)
    }

    async fn list_active_in_school(
        &self,
        school_id: &str,
        user_id: Option<&UserId>,
        limit: i64,
    ) -> DomainResult<Vec<UserSession>> {
        let limit = limit.clamp(1, 500);
        let rows = if let Some(id) = user_id {
            sqlx::query(&format!(
                "SELECT {SESSION_COLUMNS} FROM user_session s
                  JOIN user_school_member m
                    ON m.user_id = s.user_id AND m.school_id = ? AND m.status = 'active'
                  WHERE s.user_id = ? AND s.revoked_at IS NULL AND s.expires_at > ?
                  ORDER BY s.last_seen_at DESC, s.id DESC
                  LIMIT ?"
            ))
            .bind(school_id)
            .bind(id.as_str())
            .bind(Utc::now().naive_utc())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(&format!(
                "SELECT {SESSION_COLUMNS} FROM user_session s
                  JOIN user_school_member m
                    ON m.user_id = s.user_id AND m.school_id = ? AND m.status = 'active'
                  WHERE s.revoked_at IS NULL AND s.expires_at > ?
                  ORDER BY s.last_seen_at DESC, s.id DESC
                  LIMIT ?"
            ))
            .bind(school_id)
            .bind(Utc::now().naive_utc())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
        };
        let rows = rows.map_err(map_err)?;
        rows.iter().map(to_session).collect()
    }

    async fn revoke_by_sid_in_school(
        &self,
        sid: &str,
        school_id: &str,
        by: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<bool> {
        let affected = sqlx::query(
            "UPDATE user_session s
             JOIN user_school_member m ON m.user_id = s.user_id AND m.school_id = ? AND m.status = 'active'
             SET s.revoked_at = ?, s.revoked_by = ?, s.revoke_reason = 'school_admin_revoke'
             WHERE s.sid = ? AND s.revoked_at IS NULL AND s.expires_at > ?",
        )
        .bind(school_id).bind(now.naive_utc()).bind(by).bind(sid).bind(now.naive_utc())
        .execute(&self.pool).await.map_err(map_err)?.rows_affected();
        Ok(affected > 0)
    }

    async fn revoke_others(
        &self,
        user_id: &UserId,
        keep_sid: &str,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<u64> {
        let affected = sqlx::query(
            "UPDATE user_session
                SET revoked_at = ?, revoked_by = ?, revoke_reason = ?
              WHERE user_id = ? AND sid <> ? AND revoked_at IS NULL",
        )
        .bind(now.naive_utc())
        .bind(user_id.as_str())
        .bind(reason)
        .bind(user_id.as_str())
        .bind(keep_sid)
        .execute(&self.pool)
        .await
        .map_err(map_err)?
        .rows_affected();
        Ok(affected)
    }

    async fn revoke_all(
        &self,
        user_id: &UserId,
        by: &str,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<u64> {
        let affected = sqlx::query(
            "UPDATE user_session
                SET revoked_at = ?, revoked_by = ?, revoke_reason = ?
              WHERE user_id = ? AND revoked_at IS NULL",
        )
        .bind(now.naive_utc())
        .bind(by)
        .bind(reason)
        .bind(user_id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?
        .rows_affected();
        Ok(affected)
    }

    async fn set_trusted(
        &self,
        sid: &str,
        user_id: &UserId,
        until: DateTime<Utc>,
    ) -> DomainResult<bool> {
        let affected = sqlx::query(
            "UPDATE user_session
                SET trusted_until = ?
              WHERE sid = ? AND user_id = ? AND revoked_at IS NULL",
        )
        .bind(until.naive_utc())
        .bind(sid)
        .bind(user_id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?
        .rows_affected();
        Ok(affected > 0)
    }

    async fn count_active(&self, user_id: &UserId, now: DateTime<Utc>) -> DomainResult<i64> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM user_session
              WHERE user_id = ? AND revoked_at IS NULL AND expires_at > ?",
        )
        .bind(user_id.as_str())
        .bind(now.naive_utc())
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(count)
    }
}

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::intern_request::{InternRequest, InternRequestKind};
use domain::intern_request_port::InternRequestRepository;
use domain::user::UserId;
use sqlx::mysql::MySqlRow;
use sqlx::{MySqlPool, Row};

pub struct MySqlInternRequestRepository {
    pool: MySqlPool,
}

impl MySqlInternRequestRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(error: sqlx::Error) -> DomainError {
    DomainError::internal(error.to_string())
}

fn time(value: Option<NaiveDateTime>) -> Option<DateTime<Utc>> {
    value.map(|v| DateTime::from_naive_utc_and_offset(v, Utc))
}

fn map_request(row: &MySqlRow) -> DomainResult<InternRequest> {
    let kind: String = row.try_get("kind").map_err(map_err)?;
    let kind = match kind.as_str() {
        "CONVERT" => InternRequestKind::Convert,
        "RENEW" => InternRequestKind::Renew,
        _ => return Err(DomainError::internal("未知实习生申请类型")),
    };
    Ok(InternRequest {
        id: row.try_get("id").map_err(map_err)?,
        user_id: row.try_get("user_id").map_err(map_err)?,
        real_name: row.try_get("real_name").map_err(map_err)?,
        school: row.try_get("school").map_err(map_err)?,
        kind,
        reason: row.try_get("reason").map_err(map_err)?,
        requested_expires_at: time(row.try_get("requested_expires_at").map_err(map_err)?),
        current_expires_at: time(row.try_get("current_expires_at").map_err(map_err)?),
        approved_expires_at: time(row.try_get("approved_expires_at").map_err(map_err)?),
        status: row.try_get("status").map_err(map_err)?,
        created_at: time(row.try_get("created_at").map_err(map_err)?)
            .ok_or_else(|| DomainError::internal("申请缺少创建时间"))?,
        reviewed_at: time(row.try_get("reviewed_at").map_err(map_err)?),
        review_note: row.try_get("review_note").map_err(map_err)?,
    })
}

const SELECT: &str = "SELECT r.id, r.user_id, u.real_name, u.school, r.kind, r.reason,
    r.requested_expires_at, r.current_expires_at, r.approved_expires_at, r.status,
    r.created_at, r.reviewed_at, r.review_note
    FROM intern_account_request r JOIN `user` u ON u.user_id = r.user_id";

#[async_trait]
impl InternRequestRepository for MySqlInternRequestRepository {
    async fn request(
        &self,
        user_id: &UserId,
        kind: InternRequestKind,
        reason: &str,
        requested_expires_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> DomainResult<InternRequest> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        // 锁账号保证同一账号不会并发产生两条待审批申请。
        let current: Option<(String, Option<NaiveDateTime>, i8)> = sqlx::query_as(
            "SELECT role, access_expires_at, account_closed FROM `user` WHERE user_id=? FOR UPDATE",
        )
        .bind(user_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let (role, expires_at, closed) = current.ok_or(DomainError::NotFound)?;
        if role != "INTERN" || closed != 0 {
            return Err(DomainError::conflict("只有未注销的实习生账号可以提交申请"));
        }
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM intern_account_request WHERE user_id=? AND status='PENDING' ORDER BY id DESC LIMIT 1",
        )
        .bind(user_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let id = if let Some(id) = existing {
            id
        } else {
            let result = sqlx::query(
                "INSERT INTO intern_account_request
                 (user_id, kind, reason, requested_expires_at, current_expires_at, status, created_at)
                 VALUES (?, ?, ?, ?, ?, 'PENDING', ?)",
            )
            .bind(user_id.as_str())
            .bind(kind.as_str())
            .bind(reason)
            .bind(requested_expires_at.map(|v| v.naive_utc()))
            .bind(expires_at)
            .bind(now.naive_utc())
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
            result.last_insert_id() as i64
        };
        tx.commit().await.map_err(map_err)?;
        self.find_request(id)
            .await?
            .ok_or_else(|| DomainError::internal("申请写入后读取失败"))
    }

    async fn my_requests(&self, user_id: &UserId) -> DomainResult<Vec<InternRequest>> {
        let rows = sqlx::query(&format!(
            "{SELECT} WHERE r.user_id=? ORDER BY r.id DESC LIMIT 20"
        ))
        .bind(user_id.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.iter().map(map_request).collect()
    }

    async fn list_requests(
        &self,
        status: Option<&str>,
        school: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<InternRequest>> {
        let rows = sqlx::query(&format!(
            "{SELECT} WHERE (? IS NULL OR r.status=?) AND (? IS NULL OR u.school=?)
             ORDER BY r.id DESC LIMIT ?"
        ))
        .bind(status)
        .bind(status)
        .bind(school)
        .bind(school)
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.iter().map(map_request).collect()
    }

    async fn find_request(&self, id: i64) -> DomainResult<Option<InternRequest>> {
        let row: Option<MySqlRow> = sqlx::query(&format!("{SELECT} WHERE r.id=?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.as_ref().map(map_request).transpose()
    }

    async fn reject(
        &self,
        id: i64,
        reviewer: &str,
        note: Option<&str>,
        now: DateTime<Utc>,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let status: Option<String> =
            sqlx::query_scalar("SELECT status FROM intern_account_request WHERE id=? FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_err)?;
        if status.as_deref() != Some("PENDING") {
            return Err(DomainError::conflict("该申请已处理或不存在"));
        }
        sqlx::query(
            "UPDATE intern_account_request SET status='REJECTED', reviewed_by=?, reviewed_at=?, review_note=? WHERE id=?",
        )
        .bind(reviewer)
        .bind(now.naive_utc())
        .bind(note)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn approve(
        &self,
        id: i64,
        reviewer: &str,
        note: Option<&str>,
        approved_expires_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT user_id, kind FROM intern_account_request WHERE id=? FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let (user_id, kind) = row.ok_or(DomainError::NotFound)?;
        let status: Option<String> =
            sqlx::query_scalar("SELECT status FROM intern_account_request WHERE id=?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_err)?;
        if status.as_deref() != Some("PENDING") {
            return Err(DomainError::conflict("该申请已处理或不存在"));
        }
        let account: Option<(String, i8)> =
            sqlx::query_as("SELECT role, account_closed FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(&user_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_err)?;
        let (role, closed) = account.ok_or(DomainError::NotFound)?;
        if role != "INTERN" || closed != 0 {
            return Err(DomainError::conflict("账号状态已变化，无法审批"));
        }
        let (new_role, new_expiry) = if kind == "CONVERT" {
            if approved_expires_at.is_some() {
                return Err(DomainError::invalid("转正申请不能设置使用期限"));
            }
            ("TEACHER", None)
        } else {
            let expiry = approved_expires_at
                .ok_or_else(|| DomainError::invalid("续期申请必须确认新的使用期限"))?;
            if expiry <= now {
                return Err(DomainError::invalid("新的使用期限必须晚于当前时间"));
            }
            ("INTERN", Some(expiry.naive_utc()))
        };
        sqlx::query("UPDATE `user` SET role=?, access_expires_at=? WHERE user_id=?")
            .bind(new_role)
            .bind(new_expiry)
            .bind(&user_id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        sqlx::query(
            "UPDATE intern_account_request SET status='APPROVED', approved_expires_at=?, reviewed_by=?, reviewed_at=?, review_note=? WHERE id=?",
        )
        .bind(new_expiry)
        .bind(reviewer)
        .bind(now.naive_utc())
        .bind(note)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }
}

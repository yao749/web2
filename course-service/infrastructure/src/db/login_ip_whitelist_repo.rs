use async_trait::async_trait;
use domain::error::{DomainError, DomainResult};
use domain::login_ip_whitelist_port::{
    LoginIpWhitelistEntry, LoginIpWhitelistRepository, LoginIpWhitelistStatus,
};
use sqlx::mysql::MySqlRow;
use sqlx::{MySqlPool, Row};

pub struct MySqlLoginIpWhitelistRepository {
    pool: MySqlPool,
}

impl MySqlLoginIpWhitelistRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }

    fn err(e: sqlx::Error) -> DomainError {
        tracing::error!("Login IP whitelist repository failed: {e}");
        DomainError::internal("登录 IP 白名单操作失败")
    }
}

const SELECT_COLUMNS: &str =
    "SELECT w.entry_id,w.school_id,s.name AS school_name,w.ip_cidr,w.reason,w.status, \
    w.requested_by,COALESCE(ru.real_name,w.requested_by) AS requested_by_name, \
    w.reviewed_by,COALESCE(rv.real_name,'') AS reviewed_by_name, \
    w.reviewed_at,w.review_note,w.created_at \
    FROM login_ip_whitelist w \
    JOIN school s ON s.school_id=w.school_id \
    LEFT JOIN `user` ru ON ru.user_id=w.requested_by \
    LEFT JOIN `user` rv ON rv.user_id=w.reviewed_by ";

fn map_row(row: MySqlRow) -> DomainResult<LoginIpWhitelistEntry> {
    let status_text: String = row
        .try_get("status")
        .map_err(MySqlLoginIpWhitelistRepository::err)?;
    let status = LoginIpWhitelistStatus::parse(status_text.as_str())
        .ok_or_else(|| DomainError::internal("未知的登录 IP 白名单状态"))?;
    Ok(LoginIpWhitelistEntry {
        entry_id: row
            .try_get("entry_id")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        school_id: row
            .try_get("school_id")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        school_name: row
            .try_get("school_name")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        ip_cidr: row
            .try_get("ip_cidr")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        reason: row
            .try_get("reason")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        status,
        requested_by: row
            .try_get("requested_by")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        requested_by_name: row
            .try_get("requested_by_name")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        reviewed_by: row
            .try_get("reviewed_by")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        reviewed_by_name: row
            .try_get("reviewed_by_name")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        reviewed_at: row
            .try_get("reviewed_at")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        review_note: row
            .try_get("review_note")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
        created_at: row
            .try_get("created_at")
            .map_err(MySqlLoginIpWhitelistRepository::err)?,
    })
}

async fn insert_audit(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    entry_id: i64,
    school_id: &str,
    ip_cidr: &str,
    action: &str,
    actor_id: &str,
    note: &str,
) -> DomainResult<()> {
    sqlx::query(
        "INSERT INTO login_ip_whitelist_audit(entry_id,school_id,ip_cidr,action_key,actor_id,note) \
         VALUES(?,?,?,?,?,?)",
    )
    .bind(entry_id)
    .bind(school_id)
    .bind(ip_cidr)
    .bind(action)
    .bind(actor_id)
    .bind(note)
    .execute(&mut **tx)
    .await
    .map_err(MySqlLoginIpWhitelistRepository::err)?;
    Ok(())
}

async fn ensure_active_school(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    school_id: &str,
) -> DomainResult<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM school WHERE school_id=? AND status='active'")
            .bind(school_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(MySqlLoginIpWhitelistRepository::err)?;
    if count == 0 {
        return Err(DomainError::invalid("学校不存在或已停用"));
    }
    Ok(())
}

#[async_trait]
impl LoginIpWhitelistRepository for MySqlLoginIpWhitelistRepository {
    async fn list_for_school(&self, school_id: &str) -> DomainResult<Vec<LoginIpWhitelistEntry>> {
        let sql = format!(
            "{SELECT_COLUMNS} WHERE w.school_id=? \
             ORDER BY FIELD(w.status,'pending','approved','rejected'), w.updated_at DESC, w.entry_id DESC LIMIT 200"
        );
        let rows = sqlx::query(&sql)
            .bind(school_id)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::err)?;
        rows.into_iter().map(map_row).collect()
    }

    async fn list_all(
        &self,
        status: Option<LoginIpWhitelistStatus>,
    ) -> DomainResult<Vec<LoginIpWhitelistEntry>> {
        let rows = if let Some(status) = status {
            let sql = format!(
                "{SELECT_COLUMNS} WHERE w.status=? \
                 ORDER BY w.status='pending' DESC, w.updated_at DESC, w.entry_id DESC LIMIT 500"
            );
            sqlx::query(&sql)
                .bind(status.as_key())
                .fetch_all(&self.pool)
                .await
                .map_err(Self::err)?
        } else {
            let sql = format!(
                "{SELECT_COLUMNS} \
                 ORDER BY w.status='pending' DESC, w.updated_at DESC, w.entry_id DESC LIMIT 500"
            );
            sqlx::query(&sql)
                .fetch_all(&self.pool)
                .await
                .map_err(Self::err)?
        };
        rows.into_iter().map(map_row).collect()
    }

    async fn submit_application(
        &self,
        school_id: &str,
        ip_cidr: &str,
        reason: &str,
        requested_by: &str,
    ) -> DomainResult<i64> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        ensure_active_school(&mut tx, school_id).await?;
        let existing: Option<(i64, String)> = sqlx::query_as(
            "SELECT entry_id,status FROM login_ip_whitelist WHERE school_id=? AND ip_cidr=? FOR UPDATE",
        )
        .bind(school_id)
        .bind(ip_cidr)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::err)?;
        let id = if let Some((entry_id, status)) = existing {
            match status.as_str() {
                "pending" => {
                    return Err(DomainError::conflict("该 IP 已有待审批申请，请勿重复申请"))
                }
                "approved" => return Err(DomainError::conflict("该 IP 已在本校登录白名单中")),
                _ => {
                    sqlx::query(
                        "UPDATE login_ip_whitelist SET reason=?,status='pending',requested_by=?, \
                         reviewed_by=NULL,reviewed_at=NULL,review_note='' WHERE entry_id=?",
                    )
                    .bind(reason)
                    .bind(requested_by)
                    .bind(entry_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(Self::err)?;
                    entry_id
                }
            }
        } else {
            let result = sqlx::query(
                "INSERT INTO login_ip_whitelist(school_id,ip_cidr,reason,status,requested_by) \
                 VALUES(?,?,?,'pending',?)",
            )
            .bind(school_id)
            .bind(ip_cidr)
            .bind(reason)
            .bind(requested_by)
            .execute(&mut *tx)
            .await;
            let result = match result {
                Ok(result) => result,
                Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
                    return Err(DomainError::conflict("该 IP 已有待审批申请，请勿重复申请"));
                }
                Err(e) => return Err(Self::err(e)),
            };
            result.last_insert_id() as i64
        };
        insert_audit(
            &mut tx,
            id,
            school_id,
            ip_cidr,
            "SUBMIT",
            requested_by,
            reason,
        )
        .await?;
        tx.commit().await.map_err(Self::err)?;
        Ok(id)
    }

    async fn review(
        &self,
        entry_id: i64,
        reviewer_id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let row: Option<(String, String, String)> = sqlx::query_as(
            "SELECT school_id,ip_cidr,status FROM login_ip_whitelist WHERE entry_id=? FOR UPDATE",
        )
        .bind(entry_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::err)?;
        let Some((school_id, ip_cidr, status)) = row else {
            return Err(DomainError::NotFound);
        };
        if status != "pending" {
            return Err(DomainError::conflict("该申请已经处理"));
        }
        let next_status = if approve { "approved" } else { "rejected" };
        sqlx::query(
            "UPDATE login_ip_whitelist SET status=?,reviewed_by=?,reviewed_at=NOW(),review_note=? \
             WHERE entry_id=? AND status='pending'",
        )
        .bind(next_status)
        .bind(reviewer_id)
        .bind(note)
        .bind(entry_id)
        .execute(&mut *tx)
        .await
        .map_err(Self::err)?;
        insert_audit(
            &mut tx,
            entry_id,
            &school_id,
            &ip_cidr,
            if approve { "APPROVE" } else { "REJECT" },
            reviewer_id,
            note,
        )
        .await?;
        tx.commit().await.map_err(Self::err)?;
        Ok(())
    }

    async fn direct_add(
        &self,
        school_id: &str,
        ip_cidr: &str,
        reason: &str,
        admin_id: &str,
    ) -> DomainResult<i64> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        ensure_active_school(&mut tx, school_id).await?;
        let existing: Option<(i64, String)> = sqlx::query_as(
            "SELECT entry_id,status FROM login_ip_whitelist WHERE school_id=? AND ip_cidr=? FOR UPDATE",
        )
        .bind(school_id)
        .bind(ip_cidr)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::err)?;
        let id = if let Some((entry_id, status)) = existing {
            match status.as_str() {
                "approved" => return Err(DomainError::conflict("该 IP 已在本校登录白名单中")),
                "pending" => {
                    return Err(DomainError::conflict(
                        "该 IP 已有待审批申请，请在待审批列表中处理",
                    ))
                }
                _ => {
                    sqlx::query(
                        "UPDATE login_ip_whitelist SET reason=?,status='approved',requested_by=?, \
                         reviewed_by=?,reviewed_at=NOW(),review_note='主管理员直接添加' WHERE entry_id=?",
                    )
                    .bind(reason)
                    .bind(admin_id)
                    .bind(admin_id)
                    .bind(entry_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(Self::err)?;
                    entry_id
                }
            }
        } else {
            let result = sqlx::query(
                "INSERT INTO login_ip_whitelist(school_id,ip_cidr,reason,status,requested_by,reviewed_by,reviewed_at,review_note) \
                 VALUES(?,?,?,'approved',?,?,NOW(),'主管理员直接添加')",
            )
            .bind(school_id)
            .bind(ip_cidr)
            .bind(reason)
            .bind(admin_id)
            .bind(admin_id)
            .execute(&mut *tx)
            .await;
            let result = match result {
                Ok(result) => result,
                Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
                    return Err(DomainError::conflict("该 IP 已在本校登录白名单中"));
                }
                Err(e) => return Err(Self::err(e)),
            };
            result.last_insert_id() as i64
        };
        insert_audit(
            &mut tx,
            id,
            school_id,
            ip_cidr,
            "DIRECT_ADD",
            admin_id,
            reason,
        )
        .await?;
        tx.commit().await.map_err(Self::err)?;
        Ok(id)
    }

    async fn remove(&self, entry_id: i64, actor_id: &str, note: &str) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT school_id,ip_cidr FROM login_ip_whitelist WHERE entry_id=? FOR UPDATE",
        )
        .bind(entry_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::err)?;
        let Some((school_id, ip_cidr)) = row else {
            return Err(DomainError::NotFound);
        };
        sqlx::query("DELETE FROM login_ip_whitelist WHERE entry_id=?")
            .bind(entry_id)
            .execute(&mut *tx)
            .await
            .map_err(Self::err)?;
        insert_audit(
            &mut tx, entry_id, &school_id, &ip_cidr, "REMOVE", actor_id, note,
        )
        .await?;
        tx.commit().await.map_err(Self::err)?;
        Ok(())
    }

    async fn list_approved_rules(&self) -> DomainResult<Vec<String>> {
        sqlx::query_scalar(
            "SELECT ip_cidr FROM login_ip_whitelist WHERE status='approved' ORDER BY ip_cidr",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(Self::err)
    }
}

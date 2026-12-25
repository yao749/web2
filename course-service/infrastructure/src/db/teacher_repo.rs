use async_trait::async_trait;
use chrono::{DateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::repository::TeacherRepository;
use domain::user::{ApprovalStatus, PasswordHash, Role, TeacherAccount, UserId};
use sqlx::mysql::MySqlRow;
use sqlx::{MySqlPool, Row};

/// 教师账号仓储：直接复用平台既有的 `user` 表（role = TEACHER）。
pub struct MySqlTeacherRepository {
    pool: MySqlPool,
}

impl MySqlTeacherRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    if let sqlx::Error::Database(db) = &e {
        // sqlx 0.8 的 code() 返回 SQLSTATE，不再是 MySQL 数字码 1062；
        // is_unique_violation() 才是跨驱动可靠的判定。
        if db.is_unique_violation() {
            return DomainError::conflict("这个工号已经被注册了");
        }
    }
    DomainError::internal(e.to_string())
}

fn to_account(row: &MySqlRow) -> DomainResult<TeacherAccount> {
    let role_raw: String = row.try_get("role").map_err(map_err)?;
    let approval_raw: String = row.try_get("approval_status").map_err(map_err)?;
    let locked: Option<chrono::NaiveDateTime> = row.try_get("locked_until").map_err(map_err)?;
    let active_session_id: Option<String> = row.try_get("active_session_id").map_err(map_err)?;
    Ok(TeacherAccount {
        id: UserId::new(
            row.try_get::<String, _>("user_id")
                .map_err(map_err)?
                .as_str(),
        )?,
        real_name: row.try_get("real_name").map_err(map_err)?,
        school: row.try_get("school").map_err(map_err)?,
        password_hash: PasswordHash::from_raw(row.try_get("password").map_err(map_err)?),
        role: Role::parse(&role_raw)?,
        approval: ApprovalStatus::parse(&approval_raw)?,
        locked_until: locked.map(|t| DateTime::from_naive_utc_and_offset(t, Utc)),
        active_session_id,
        email: row.try_get("email").map_err(map_err)?,
        email_verified: row.try_get::<i8, _>("email_verified").map_err(map_err)? != 0,
        access_expires_at: row
            .try_get::<Option<chrono::NaiveDateTime>, _>("access_expires_at")
            .map_err(map_err)?
            .map(|t| DateTime::from_naive_utc_and_offset(t, Utc)),
        account_closed: row.try_get::<i8, _>("account_closed").map_err(map_err)? != 0,
    })
}

const ACCOUNT_COLUMNS: &str = "user_id, password, real_name, school, CAST(role AS CHAR) AS role,
     CAST(approval_status AS CHAR) AS approval_status, locked_until, active_session_id,
     email, email_verified, access_expires_at, account_closed";

#[async_trait]
impl TeacherRepository for MySqlTeacherRepository {
    async fn find_by_id(&self, id: &UserId) -> DomainResult<Option<TeacherAccount>> {
        let row = sqlx::query(&format!(
            "SELECT {ACCOUNT_COLUMNS} FROM user WHERE user_id = ? LIMIT 1"
        ))
        .bind(id.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        match row {
            Some(row) => Ok(Some(to_account(&row)?)),
            None => Ok(None),
        }
    }

    async fn find_student_by_school_and_no(
        &self,
        school_id: &str,
        student_no: &str,
    ) -> DomainResult<Option<TeacherAccount>> {
        let school_id = domain::school_membership::SchoolId::new(school_id)?;
        let row = sqlx::query(&format!(
            "SELECT {ACCOUNT_COLUMNS}
             FROM school sc
             JOIN student s ON s.school_id = sc.school_id
             JOIN platform_student_roster_identity i ON i.roster_student_id = s.id
             JOIN `user` u ON u.user_id = i.platform_user_id
             WHERE sc.school_id = ?
               AND sc.status = 'active'
               AND s.student_no = ?
               AND CAST(u.role AS CHAR) = 'STUDENT'
               AND u.approval_status = 'APPROVED'
               AND u.account_closed = 0
             LIMIT 1"
        ))
        .bind(school_id.as_str())
        .bind(student_no.trim())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        match row {
            Some(row) => Ok(Some(to_account(&row)?)),
            None => Ok(None),
        }
    }

    async fn is_active_teacher_member(
        &self,
        school_id: &str,
        user_id: &UserId,
    ) -> DomainResult<bool> {
        let school_id = domain::school_membership::SchoolId::new(school_id)?;
        let row = sqlx::query(
            "SELECT 1
             FROM school sc
             JOIN user_school_member m ON m.school_id = sc.school_id
             JOIN school_member_role r ON r.school_id = m.school_id AND r.user_id = m.user_id
             WHERE sc.school_id = ?
               AND sc.status = 'active'
               AND m.user_id = ?
               AND m.status = 'active'
               AND r.role_key = 'teacher'
               AND r.status = 'active'
             LIMIT 1",
        )
        .bind(school_id.as_str())
        .bind(user_id.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(row.is_some())
    }

    async fn insert(&self, account: &TeacherAccount) -> DomainResult<()> {
        // 自助注册写 PENDING；管理员批准后才置 APPROVED
        sqlx::query(
            "INSERT INTO user (user_id, password, pwd_version, real_name, school, role,
                               approval_status, must_change_pwd, pwd_fail_count, register_time,
                               access_expires_at, account_closed)
             VALUES (?, ?, 1, ?, ?, ?, ?, 0, 0, ?, ?, 0)",
        )
        .bind(account.id.as_str())
        .bind(account.password_hash.as_str())
        .bind(&account.real_name)
        .bind(&account.school)
        .bind(account.role.as_str())
        .bind(account.approval.as_str())
        .bind(Utc::now().naive_utc())
        .bind(account.access_expires_at.map(|t| t.naive_utc()))
        .bind(account.account_closed)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update_password(&self, id: &UserId, hash: &PasswordHash) -> DomainResult<()> {
        sqlx::query("UPDATE user SET password = ? WHERE user_id = ?")
            .bind(hash.as_str())
            .bind(id.as_str())
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn change_password(&self, id: &UserId, hash: &PasswordHash) -> DomainResult<()> {
        let result = sqlx::query(
            "UPDATE user
                SET password = ?,
                    pwd_version = COALESCE(pwd_version, 1) + 1,
                    must_change_pwd = 0,
                    pwd_fail_count = 0,
                    locked_until = NULL,
                    active_session_id = 'revoked',
                    active_session_at = NULL
              WHERE user_id = ?",
        )
        .bind(hash.as_str())
        .bind(id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        if result.rows_affected() == 0 {
            return Err(DomainError::NotFound);
        }
        Ok(())
    }

    async fn revoke_sessions(&self, id: &UserId) -> DomainResult<()> {
        sqlx::query(
            "UPDATE user SET active_session_id = 'revoked', active_session_at = NULL WHERE user_id = ?",
        )
        .bind(id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn find_by_email(&self, email: &str) -> DomainResult<Option<TeacherAccount>> {
        let row = sqlx::query(&format!(
            "SELECT {ACCOUNT_COLUMNS} FROM user WHERE email = ? LIMIT 1"
        ))
        .bind(email)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        match row {
            Some(row) => Ok(Some(to_account(&row)?)),
            None => Ok(None),
        }
    }

    async fn set_email(&self, id: &UserId, email: &str) -> DomainResult<()> {
        sqlx::query("UPDATE user SET email = ?, email_verified = 1 WHERE user_id = ?")
            .bind(email)
            .bind(id.as_str())
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn create_email_code(
        &self,
        email: &str,
        purpose: &str,
        code_hash: &str,
        expires_at: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<()> {
        // 顺手清理一天前已过期的码，避免表无限增长
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(1)).naive_utc();
        sqlx::query("DELETE FROM email_code WHERE expires_at < ?")
            .bind(cutoff)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        sqlx::query(
            "INSERT INTO email_code (email, purpose, code_hash, expires_at, used, tries, created_at)
             VALUES (?, ?, ?, ?, 0, 0, ?)",
        )
        .bind(email)
        .bind(purpose)
        .bind(code_hash)
        .bind(expires_at.naive_utc())
        .bind(chrono::Utc::now().naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn last_email_code_at(
        &self,
        email: &str,
        purpose: &str,
    ) -> DomainResult<Option<chrono::DateTime<chrono::Utc>>> {
        let row = sqlx::query(
            "SELECT created_at FROM email_code WHERE email = ? AND purpose = ?
             ORDER BY id DESC LIMIT 1",
        )
        .bind(email)
        .bind(purpose)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(row.map(|r| {
            let t: chrono::NaiveDateTime = r.try_get("created_at").unwrap_or_default();
            chrono::DateTime::from_naive_utc_and_offset(t, chrono::Utc)
        }))
    }

    async fn consume_email_code(
        &self,
        email: &str,
        purpose: &str,
        code_hash: &str,
    ) -> DomainResult<bool> {
        let now = chrono::Utc::now().naive_utc();
        let result = sqlx::query(
            "UPDATE email_code SET used = 1
             WHERE email = ? AND purpose = ? AND code_hash = ? AND used = 0 AND expires_at > ?
             ORDER BY id DESC LIMIT 1",
        )
        .bind(email)
        .bind(purpose)
        .bind(code_hash)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(result.rows_affected() > 0)
    }

    async fn note_email_code_failure(&self, email: &str, purpose: &str) -> DomainResult<()> {
        let now = chrono::Utc::now().naive_utc();
        // MySQL SET 从左到右：tries 先自增，used 的 IF 读到的是自增后的值（第 5 次错即烧毁）
        sqlx::query(
            "UPDATE email_code SET tries = tries + 1, used = IF(tries >= 5, 1, used)
             WHERE email = ? AND purpose = ? AND used = 0 AND expires_at > ?
             ORDER BY id DESC LIMIT 1",
        )
        .bind(email)
        .bind(purpose)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn list_pending_teachers(&self, limit: i64) -> DomainResult<Vec<TeacherAccount>> {
        let rows = sqlx::query(&format!(
            "SELECT {ACCOUNT_COLUMNS} FROM user
              WHERE role = 'TEACHER' AND approval_status = 'PENDING'
              ORDER BY register_time ASC, user_id ASC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        rows.iter().map(to_account).collect()
    }

    async fn list_approved(&self, limit: i64) -> DomainResult<Vec<TeacherAccount>> {
        let rows = sqlx::query(&format!(
            "SELECT {ACCOUNT_COLUMNS} FROM user
              WHERE role IN ('TEACHER', 'INTERN') AND approval_status = 'APPROVED'
                AND account_closed = 0 AND (access_expires_at IS NULL OR access_expires_at > UTC_TIMESTAMP())
              ORDER BY user_id ASC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.iter().map(to_account).collect()
    }

    async fn set_approval(&self, id: &UserId, status: ApprovalStatus) -> DomainResult<()> {
        let affected = sqlx::query(
            "UPDATE user SET approval_status = ?
              WHERE user_id = ? AND role IN ('TEACHER', 'INTERN')",
        )
        .bind(status.as_str())
        .bind(id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?
        .rows_affected();
        if affected == 0 {
            return Err(DomainError::NotFound);
        }
        Ok(())
    }

    async fn mark_login_failure(
        &self,
        id: &UserId,
        max_fails: i32,
        lock_minutes: i64,
    ) -> DomainResult<()> {
        // 一条 SQL 里完成「计数 +1、到阈值就上锁」，避免并发下读-改-写丢计数。
        // 已经锁着的不再延长：等人为解锁或到期，比无限续锁更可预期。
        //
        // 顺序很重要：MySQL 的 SET 从左到右求值，后面的表达式看到的是**已更新**的列值。
        // 所以 `locked_until` 必须写在 `pwd_fail_count = pwd_fail_count + 1` 之前，
        // 否则 `pwd_fail_count + 1` 会被多加一次，第 4 次错口令就锁号。
        let now = Utc::now().naive_utc();
        let lock_until = now + chrono::TimeDelta::try_minutes(lock_minutes).unwrap_or_default();
        sqlx::query(
            "UPDATE user
                SET locked_until = CASE
                        WHEN pwd_fail_count + 1 >= ? AND (locked_until IS NULL OR locked_until <= ?)
                        THEN ? ELSE locked_until END,
                    pwd_fail_count = pwd_fail_count + 1
              WHERE user_id = ?",
        )
        .bind(max_fails)
        .bind(now)
        .bind(lock_until)
        .bind(id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn clear_login_failure(&self, id: &UserId) -> DomainResult<()> {
        // 只在确实有失败记录时才写，正常登录不产生任何写操作
        sqlx::query(
            "UPDATE user SET pwd_fail_count = 0, locked_until = NULL
              WHERE user_id = ? AND (pwd_fail_count > 0 OR locked_until IS NOT NULL)",
        )
        .bind(id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn set_active_session(&self, id: &UserId, session_id: &str) -> DomainResult<()> {
        sqlx::query(
            "UPDATE user
                SET active_session_id = ?, active_session_at = ?
              WHERE user_id = ?",
        )
        .bind(session_id)
        .bind(Utc::now().naive_utc())
        .bind(id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn clear_active_session(&self, id: &UserId, session_id: &str) -> DomainResult<()> {
        sqlx::query(
            "UPDATE user
                SET active_session_id = NULL, active_session_at = NULL
              WHERE user_id = ? AND active_session_id = ?",
        )
        .bind(id.as_str())
        .bind(session_id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }
}

/// 供 API 层展示用（不需要密码）。
pub struct TeacherProfile {
    pub id: String,
    pub real_name: String,
    pub school: String,
    pub role: String,
    pub register_time: Option<DateTime<Utc>>,
}

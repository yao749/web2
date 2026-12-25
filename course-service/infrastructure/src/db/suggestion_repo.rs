//! 教师建议 MySQL 仓储。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::repository::SuggestionRepository;
use domain::suggestion::{TeacherSuggestion, RECIPIENT_PLATFORM_ADMIN, RECIPIENT_SCHOOL_ADMIN};
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

pub struct MySqlSuggestionRepository {
    pool: MySqlPool,
}

impl MySqlSuggestionRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const COLS: &str = "id, teacher_id, teacher_name, category, content, status, created_at,
                    updated_at, handled_at, school_id, recipient_scope,
                    platform_admin_read_at, school_admin_read_at";

fn from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<TeacherSuggestion> {
    let handled_at: Option<NaiveDateTime> = r.try_get("handled_at").map_err(map_err)?;
    let platform_admin_read_at: Option<NaiveDateTime> =
        r.try_get("platform_admin_read_at").map_err(map_err)?;
    let school_admin_read_at: Option<NaiveDateTime> =
        r.try_get("school_admin_read_at").map_err(map_err)?;
    Ok(TeacherSuggestion {
        id: r.try_get("id").map_err(map_err)?,
        teacher_id: r.try_get("teacher_id").map_err(map_err)?,
        teacher_name: r.try_get("teacher_name").map_err(map_err)?,
        category: r.try_get("category").map_err(map_err)?,
        content: r.try_get("content").map_err(map_err)?,
        status: r.try_get("status").map_err(map_err)?,
        created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
        updated_at: to_utc(r.try_get("updated_at").map_err(map_err)?),
        handled_at: handled_at.map(to_utc),
        school_id: r.try_get("school_id").map_err(map_err)?,
        recipient_scope: r.try_get("recipient_scope").map_err(map_err)?,
        platform_admin_read_at: platform_admin_read_at.map(to_utc),
        school_admin_read_at: school_admin_read_at.map(to_utc),
    })
}

#[async_trait]
impl SuggestionRepository for MySqlSuggestionRepository {
    async fn insert(&self, s: &TeacherSuggestion) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO teacher_suggestion
              (id, teacher_id, teacher_name, category, content, status, created_at,
               updated_at, handled_at, school_id, recipient_scope,
               platform_admin_read_at, school_admin_read_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL)",
        )
        .bind(&s.id)
        .bind(&s.teacher_id)
        .bind(&s.teacher_name)
        .bind(&s.category)
        .bind(&s.content)
        .bind(&s.status)
        .bind(s.created_at.naive_utc())
        .bind(s.updated_at.naive_utc())
        .bind(s.handled_at.map(|d| d.naive_utc()))
        .bind(&s.school_id)
        .bind(&s.recipient_scope)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>> {
        let sql = format!(
            "SELECT {COLS} FROM teacher_suggestion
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
        rows.into_iter().map(from_row).collect()
    }

    async fn list_all(
        &self,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>> {
        let sql = if status.is_some() {
            format!(
                "SELECT {COLS} FROM teacher_suggestion
                 WHERE status = ?
                 ORDER BY CASE status WHEN 'PENDING' THEN 0 ELSE 1 END,
                          created_at DESC, id DESC
                 LIMIT ?"
            )
        } else {
            format!(
                "SELECT {COLS} FROM teacher_suggestion
                 ORDER BY CASE status WHEN 'PENDING' THEN 0 ELSE 1 END,
                          created_at DESC, id DESC
                 LIMIT ?"
            )
        };
        let mut query = sqlx::query(&sql);
        if let Some(s) = status {
            query = query.bind(s);
        }
        let rows = query
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn list_for_platform_admin(
        &self,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>> {
        let sql = if status.is_some() {
            format!(
                "SELECT {COLS} FROM teacher_suggestion
                 WHERE recipient_scope = ? AND status = ?
                 ORDER BY CASE status WHEN 'PENDING' THEN 0 ELSE 1 END,
                          created_at DESC, id DESC LIMIT ?"
            )
        } else {
            format!(
                "SELECT {COLS} FROM teacher_suggestion
                 WHERE recipient_scope = ?
                 ORDER BY CASE status WHEN 'PENDING' THEN 0 ELSE 1 END,
                          created_at DESC, id DESC LIMIT ?"
            )
        };
        let mut q = sqlx::query(&sql).bind(RECIPIENT_PLATFORM_ADMIN);
        if let Some(status) = status {
            q = q.bind(status);
        }
        let rows = q.bind(limit).fetch_all(&self.pool).await.map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn mark_platform_admin_read(&self, now: DateTime<Utc>) -> DomainResult<u64> {
        let result = sqlx::query(
            "UPDATE teacher_suggestion
             SET platform_admin_read_at = ?
             WHERE recipient_scope = ? AND status = 'PENDING'
               AND platform_admin_read_at IS NULL",
        )
        .bind(now.naive_utc())
        .bind(RECIPIENT_PLATFORM_ADMIN)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(result.rows_affected())
    }

    async fn count_unread_for_platform_admin(&self) -> DomainResult<i64> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM teacher_suggestion
             WHERE recipient_scope = ? AND status = 'PENDING'
               AND platform_admin_read_at IS NULL",
        )
        .bind(RECIPIENT_PLATFORM_ADMIN)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        row.try_get("n").map_err(map_err)
    }

    async fn find(&self, id: &str) -> DomainResult<Option<TeacherSuggestion>> {
        let sql = format!("SELECT {COLS} FROM teacher_suggestion WHERE id = ?");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(from_row).transpose()
    }

    async fn update_status(
        &self,
        id: &str,
        status: &str,
        handled_at: Option<DateTime<Utc>>,
        updated_at: DateTime<Utc>,
    ) -> DomainResult<bool> {
        let result = sqlx::query(
            "UPDATE teacher_suggestion
             SET status = ?, handled_at = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(status)
        .bind(handled_at.map(|d| d.naive_utc()))
        .bind(updated_at.naive_utc())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(result.rows_affected() > 0)
    }

    async fn count_by_teacher_status(&self, teacher_id: &str, status: &str) -> DomainResult<i64> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM teacher_suggestion
             WHERE teacher_id = ? AND status = ?",
        )
        .bind(teacher_id)
        .bind(status)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        row.try_get("n").map_err(map_err)
    }

    async fn count_by_status(&self, status: &str) -> DomainResult<i64> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM teacher_suggestion WHERE status = ?")
            .bind(status)
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;
        row.try_get("n").map_err(map_err)
    }

    async fn list_in_school(
        &self,
        school_id: &str,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>> {
        self.list_for_school_admin(school_id, status, limit).await
    }

    async fn count_pending_in_school(&self, school_id: &str) -> DomainResult<i64> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM teacher_suggestion
             WHERE school_id = ? AND recipient_scope = ? AND status = 'PENDING'",
        )
        .bind(school_id)
        .bind(RECIPIENT_SCHOOL_ADMIN)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        row.try_get("n").map_err(map_err)
    }

    async fn list_for_school_admin(
        &self,
        school_id: &str,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>> {
        let sql = if status.is_some() {
            format!(
                "SELECT {COLS} FROM teacher_suggestion
                 WHERE school_id = ? AND recipient_scope = ? AND status = ?
                 ORDER BY CASE status WHEN 'PENDING' THEN 0 ELSE 1 END,
                          created_at DESC, id DESC LIMIT ?"
            )
        } else {
            format!(
                "SELECT {COLS} FROM teacher_suggestion
                 WHERE school_id = ? AND recipient_scope = ?
                 ORDER BY CASE status WHEN 'PENDING' THEN 0 ELSE 1 END,
                          created_at DESC, id DESC LIMIT ?"
            )
        };
        let mut q = sqlx::query(&sql)
            .bind(school_id)
            .bind(RECIPIENT_SCHOOL_ADMIN);
        if let Some(status) = status {
            q = q.bind(status);
        }
        let rows = q.bind(limit).fetch_all(&self.pool).await.map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn mark_school_admin_read(
        &self,
        school_id: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<u64> {
        let result = sqlx::query(
            "UPDATE teacher_suggestion
             SET school_admin_read_at = ?
             WHERE school_id = ? AND recipient_scope = ? AND status = 'PENDING'
               AND school_admin_read_at IS NULL",
        )
        .bind(now.naive_utc())
        .bind(school_id)
        .bind(RECIPIENT_SCHOOL_ADMIN)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(result.rows_affected())
    }

    async fn count_unread_in_school(&self, school_id: &str) -> DomainResult<i64> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM teacher_suggestion
             WHERE school_id = ? AND recipient_scope = ? AND status = 'PENDING'
               AND school_admin_read_at IS NULL",
        )
        .bind(school_id)
        .bind(RECIPIENT_SCHOOL_ADMIN)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        row.try_get("n").map_err(map_err)
    }

    async fn clear_read_for_status(&self, id: &str) -> DomainResult<()> {
        sqlx::query(
            "UPDATE teacher_suggestion
             SET platform_admin_read_at = NULL, school_admin_read_at = NULL
             WHERE id = ?",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }
}

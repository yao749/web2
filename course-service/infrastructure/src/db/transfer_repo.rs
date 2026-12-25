//! 课程转让 MySQL 仓储。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::repository::TransferRepository;
use domain::transfer::{CourseTransfer, TransferStatus};
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}
fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

pub struct MySqlTransferRepository {
    pool: MySqlPool,
}

impl MySqlTransferRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const COLS: &str = "id, course_id, course_title, from_teacher, from_name, to_teacher, to_name,
                    status, note, review_note, reviewed_by, reviewed_at, created_at";

fn from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<CourseTransfer> {
    let status: String = r.try_get("status").map_err(map_err)?;
    Ok(CourseTransfer {
        id: r.try_get("id").map_err(map_err)?,
        course_id: r.try_get("course_id").map_err(map_err)?,
        course_title: r.try_get("course_title").map_err(map_err)?,
        from_teacher: r.try_get("from_teacher").map_err(map_err)?,
        from_name: r.try_get("from_name").map_err(map_err)?,
        to_teacher: r.try_get("to_teacher").map_err(map_err)?,
        to_name: r.try_get("to_name").map_err(map_err)?,
        status: TransferStatus::parse(&status)?,
        note: r.try_get("note").map_err(map_err)?,
        review_note: r.try_get("review_note").map_err(map_err)?,
        reviewed_by: r.try_get("reviewed_by").map_err(map_err)?,
        reviewed_at: r
            .try_get::<Option<NaiveDateTime>, _>("reviewed_at")
            .map_err(map_err)?
            .map(to_utc),
        created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
    })
}

#[async_trait]
impl TransferRepository for MySqlTransferRepository {
    async fn insert(&self, t: &CourseTransfer) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO course_transfer
               (id, course_id, course_title, from_teacher, from_name, to_teacher, to_name,
                status, note, review_note, reviewed_by, reviewed_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&t.id)
        .bind(&t.course_id)
        .bind(&t.course_title)
        .bind(&t.from_teacher)
        .bind(&t.from_name)
        .bind(&t.to_teacher)
        .bind(&t.to_name)
        .bind(t.status.as_str())
        .bind(&t.note)
        .bind(&t.review_note)
        .bind(&t.reviewed_by)
        .bind(t.reviewed_at.map(|x| x.naive_utc()))
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn find(&self, id: &str) -> DomainResult<Option<CourseTransfer>> {
        let sql = format!("SELECT {COLS} FROM course_transfer WHERE id = ?");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(from_row).transpose()
    }

    async fn pending_for_course(&self, course_id: &str) -> DomainResult<bool> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM course_transfer WHERE course_id = ? AND status = 'PENDING'",
        )
        .bind(course_id)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(n > 0)
    }

    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<CourseTransfer>> {
        let sql = format!(
            "SELECT {COLS} FROM course_transfer
              WHERE from_teacher = ? OR to_teacher = ?
              ORDER BY created_at DESC LIMIT ?"
        );
        let rows = sqlx::query(&sql)
            .bind(teacher_id)
            .bind(teacher_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn list_by_status(
        &self,
        status: Option<TransferStatus>,
        limit: i64,
    ) -> DomainResult<Vec<CourseTransfer>> {
        let rows = match status {
            Some(s) => {
                let sql = format!(
                    "SELECT {COLS} FROM course_transfer WHERE status = ?
                      ORDER BY created_at DESC LIMIT ?"
                );
                sqlx::query(&sql)
                    .bind(s.as_str())
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(map_err)?
            }
            None => {
                let sql =
                    format!("SELECT {COLS} FROM course_transfer ORDER BY created_at DESC LIMIT ?");
                sqlx::query(&sql)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(map_err)?
            }
        };
        rows.into_iter().map(from_row).collect()
    }

    async fn list_by_school(
        &self,
        school_id: &str,
        status: Option<TransferStatus>,
        limit: i64,
    ) -> DomainResult<Vec<CourseTransfer>> {
        let cols = COLS
            .split(',')
            .map(|column| format!("ct.{}", column.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {cols} FROM course_transfer ct
              JOIN user_school_member fm
                ON fm.user_id = ct.from_teacher AND fm.school_id = ? AND fm.status = 'active'
              JOIN school_member_role fr
                ON fr.school_id = fm.school_id AND fr.user_id = fm.user_id
               AND fr.role_key = 'teacher' AND fr.status = 'active'
              JOIN user_school_member tm
                ON tm.user_id = ct.to_teacher AND tm.school_id = fm.school_id AND tm.status = 'active'
              JOIN school_member_role tr
                ON tr.school_id = tm.school_id AND tr.user_id = tm.user_id
               AND tr.role_key = 'teacher' AND tr.status = 'active'
              WHERE (? IS NULL OR ct.status = ?)
              ORDER BY ct.created_at DESC LIMIT ?"
        );
        let rows = sqlx::query(&sql)
            .bind(school_id)
            .bind(status.map(|s| s.as_str().to_string()))
            .bind(status.map(|s| s.as_str().to_string()))
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn set_status(
        &self,
        id: &str,
        status: TransferStatus,
        reviewer: &str,
        note: &str,
    ) -> DomainResult<()> {
        sqlx::query(
            "UPDATE course_transfer
                SET status = ?, review_note = ?, reviewed_by = ?, reviewed_at = NOW()
              WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(note)
        .bind(reviewer)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn approve_and_transfer(
        &self,
        transfer_id: &str,
        expected_from: &str,
        to_teacher: &str,
        reviewer: &str,
        note: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let transfer = sqlx::query_as::<_, (String, String, String)>(
            "SELECT course_id, from_teacher, status FROM course_transfer WHERE id = ? FOR UPDATE",
        )
        .bind(transfer_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?
        .ok_or(DomainError::NotFound)?;
        if transfer.1 != expected_from || transfer.2 != "PENDING" {
            return Err(DomainError::conflict("转让申请或课程归属已变化"));
        }
        let owner = sqlx::query_scalar::<_, String>(
            "SELECT teacher_id FROM course WHERE course_id = ? FOR UPDATE",
        )
        .bind(&transfer.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?
        .ok_or_else(|| DomainError::conflict("课程已不存在，无法转让"))?;
        if owner != expected_from {
            return Err(DomainError::conflict("课程归属已变化，请重新发起转让"));
        }
        let changed =
            sqlx::query("UPDATE course SET teacher_id = ? WHERE course_id = ? AND teacher_id = ?")
                .bind(to_teacher)
                .bind(&transfer.0)
                .bind(expected_from)
                .execute(&mut *tx)
                .await
                .map_err(map_err)?
                .rows_affected();
        if changed != 1 {
            return Err(DomainError::conflict("课程归属并发变化，未批准转让"));
        }
        let changed = sqlx::query(
            "UPDATE course_transfer SET status = 'APPROVED', review_note = ?, reviewed_by = ?, reviewed_at = NOW() WHERE id = ? AND status = 'PENDING'",
        )
        .bind(note)
        .bind(reviewer)
        .bind(transfer_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?
        .rows_affected();
        if changed != 1 {
            return Err(DomainError::conflict("转让申请已被其他管理员处理"));
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }
}

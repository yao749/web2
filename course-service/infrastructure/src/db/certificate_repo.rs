//! 教师证书库 MySQL 仓储。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::certificate::TeacherCertificate;
use domain::error::{DomainError, DomainResult};
use domain::repository::CertificateRepository;
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

pub struct MySqlCertificateRepository {
    pool: MySqlPool,
}

impl MySqlCertificateRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const COLS: &str = "id, teacher_id, title, category, original_name, stored_path, size,
                    created_at, updated_at";

fn from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<TeacherCertificate> {
    Ok(TeacherCertificate {
        id: r.try_get("id").map_err(map_err)?,
        teacher_id: r.try_get("teacher_id").map_err(map_err)?,
        title: r.try_get("title").map_err(map_err)?,
        category: r.try_get("category").map_err(map_err)?,
        original_name: r.try_get("original_name").map_err(map_err)?,
        stored_path: r.try_get("stored_path").map_err(map_err)?,
        size: r.try_get("size").map_err(map_err)?,
        created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
        updated_at: to_utc(r.try_get("updated_at").map_err(map_err)?),
    })
}

#[async_trait]
impl CertificateRepository for MySqlCertificateRepository {
    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<TeacherCertificate>> {
        let sql = format!(
            "SELECT {COLS} FROM teacher_certificate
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

    async fn find(&self, id: &str, teacher_id: &str) -> DomainResult<Option<TeacherCertificate>> {
        let sql = format!("SELECT {COLS} FROM teacher_certificate WHERE id = ? AND teacher_id = ?");
        let row = sqlx::query(&sql)
            .bind(id)
            .bind(teacher_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(from_row).transpose()
    }

    async fn insert(&self, cert: &TeacherCertificate) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO teacher_certificate
               (id, teacher_id, title, category, original_name, stored_path, size,
                created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&cert.id)
        .bind(&cert.teacher_id)
        .bind(&cert.title)
        .bind(&cert.category)
        .bind(&cert.original_name)
        .bind(&cert.stored_path)
        .bind(cert.size)
        .bind(cert.created_at.naive_utc())
        .bind(cert.updated_at.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update_meta(
        &self,
        id: &str,
        teacher_id: &str,
        title: &str,
        category: &str,
        updated_at: DateTime<Utc>,
    ) -> DomainResult<bool> {
        let result = sqlx::query(
            "UPDATE teacher_certificate
             SET title = ?, category = ?, updated_at = ?
             WHERE id = ? AND teacher_id = ?",
        )
        .bind(title)
        .bind(category)
        .bind(updated_at.naive_utc())
        .bind(id)
        .bind(teacher_id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(result.rows_affected() > 0)
    }

    async fn delete(&self, id: &str, teacher_id: &str) -> DomainResult<bool> {
        let result = sqlx::query("DELETE FROM teacher_certificate WHERE id = ? AND teacher_id = ?")
            .bind(id)
            .bind(teacher_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(result.rows_affected() > 0)
    }
}

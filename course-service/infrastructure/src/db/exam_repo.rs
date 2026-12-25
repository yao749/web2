use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::exam::{Exam, ExamStatus};
use domain::repository::ExamRepository;
use sqlx::{MySqlPool, Row};

pub struct MySqlExamRepository {
    pool: MySqlPool,
}

impl MySqlExamRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn to_utc(raw: Option<NaiveDateTime>) -> Option<DateTime<Utc>> {
    raw.map(|d| DateTime::<Utc>::from_naive_utc_and_offset(d, Utc))
}

fn row_to_exam(row: sqlx::mysql::MySqlRow) -> DomainResult<Exam> {
    Ok(Exam {
        id: row.try_get("exam_id").map_err(map_err)?,
        course_id: row.try_get("course_id").map_err(map_err)?,
        title: row.try_get("title").map_err(map_err)?,
        duration_min: row.try_get::<u32, _>("duration_min").map_err(map_err)?,
        status: ExamStatus::parse(
            row.try_get::<String, _>("status")
                .map_err(map_err)?
                .as_str(),
        ),
        doc_json: row.try_get("doc_json").map_err(map_err)?,
        paper_file_id: row.try_get("paper_file_id").map_err(map_err)?,
        created_at: to_utc(row.try_get("created_at").map_err(map_err)?).unwrap_or_else(Utc::now),
        updated_at: to_utc(row.try_get("updated_at").map_err(map_err)?),
    })
}

const COLS: &str = "exam_id, course_id, title, duration_min, status, doc_json, paper_file_id, created_at, updated_at";

#[async_trait]
impl ExamRepository for MySqlExamRepository {
    async fn insert(&self, e: &Exam) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO course_exam (exam_id, course_id, title, duration_min, status, doc_json, paper_file_id)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&e.id)
        .bind(&e.course_id)
        .bind(&e.title)
        .bind(e.duration_min)
        .bind(e.status.as_str())
        .bind(&e.doc_json)
        .bind(&e.paper_file_id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update(&self, e: &Exam) -> DomainResult<()> {
        sqlx::query(
            "UPDATE course_exam SET title=?, duration_min=?, status=?, doc_json=?, paper_file_id=? WHERE exam_id=?",
        )
        .bind(&e.title)
        .bind(e.duration_min)
        .bind(e.status.as_str())
        .bind(&e.doc_json)
        .bind(&e.paper_file_id)
        .bind(&e.id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn find(&self, id: &str) -> DomainResult<Option<Exam>> {
        let row = sqlx::query(&format!("SELECT {COLS} FROM course_exam WHERE exam_id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        match row {
            Some(r) => Ok(Some(row_to_exam(r)?)),
            None => Ok(None),
        }
    }

    async fn list_by_course(&self, course_id: &str) -> DomainResult<Vec<Exam>> {
        let rows = sqlx::query(&format!(
            "SELECT {COLS} FROM course_exam WHERE course_id = ? ORDER BY created_at DESC"
        ))
        .bind(course_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.into_iter().map(row_to_exam).collect()
    }

    async fn delete(&self, id: &str) -> DomainResult<()> {
        sqlx::query("DELETE FROM course_exam WHERE exam_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }
}

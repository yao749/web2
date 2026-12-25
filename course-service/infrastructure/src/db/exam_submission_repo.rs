use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::exam::ExamSubmission;
use domain::repository::ExamSubmissionRepository;
use sqlx::{MySqlPool, Row};

pub struct MySqlExamSubmissionRepository {
    pool: MySqlPool,
}

impl MySqlExamSubmissionRepository {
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

fn row_to_sub(row: sqlx::mysql::MySqlRow) -> DomainResult<ExamSubmission> {
    Ok(ExamSubmission {
        id: row.try_get("submission_id").map_err(map_err)?,
        exam_id: row.try_get("exam_id").map_err(map_err)?,
        student_key: row.try_get("student_key").map_err(map_err)?,
        student_name: row.try_get("student_name").map_err(map_err)?,
        started_at: to_utc(row.try_get("started_at").map_err(map_err)?).unwrap_or_else(Utc::now),
        submitted_at: to_utc(row.try_get("submitted_at").map_err(map_err)?),
        answers_json: row.try_get("answers_json").map_err(map_err)?,
        draft_answers_json: row
            .try_get::<Option<String>, _>("draft_answers_json")
            .map_err(map_err)?
            .unwrap_or_else(|| "[]".to_string()),
        draft_saved_at: to_utc(row.try_get("draft_saved_at").map_err(map_err)?),
        draft_version: row.try_get("draft_version").map_err(map_err)?,
        score: row.try_get("score").map_err(map_err)?,
        total: row.try_get("total").map_err(map_err)?,
        late: row.try_get::<i8, _>("late").map_err(map_err)? != 0,
        auto_submitted: row.try_get::<i8, _>("auto_submitted").map_err(map_err)? != 0,
    })
}

const COLS: &str = "submission_id, exam_id, student_key, student_name, started_at, submitted_at, answers_json, draft_answers_json, draft_saved_at, draft_version, score, total, late, auto_submitted";

#[async_trait]
impl ExamSubmissionRepository for MySqlExamSubmissionRepository {
    async fn insert(&self, s: &ExamSubmission) -> DomainResult<()> {
        let result = sqlx::query(
            "INSERT INTO course_exam_submission
               (submission_id, exam_id, student_key, student_name, started_at, submitted_at, answers_json,
                draft_answers_json, draft_saved_at, draft_version, score, total, late, auto_submitted)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&s.id)
        .bind(&s.exam_id)
        .bind(&s.student_key)
        .bind(&s.student_name)
        .bind(s.started_at.naive_utc())
        .bind(s.submitted_at.map(|d| d.naive_utc()))
        .bind(&s.answers_json)
        .bind(&s.draft_answers_json)
        .bind(s.draft_saved_at.map(|d| d.naive_utc()))
        .bind(s.draft_version)
        .bind(s.score)
        .bind(s.total)
        .bind(s.late as i8)
        .bind(s.auto_submitted as i8)
        .execute(&self.pool)
        .await;
        match result {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(db))
                if db.is_unique_violation() && db.message().contains("uk_csub_exam_student") =>
            {
                Err(DomainError::conflict("该学生已创建本场考试答卷"))
            }
            Err(e) => Err(map_err(e)),
        }
    }

    async fn find(&self, id: &str) -> DomainResult<Option<ExamSubmission>> {
        let row = sqlx::query(&format!(
            "SELECT {COLS} FROM course_exam_submission WHERE submission_id = ?"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        match row {
            Some(r) => Ok(Some(row_to_sub(r)?)),
            None => Ok(None),
        }
    }

    async fn find_by_exam_student(
        &self,
        exam_id: &str,
        student_key: &str,
    ) -> DomainResult<Option<ExamSubmission>> {
        let row = sqlx::query(&format!(
            "SELECT {COLS} FROM course_exam_submission WHERE exam_id = ? AND student_key = ?"
        ))
        .bind(exam_id)
        .bind(student_key)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        match row {
            Some(r) => Ok(Some(row_to_sub(r)?)),
            None => Ok(None),
        }
    }

    async fn find_by_exams_student(
        &self,
        exam_ids: &[String],
        student_key: &str,
    ) -> DomainResult<std::collections::HashMap<String, ExamSubmission>> {
        if exam_ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        const CHUNK_SIZE: usize = 500;
        let mut submissions = std::collections::HashMap::new();
        for chunk in exam_ids.chunks(CHUNK_SIZE) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT {COLS} FROM course_exam_submission WHERE student_key = ? AND exam_id IN ({placeholders})"
            );
            let mut query = sqlx::query(&sql).bind(student_key);
            for exam_id in chunk {
                query = query.bind(exam_id);
            }
            let rows = query.fetch_all(&self.pool).await.map_err(map_err)?;
            for row in rows {
                let submission = row_to_sub(row)?;
                submissions.insert(submission.exam_id.clone(), submission);
            }
        }
        Ok(submissions)
    }

    async fn update_submit(&self, s: &ExamSubmission) -> DomainResult<bool> {
        let r = sqlx::query(
            "UPDATE course_exam_submission
                SET submitted_at=?, answers_json=?, score=?, total=?, late=?, auto_submitted=?,
                    draft_answers_json=NULL, draft_saved_at=NULL
              WHERE submission_id=? AND submitted_at IS NULL",
        )
        .bind(s.submitted_at.map(|d| d.naive_utc()))
        .bind(&s.answers_json)
        .bind(s.score)
        .bind(s.total)
        .bind(s.late as i8)
        .bind(s.auto_submitted as i8)
        .bind(&s.id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(r.rows_affected() == 1)
    }

    async fn replace_question_results(
        &self,
        submission_id: &str,
        exam_id: &str,
        student_key: &str,
        rows: &[domain::exam::ExamQuestionResult],
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        sqlx::query("DELETE FROM exam_question_result WHERE submission_id = ?")
            .bind(submission_id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        for r in rows {
            sqlx::query(
                "INSERT INTO exam_question_result
                   (submission_id, exam_id, student_key, question_id, q_type, answer, correct)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(submission_id)
            .bind(exam_id)
            .bind(student_key)
            .bind(&r.question_id)
            .bind(&r.q_type)
            .bind(&r.answer)
            .bind(r.correct as i8)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn save_draft(&self, s: &ExamSubmission, expected_version: i64) -> DomainResult<bool> {
        let r = sqlx::query(
            "UPDATE course_exam_submission
                SET draft_answers_json=?, draft_saved_at=?, draft_version=draft_version+1
              WHERE submission_id=? AND submitted_at IS NULL AND draft_version=?",
        )
        .bind(&s.draft_answers_json)
        .bind(s.draft_saved_at.map(|d| d.naive_utc()))
        .bind(&s.id)
        .bind(expected_version)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(r.rows_affected() == 1)
    }

    async fn list_expired_drafts(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> DomainResult<Vec<ExamSubmission>> {
        let rows = sqlx::query(
            "SELECT s.submission_id, s.exam_id, s.student_key, s.student_name, s.started_at,
                    s.submitted_at, s.answers_json, s.draft_answers_json, s.draft_saved_at,
                    s.draft_version, s.score, s.total, s.late, s.auto_submitted
               FROM course_exam_submission s
               JOIN course_exam e ON e.exam_id = s.exam_id
              WHERE s.submitted_at IS NULL
                AND s.draft_saved_at IS NOT NULL
                AND s.draft_answers_json IS NOT NULL
                AND s.draft_answers_json <> '[]'
                AND DATE_ADD(s.started_at, INTERVAL e.duration_min MINUTE) <= ?
              ORDER BY s.started_at ASC
              LIMIT ?",
        )
        .bind(now.naive_utc())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.into_iter().map(row_to_sub).collect()
    }

    async fn list_by_exam(&self, exam_id: &str) -> DomainResult<Vec<ExamSubmission>> {
        let rows = sqlx::query(&format!(
            "SELECT {COLS} FROM course_exam_submission WHERE exam_id = ? ORDER BY score DESC, submitted_at ASC"
        ))
        .bind(exam_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.into_iter().map(row_to_sub).collect()
    }

    async fn count_submitted_by_exams(
        &self,
        exam_ids: &[String],
    ) -> DomainResult<std::collections::HashMap<String, i64>> {
        if exam_ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }

        let placeholders = std::iter::repeat_n("?", exam_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT exam_id, COUNT(*) AS submitted_count \
             FROM course_exam_submission \
             WHERE submitted_at IS NOT NULL AND exam_id IN ({placeholders}) \
             GROUP BY exam_id"
        );
        let mut query = sqlx::query(&sql);
        for exam_id in exam_ids {
            query = query.bind(exam_id);
        }
        let rows = query.fetch_all(&self.pool).await.map_err(map_err)?;
        let mut counts = std::collections::HashMap::with_capacity(rows.len());
        for row in rows {
            counts.insert(
                row.try_get("exam_id").map_err(map_err)?,
                row.try_get("submitted_count").map_err(map_err)?,
            );
        }
        Ok(counts)
    }

    async fn delete_by_exam(&self, exam_id: &str) -> DomainResult<u64> {
        let r = sqlx::query("DELETE FROM course_exam_submission WHERE exam_id = ?")
            .bind(exam_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(r.rows_affected())
    }
}

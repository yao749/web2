use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::repository::WrongQuestionRepository;
use domain::wrong_question::{NewWrongQuestion, WrongQuestion};
use sqlx::{MySqlPool, Row};

pub struct MySqlWrongQuestionRepository {
    pool: MySqlPool,
}

impl MySqlWrongQuestionRepository {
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

fn row_to_question(row: sqlx::mysql::MySqlRow) -> DomainResult<WrongQuestion> {
    Ok(WrongQuestion {
        id: row.try_get("id").map_err(map_err)?,
        student_key: row.try_get("student_key").map_err(map_err)?,
        student_name: row.try_get("student_name").map_err(map_err)?,
        course_id: row.try_get("course_id").map_err(map_err)?,
        source: row.try_get("source").map_err(map_err)?,
        source_id: row.try_get("source_id").map_err(map_err)?,
        question_id: row.try_get("question_id").map_err(map_err)?,
        q_type: row.try_get("q_type").map_err(map_err)?,
        stem: row.try_get("stem").map_err(map_err)?,
        options_json: row.try_get("options_json").map_err(map_err)?,
        correct_answer: row.try_get("correct_answer").map_err(map_err)?,
        explanation: row.try_get("explanation").map_err(map_err)?,
        my_answer: row.try_get("my_answer").map_err(map_err)?,
        status: row.try_get("status").map_err(map_err)?,
        created_at: to_utc(row.try_get("created_at").map_err(map_err)?).unwrap_or_else(Utc::now),
    })
}

const COLS: &str =
    "id, student_key, student_name, course_id, source, source_id, question_id, q_type, \
                    stem, options_json, correct_answer, explanation, my_answer, status, created_at";

#[async_trait]
impl WrongQuestionRepository for MySqlWrongQuestionRepository {
    async fn upsert_auto(&self, rows: &[NewWrongQuestion]) -> DomainResult<u64> {
        if rows.is_empty() {
            return Ok(0);
        }
        // 一批一条多值 INSERT；唯一键 uk_wq_source 保证重复（重试/并发交卷）不会多出一行。
        // 学生移除后 status 保持 removed，不复活；只刷新快照与最近作答。
        const CHUNK: usize = 200;
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let mut affected = 0u64;
        for chunk in rows.chunks(CHUNK) {
            let placeholders = vec!["(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"; chunk.len()].join(", ");
            let sql = format!(
                "INSERT INTO wrong_question
                   (student_key, student_name, course_id, source, source_id, question_id, q_type,
                    stem, options_json, correct_answer, explanation, my_answer)
                 VALUES {placeholders}
                 ON DUPLICATE KEY UPDATE
                   student_name = IF(VALUES(student_name) = '', student_name, VALUES(student_name)),
                   course_id = COALESCE(VALUES(course_id), course_id),
                   stem = VALUES(stem),
                   options_json = VALUES(options_json),
                   correct_answer = VALUES(correct_answer),
                   explanation = COALESCE(VALUES(explanation), explanation),
                   my_answer = VALUES(my_answer)"
            );
            let mut q = sqlx::query(&sql);
            for r in chunk {
                q = q
                    .bind(&r.student_key)
                    .bind(&r.student_name)
                    .bind(r.course_id.as_deref())
                    .bind(&r.source)
                    .bind(&r.source_id)
                    .bind(&r.question_id)
                    .bind(&r.q_type)
                    .bind(&r.stem)
                    .bind(r.options_json.as_deref())
                    .bind(&r.correct_answer)
                    .bind(r.explanation.as_deref())
                    .bind(&r.my_answer);
            }
            let res = q.execute(&mut *tx).await.map_err(map_err)?;
            affected += res.rows_affected();
        }
        tx.commit().await.map_err(map_err)?;
        Ok(affected)
    }

    async fn list_active(
        &self,
        student_key: &str,
        course_id: Option<&str>,
    ) -> DomainResult<Vec<WrongQuestion>> {
        let rows = match course_id {
            Some(cid) => sqlx::query(&format!(
                "SELECT {COLS} FROM wrong_question
                  WHERE student_key = ? AND status = 'active' AND course_id = ?
                  ORDER BY created_at DESC, id DESC"
            ))
            .bind(student_key)
            .bind(cid)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?,
            None => sqlx::query(&format!(
                "SELECT {COLS} FROM wrong_question
                  WHERE student_key = ? AND status = 'active'
                  ORDER BY created_at DESC, id DESC"
            ))
            .bind(student_key)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?,
        };
        rows.into_iter().map(row_to_question).collect()
    }

    async fn insert_manual(&self, row: &NewWrongQuestion) -> DomainResult<i64> {
        let res = sqlx::query(
            "INSERT INTO wrong_question
               (student_key, student_name, course_id, source, source_id, question_id, q_type,
                stem, options_json, correct_answer, explanation, my_answer)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&row.student_key)
        .bind(&row.student_name)
        .bind(row.course_id.as_deref())
        .bind(&row.source)
        .bind(&row.source_id)
        .bind(&row.question_id)
        .bind(&row.q_type)
        .bind(&row.stem)
        .bind(row.options_json.as_deref())
        .bind(&row.correct_answer)
        .bind(row.explanation.as_deref())
        .bind(&row.my_answer)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(res.last_insert_id() as i64)
    }

    async fn mark_removed(&self, student_key: &str, id: i64) -> DomainResult<bool> {
        let res = sqlx::query(
            "UPDATE wrong_question SET status = 'removed'
              WHERE id = ? AND student_key = ? AND status = 'active'",
        )
        .bind(id)
        .bind(student_key)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(res.rows_affected() == 1)
    }
}

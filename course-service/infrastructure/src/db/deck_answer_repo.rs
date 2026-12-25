use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::deck::{DeckAnswer, DeckAnswerAggregate};
use domain::error::{DomainError, DomainResult};
use domain::repository::DeckAnswerRepository;
use sqlx::{MySqlPool, Row};

pub struct MySqlDeckAnswerRepository {
    pool: MySqlPool,
}

impl MySqlDeckAnswerRepository {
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

#[async_trait]
impl DeckAnswerRepository for MySqlDeckAnswerRepository {
    async fn upsert(&self, rows: &[DeckAnswer]) -> DomainResult<()> {
        if rows.is_empty() {
            return Ok(());
        }
        // 一条多值 INSERT 写一批：一节课 20 道题原本是 20 次往返，
        // 5000 人下课同时提交就是 10 万次往返，池子瞬间被占满。这里压成 1 次。
        const CHUNK: usize = 200;
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        for chunk in rows.chunks(CHUNK) {
            let placeholders = vec!["(?, ?, ?, ?, ?, ?, ?, ?)"; chunk.len()].join(", ");
            let sql = format!(
                "INSERT INTO deck_answer
                   (material_id, course_id, student_key, student_name, question_id, q_type, answer, correct)
                 VALUES {placeholders}
                 ON DUPLICATE KEY UPDATE
                   student_name = VALUES(student_name),
                   q_type = VALUES(q_type),
                   answer = VALUES(answer),
                   correct = VALUES(correct)"
            );
            let mut q = sqlx::query(&sql);
            for r in chunk {
                q = q
                    .bind(&r.material_id)
                    .bind(&r.course_id)
                    .bind(&r.student_key)
                    .bind(&r.student_name)
                    .bind(&r.question_id)
                    .bind(&r.q_type)
                    .bind(&r.answer)
                    .bind(r.correct);
            }
            q.execute(&mut *tx).await.map_err(map_err)?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn insert_if_absent(&self, rows: &[DeckAnswer]) -> DomainResult<()> {
        if rows.is_empty() {
            return Ok(());
        }
        // 用唯一键实现首答原子占位：重复请求不会覆盖先成功保存的答案。
        const CHUNK: usize = 200;
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        for chunk in rows.chunks(CHUNK) {
            let placeholders = vec!["(?, ?, ?, ?, ?, ?, ?, ?)"; chunk.len()].join(", ");
            let sql = format!(
                "INSERT IGNORE INTO deck_answer
                   (material_id, course_id, student_key, student_name, question_id, q_type, answer, correct)
                 VALUES {placeholders}"
            );
            let mut query = sqlx::query(&sql);
            for row in chunk {
                query = query
                    .bind(&row.material_id)
                    .bind(&row.course_id)
                    .bind(&row.student_key)
                    .bind(&row.student_name)
                    .bind(&row.question_id)
                    .bind(&row.q_type)
                    .bind(&row.answer)
                    .bind(row.correct);
            }
            query.execute(&mut *tx).await.map_err(map_err)?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn list_by_material(&self, material_id: &str) -> DomainResult<Vec<DeckAnswer>> {
        let rows = sqlx::query(
            "SELECT material_id, course_id, student_key, student_name, question_id, q_type,
                    answer, correct, updated_at
               FROM deck_answer
              WHERE material_id = ?
              ORDER BY student_key, question_id",
        )
        .bind(material_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(DeckAnswer {
                material_id: row.try_get("material_id").map_err(map_err)?,
                course_id: row.try_get("course_id").map_err(map_err)?,
                student_key: row.try_get("student_key").map_err(map_err)?,
                student_name: row.try_get("student_name").map_err(map_err)?,
                question_id: row.try_get("question_id").map_err(map_err)?,
                q_type: row.try_get("q_type").map_err(map_err)?,
                answer: row.try_get("answer").map_err(map_err)?,
                correct: row.try_get::<i8, _>("correct").map_err(map_err)? != 0,
                updated_at: to_utc(row.try_get("updated_at").map_err(map_err)?),
            });
        }
        Ok(out)
    }

    async fn list_stats_by_materials(
        &self,
        material_ids: &[String],
    ) -> DomainResult<Vec<DeckAnswerAggregate>> {
        if material_ids.is_empty() {
            return Ok(Vec::new());
        }
        // 数据库按课件、学生、题目聚合，避免把每题每人的明细行拉回应用层。
        // 只取聚合需要的列；课件数可能上百，按 500 一批切，避免占位符过多。
        let mut out = Vec::new();
        for chunk in material_ids.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT material_id, student_key, MAX(student_name) AS student_name,
                        question_id, COUNT(*) AS total, CAST(SUM(correct) AS SIGNED) AS correct
                   FROM deck_answer
                  WHERE material_id IN ({placeholders})
                  GROUP BY material_id, student_key, question_id"
            );
            let mut q = sqlx::query(&sql);
            for id in chunk {
                q = q.bind(id);
            }
            let rows = q.fetch_all(&self.pool).await.map_err(map_err)?;
            for row in rows {
                out.push(DeckAnswerAggregate {
                    material_id: row.try_get("material_id").map_err(map_err)?,
                    student_key: row.try_get("student_key").map_err(map_err)?,
                    student_name: row.try_get("student_name").map_err(map_err)?,
                    question_id: row.try_get("question_id").map_err(map_err)?,
                    total: row.try_get("total").map_err(map_err)?,
                    correct: row.try_get("correct").map_err(map_err)?,
                });
            }
        }
        Ok(out)
    }

    async fn list_by_material_student(
        &self,
        material_id: &str,
        student_key: &str,
    ) -> DomainResult<Vec<DeckAnswer>> {
        let rows = sqlx::query(
            "SELECT material_id, course_id, student_key, student_name, question_id, q_type,
                    answer, correct, updated_at
               FROM deck_answer
              WHERE material_id = ? AND student_key = ?
              ORDER BY question_id",
        )
        .bind(material_id)
        .bind(student_key)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(DeckAnswer {
                material_id: row.try_get("material_id").map_err(map_err)?,
                course_id: row.try_get("course_id").map_err(map_err)?,
                student_key: row.try_get("student_key").map_err(map_err)?,
                student_name: row.try_get("student_name").map_err(map_err)?,
                question_id: row.try_get("question_id").map_err(map_err)?,
                q_type: row.try_get("q_type").map_err(map_err)?,
                answer: row.try_get("answer").map_err(map_err)?,
                correct: row.try_get::<i8, _>("correct").map_err(map_err)? != 0,
                updated_at: to_utc(row.try_get("updated_at").map_err(map_err)?),
            });
        }
        Ok(out)
    }

    async fn delete_by_material(&self, material_id: &str) -> DomainResult<u64> {
        let r = sqlx::query("DELETE FROM deck_answer WHERE material_id = ?")
            .bind(material_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(r.rows_affected())
    }
}

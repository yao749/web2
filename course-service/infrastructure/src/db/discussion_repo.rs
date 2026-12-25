use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::course::CourseId;
use domain::discussion::DiscussionMessage;
use domain::error::{DomainError, DomainResult};
use domain::repository::DiscussionRepository;
use sqlx::{MySqlPool, Row};

pub struct MySqlDiscussionRepository {
    pool: MySqlPool,
}

impl MySqlDiscussionRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

#[async_trait]
impl DiscussionRepository for MySqlDiscussionRepository {
    async fn list_by_course(
        &self,
        course: &CourseId,
        limit: i64,
    ) -> DomainResult<Vec<DiscussionMessage>> {
        // 先按时间倒序取最近 N 条，再翻正序，保证长课堂也只回最新一段
        let rows = sqlx::query(
            "SELECT id, course_id, student_key, student_name, body,
                    material_id, question_id, question_text, student_answer, reply_to, is_teacher, created_at
               FROM course_discussion
              WHERE course_id = ?
              ORDER BY id DESC
              LIMIT ?",
        )
        .bind(course.as_str())
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let created: NaiveDateTime = row.try_get("created_at").map_err(map_err)?;
            out.push(DiscussionMessage {
                id: row.try_get("id").map_err(map_err)?,
                course_id: CourseId::new(&row.try_get::<String, _>("course_id").map_err(map_err)?)?,
                student_key: row.try_get("student_key").map_err(map_err)?,
                student_name: row.try_get("student_name").map_err(map_err)?,
                body: row.try_get("body").map_err(map_err)?,
                material_id: row
                    .try_get::<Option<String>, _>("material_id")
                    .map_err(map_err)?,
                question_id: row
                    .try_get::<Option<String>, _>("question_id")
                    .map_err(map_err)?,
                question_text: row
                    .try_get::<Option<String>, _>("question_text")
                    .map_err(map_err)?,
                student_answer: row
                    .try_get::<Option<String>, _>("student_answer")
                    .map_err(map_err)?,
                reply_to: row.try_get::<Option<i64>, _>("reply_to").map_err(map_err)?,
                is_teacher: row.try_get::<i8, _>("is_teacher").map_err(map_err)? != 0,
                created_at: DateTime::<Utc>::from_naive_utc_and_offset(created, Utc),
            });
        }
        out.reverse();
        Ok(out)
    }

    async fn insert(&self, msg: &DiscussionMessage) -> DomainResult<i64> {
        let res = sqlx::query(
            "INSERT INTO course_discussion
                (course_id, student_key, student_name, body,
                 material_id, question_id, question_text, student_answer, reply_to, is_teacher, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(msg.course_id.as_str())
        .bind(&msg.student_key)
        .bind(&msg.student_name)
        .bind(&msg.body)
        .bind(&msg.material_id)
        .bind(&msg.question_id)
        .bind(&msg.question_text)
        .bind(&msg.student_answer)
        .bind(msg.reply_to)
        .bind(if msg.is_teacher { 1i8 } else { 0i8 })
        .bind(msg.created_at.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(res.last_insert_id() as i64)
    }

    async fn like_counts(&self, course: &CourseId) -> DomainResult<Vec<(i64, i64)>> {
        let rows = sqlx::query(
            "SELECT message_id, COUNT(*) AS n FROM course_discussion_like
              WHERE course_id = ?
              GROUP BY message_id",
        )
        .bind(course.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push((
                row.try_get::<i64, _>("message_id").map_err(map_err)?,
                row.try_get::<i64, _>("n").map_err(map_err)?,
            ));
        }
        Ok(out)
    }

    async fn liked_ids(&self, course: &CourseId, student_key: &str) -> DomainResult<Vec<i64>> {
        let rows = sqlx::query(
            "SELECT message_id FROM course_discussion_like
              WHERE course_id = ? AND student_key = ?",
        )
        .bind(course.as_str())
        .bind(student_key)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row.try_get::<i64, _>("message_id").map_err(map_err)?);
        }
        Ok(out)
    }

    async fn set_like(
        &self,
        course: &CourseId,
        message_id: i64,
        student_key: &str,
        liked: bool,
    ) -> DomainResult<i64> {
        if liked {
            // UNIQUE(message_id, student_key) 保证一人一票，重复点击不会叠加
            sqlx::query(
                "INSERT IGNORE INTO course_discussion_like (course_id, message_id, student_key)
                 VALUES (?, ?, ?)",
            )
            .bind(course.as_str())
            .bind(message_id)
            .bind(student_key)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        } else {
            sqlx::query(
                "DELETE FROM course_discussion_like
                  WHERE course_id = ? AND message_id = ? AND student_key = ?",
            )
            .bind(course.as_str())
            .bind(message_id)
            .bind(student_key)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        }
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM course_discussion_like
              WHERE course_id = ? AND message_id = ?",
        )
        .bind(course.as_str())
        .bind(message_id)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        let n: i64 = row.try_get("n").map_err(map_err)?;
        Ok(n)
    }

    async fn exists(&self, course: &CourseId, message_id: i64) -> DomainResult<bool> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM course_discussion
              WHERE course_id = ? AND id = ?",
        )
        .bind(course.as_str())
        .bind(message_id)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        let n: i64 = row.try_get("n").map_err(map_err)?;
        Ok(n > 0)
    }

    async fn delete_message(&self, course: &CourseId, message_id: i64) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        sqlx::query("DELETE FROM course_discussion_like WHERE course_id = ? AND message_id = ?")
            .bind(course.as_str())
            .bind(message_id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        sqlx::query("DELETE FROM course_discussion WHERE course_id = ? AND id = ?")
            .bind(course.as_str())
            .bind(message_id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }
}

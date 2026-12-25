use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::course::{Course, CourseId};
use domain::error::{DomainError, DomainResult};
use domain::repository::CourseRepository;
use domain::user::UserId;
use sqlx::{FromRow, MySqlPool};

pub struct MySqlCourseRepository {
    pool: MySqlPool,
}

impl MySqlCourseRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
struct CourseRow {
    course_id: String,
    teacher_id: String,
    title: String,
    subject: String,
    subtitle: String,
    description: String,
    interactive_url: Option<String>,
    visible: i8,
    discussion_open: i8,
    created_at: NaiveDateTime,
}

impl CourseRow {
    fn into_domain(self) -> DomainResult<Course> {
        Ok(Course {
            id: CourseId::new(&self.course_id)?,
            teacher_id: UserId::new(&self.teacher_id)?,
            title: self.title,
            subject: self.subject,
            subtitle: self.subtitle,
            description: self.description,
            interactive_url: self.interactive_url,
            visible: self.visible != 0,
            discussion_open: self.discussion_open != 0,
            created_at: DateTime::<Utc>::from_naive_utc_and_offset(self.created_at, Utc),
        })
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

const SELECT: &str = "SELECT course_id, teacher_id, title, subject, subtitle, description,
                             interactive_url, visible, discussion_open, created_at FROM course";

#[async_trait]
impl CourseRepository for MySqlCourseRepository {
    async fn list_by_teacher(&self, teacher: &UserId) -> DomainResult<Vec<Course>> {
        let sql = format!("{SELECT} WHERE teacher_id = ? ORDER BY created_at DESC");
        let rows: Vec<CourseRow> = sqlx::query_as(&sql)
            .bind(teacher.as_str())
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(|r| r.into_domain()).collect()
    }

    async fn list_public(&self) -> DomainResult<Vec<Course>> {
        let sql = format!("{SELECT} WHERE visible = 1 ORDER BY created_at ASC");
        let rows: Vec<CourseRow> = sqlx::query_as(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(|r| r.into_domain()).collect()
    }

    async fn find(&self, id: &CourseId) -> DomainResult<Option<Course>> {
        let sql = format!("{SELECT} WHERE course_id = ? LIMIT 1");
        let row: Option<CourseRow> = sqlx::query_as(&sql)
            .bind(id.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(CourseRow::into_domain).transpose()
    }

    async fn insert(&self, c: &Course) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO course (course_id, teacher_id, title, subject, subtitle, description,
                                 interactive_url, visible, discussion_open, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(c.id.as_str())
        .bind(c.teacher_id.as_str())
        .bind(&c.title)
        .bind(&c.subject)
        .bind(&c.subtitle)
        .bind(&c.description)
        .bind(&c.interactive_url)
        .bind(if c.visible { 1i8 } else { 0i8 })
        .bind(if c.discussion_open { 1i8 } else { 0i8 })
        .bind(c.created_at.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update(&self, c: &Course) -> DomainResult<()> {
        sqlx::query(
            "UPDATE course SET title = ?, subject = ?, subtitle = ?, description = ?, interactive_url = ?,
                    visible = ?, discussion_open = ? WHERE course_id = ?",
        )
        .bind(&c.title)
        .bind(&c.subject)
        .bind(&c.subtitle)
        .bind(&c.description)
        .bind(&c.interactive_url)
        .bind(if c.visible { 1i8 } else { 0i8 })
        .bind(if c.discussion_open { 1i8 } else { 0i8 })
        .bind(c.id.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn set_owner(&self, course: &CourseId, teacher: &UserId) -> DomainResult<()> {
        sqlx::query("UPDATE course SET teacher_id = ? WHERE course_id = ?")
            .bind(teacher.as_str())
            .bind(course.as_str())
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn delete(&self, course: &CourseId) -> DomainResult<()> {
        let cid = course.as_str();
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let steps: [&str; 12] = [
            "DELETE FROM course_discussion_like WHERE course_id = ?",
            "DELETE FROM course_discussion WHERE course_id = ?",
            "DELETE FROM deck_answer WHERE course_id = ?",
            "DELETE FROM class_session WHERE course_id = ?",
            "DELETE FROM course_class WHERE course_id = ?",
            "DELETE FROM course_exam_submission WHERE exam_id IN \
             (SELECT exam_id FROM course_exam WHERE course_id = ?)",
            "DELETE FROM course_exam WHERE course_id = ?",
            "DELETE FROM course_student WHERE course_id = ?",
            "DELETE FROM course_material WHERE course_id = ?",
            "DELETE FROM course_lesson WHERE course_id = ?",
            "DELETE FROM course_file WHERE course_id = ?",
            "DELETE FROM course WHERE course_id = ?",
        ];
        for sql in steps {
            sqlx::query(sql)
                .bind(cid)
                .execute(&mut *tx)
                .await
                .map_err(map_err)?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn stats_by_teacher(
        &self,
        teacher: &UserId,
    ) -> DomainResult<std::collections::HashMap<String, domain::course::CourseStat>> {
        use std::collections::HashMap;

        let mut out: HashMap<String, domain::course::CourseStat> = HashMap::new();

        let lessons: Vec<(String, i64)> = sqlx::query_as(
            "SELECT l.course_id, COUNT(*) FROM course_lesson l
             JOIN course c ON c.course_id = l.course_id
             WHERE c.teacher_id = ? AND l.visible = 1
             GROUP BY l.course_id",
        )
        .bind(teacher.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        for (cid, n) in lessons {
            out.entry(cid).or_default().lesson_count = n as i32;
        }

        let students: Vec<(String, i64)> = sqlx::query_as(
            "SELECT course_id, COUNT(DISTINCT student_key) FROM deck_answer
             WHERE course_id IN (SELECT course_id FROM course WHERE teacher_id = ?)
             GROUP BY course_id",
        )
        .bind(teacher.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        for (cid, n) in students {
            out.entry(cid).or_default().student_count = n as i32;
        }

        // 课程挂了多少个教学班（home 卡片展示用）
        let classes: Vec<(String, i64)> = sqlx::query_as(
            "SELECT cc.course_id, COUNT(*) FROM course_class cc
             JOIN course c ON c.course_id = cc.course_id
             JOIN school_class sc ON sc.id = cc.class_id AND sc.status = 'active'
             WHERE c.teacher_id = ?
             GROUP BY cc.course_id",
        )
        .bind(teacher.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        for (cid, n) in classes {
            out.entry(cid).or_default().class_count = n as i32;
        }

        let lives: Vec<(String, NaiveDateTime)> = sqlx::query_as(
            "SELECT s.course_id, MAX(s.started_at) FROM class_session s
             JOIN course c ON c.course_id = s.course_id
             WHERE c.teacher_id = ?
             GROUP BY s.course_id",
        )
        .bind(teacher.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        for (cid, t) in lives {
            out.entry(cid).or_default().last_live_at =
                Some(DateTime::<Utc>::from_naive_utc_and_offset(t, Utc));
        }

        Ok(out)
    }
}

use async_trait::async_trait;
use domain::course::CourseId;
use domain::deck::RosterStudent;
use domain::error::{DomainError, DomainResult};
use domain::repository::RosterRepository;
use sqlx::{MySqlPool, Row};

pub struct MySqlRosterRepository {
    pool: MySqlPool,
}

impl MySqlRosterRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

#[async_trait]
impl RosterRepository for MySqlRosterRepository {
    /// 返回 (学生, 来源)；class_member 由关联班级自动汇总，exception 为手工例外。
    async fn entries(&self, course: &CourseId) -> DomainResult<Vec<(RosterStudent, String)>> {
        let rows = sqlx::query(
            "SELECT student_key, student_name, MIN(source) AS source FROM v_course_roster
             WHERE course_id = ? GROUP BY student_key, student_name ORDER BY student_key, student_name",
        )
        .bind(course.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.into_iter()
            .map(|row| {
                Ok((
                    RosterStudent {
                        key: row.try_get("student_key").map_err(map_err)?,
                        name: row.try_get("student_name").map_err(map_err)?,
                    },
                    row.try_get("source").map_err(map_err)?,
                ))
            })
            .collect()
    }

    async fn list(&self, course: &CourseId) -> DomainResult<Vec<RosterStudent>> {
        Ok(self
            .entries(course)
            .await?
            .into_iter()
            .map(|(s, _)| s)
            .collect())
    }

    async fn class_student_key(
        &self,
        course: &CourseId,
        class_id: &str,
        platform_user_id: &str,
    ) -> DomainResult<Option<String>> {
        let key: Option<String> = sqlx::query_scalar(
            "SELECT DISTINCT s.student_no FROM course_class cc
             JOIN class_member cm ON cm.class_id = cc.class_id AND cm.status = 'active'
             JOIN student s ON s.id = cm.student_id
             JOIN school_class sc ON sc.id = cc.class_id AND sc.status = 'active'
             JOIN platform_student_roster_identity i ON i.roster_student_id = s.id
             JOIN `user` u ON u.user_id = i.platform_user_id
             WHERE cc.course_id = ? AND cc.class_id = ? AND i.platform_user_id = ?
               AND CAST(u.role AS CHAR) = 'STUDENT' AND u.approval_status = 'APPROVED'
               AND u.account_closed = 0
             LIMIT 1",
        )
        .bind(course.as_str())
        .bind(class_id)
        .bind(platform_user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(key)
    }

    async fn replace(&self, course: &CourseId, students: &[RosterStudent]) -> DomainResult<()> {
        // course_student 只存例外学生：已在所关联班级内的学号由视图自动汇总，拒绝重复写入。
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        sqlx::query("SELECT id FROM course WHERE course_id=? FOR UPDATE")
            .bind(course.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_err)?
            .ok_or(DomainError::NotFound)?;
        for s in students {
            let already_in_class: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM v_course_roster WHERE course_id=? AND student_key=? AND source='class_member'",
            )
            .bind(course.as_str())
            .bind(&s.key)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_err)?;
            if already_in_class > 0 {
                return Err(DomainError::conflict(format!(
                    "{} 已在课程关联班级中，无需重复加入课程例外名单",
                    s.key
                )));
            }
        }
        sqlx::query("DELETE FROM course_student WHERE course_id = ?")
            .bind(course.as_str())
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        for s in students {
            sqlx::query(
                "INSERT INTO course_student (course_id, student_key, student_name)
                 VALUES (?, ?, ?)
                 ON DUPLICATE KEY UPDATE student_name = VALUES(student_name)",
            )
            .bind(course.as_str())
            .bind(&s.key)
            .bind(&s.name)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }
}

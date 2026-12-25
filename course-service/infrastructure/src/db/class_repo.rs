//! 班级 MySQL 仓储：一年有效期、到期清扫解绑。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::class::{ClassStatus, SchoolClass};
use domain::error::{DomainError, DomainResult};
use domain::repository::ClassRepository;
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}
fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

pub struct MySqlClassRepository {
    pool: MySqlPool,
}

impl MySqlClassRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const COLS: &str = "c.id, c.class_name, c.class_type, c.enrollment_year, c.owner_id, c.school_id, c.status,
                    c.head_teacher_id,
                    (SELECT u.real_name FROM `user` u WHERE u.user_id = c.head_teacher_id) AS head_teacher_name,
                    c.created_at, c.expires_at, c.expired_at,
                    (SELECT COUNT(*) FROM class_member cm WHERE cm.class_id = c.id AND cm.status = 'active') AS student_count";

fn from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<SchoolClass> {
    let status: String = r.try_get("status").map_err(map_err)?;
    Ok(SchoolClass {
        id: r.try_get("id").map_err(map_err)?,
        class_name: r.try_get("class_name").map_err(map_err)?,
        class_type: r.try_get("class_type").map_err(map_err)?,
        enrollment_year: r.try_get::<i16, _>("enrollment_year").map_err(map_err)? as i32,
        owner_id: r.try_get("owner_id").map_err(map_err)?,
        head_teacher_id: r.try_get("head_teacher_id").map_err(map_err)?,
        head_teacher_name: r.try_get("head_teacher_name").map_err(map_err)?,
        school_id: r.try_get("school_id").map_err(map_err)?,
        status: ClassStatus::parse(&status)?,
        created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
        expires_at: to_utc(r.try_get("expires_at").map_err(map_err)?),
        expired_at: r
            .try_get::<Option<NaiveDateTime>, _>("expired_at")
            .map_err(map_err)?
            .map(to_utc),
        student_count: r.try_get("student_count").map_err(map_err)?,
    })
}

#[async_trait]
impl ClassRepository for MySqlClassRepository {
    async fn list(&self, owner: Option<&str>) -> DomainResult<Vec<SchoolClass>> {
        let sql = match owner {
            Some(_) => format!(
                "SELECT {COLS} FROM school_class c WHERE c.owner_id = ?
                  ORDER BY c.status, c.expires_at DESC LIMIT 500"
            ),
            None => format!(
                "SELECT {COLS} FROM school_class c
                  ORDER BY c.status, c.expires_at DESC LIMIT 500"
            ),
        };
        let mut q = sqlx::query(&sql);
        if let Some(o) = owner {
            q = q.bind(o);
        }
        let rows = q.fetch_all(&self.pool).await.map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn find(&self, id: &str) -> DomainResult<Option<SchoolClass>> {
        let sql = format!("SELECT {COLS} FROM school_class c WHERE c.id = ?");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(from_row).transpose()
    }

    async fn list_for_course(
        &self,
        course_id: &str,
        owner: &str,
    ) -> DomainResult<Vec<SchoolClass>> {
        // 放开班级 owner 限制：只要课程属于当前教师，挂在该课程上的同校活跃班级都返回。
        let sql = format!(
            "SELECT {COLS} FROM school_class c
             JOIN course_class cc ON cc.class_id = c.id
             JOIN course co ON co.course_id = cc.course_id
             WHERE cc.course_id = ? AND co.teacher_id = ?
               AND c.status = 'active'
             ORDER BY c.expires_at DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(course_id)
            .bind(owner)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn link_course(&self, course_id: &str, class_id: &str, owner: &str) -> DomainResult<()> {
        // 放开 owner 限制：课程仍须属于当前教师；班级不再要求挂在本人名下，
        // 只要是当前教师所属学校（在职教师/小管理员成员关系）的活跃班级即可。
        let allowed: Option<String> = sqlx::query_scalar(
            "SELECT c.id FROM school_class c
             JOIN course co ON co.course_id = ? AND co.teacher_id = ?
             WHERE c.id = ? AND c.status = 'active'
               AND (c.owner_id = ?
                    OR c.school_id IN (
                        SELECT r.school_id FROM user_school_member m
                        JOIN school_member_role r
                          ON r.school_id = m.school_id AND r.user_id = m.user_id
                        WHERE m.user_id = ? AND m.status = 'active'
                          AND r.status = 'active' AND r.role_key IN ('teacher', 'school_admin')))
             LIMIT 1",
        )
        .bind(course_id)
        .bind(owner)
        .bind(class_id)
        .bind(owner)
        .bind(owner)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        if allowed.is_none() {
            return Err(DomainError::Forbidden);
        }
        sqlx::query("INSERT IGNORE INTO course_class (course_id, class_id) VALUES (?, ?)")
            .bind(course_id)
            .bind(class_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn unlink_course(
        &self,
        course_id: &str,
        class_id: &str,
        owner: &str,
    ) -> DomainResult<()> {
        // 课程归属仍由当前教师校验；班级可以是同校任一已挂教学班。
        let allowed: Option<String> = sqlx::query_scalar(
            "SELECT c.id FROM school_class c
             JOIN course co ON co.course_id = ? AND co.teacher_id = ?
             WHERE c.id = ?
             LIMIT 1",
        )
        .bind(course_id)
        .bind(owner)
        .bind(class_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        if allowed.is_none() {
            return Err(DomainError::NotFound);
        }
        sqlx::query("DELETE FROM course_class WHERE course_id = ? AND class_id = ?")
            .bind(course_id)
            .bind(class_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn list_by_head_teacher(&self, teacher_id: &str) -> DomainResult<Vec<SchoolClass>> {
        let sql = format!(
            "SELECT {COLS} FROM school_class c
              WHERE c.head_teacher_id = ? AND c.status = 'active'
              ORDER BY c.expires_at DESC LIMIT 500"
        );
        let rows = sqlx::query(&sql)
            .bind(teacher_id)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }

    async fn set_head_teacher(
        &self,
        class_id: &str,
        head_teacher_id: Option<&str>,
    ) -> DomainResult<bool> {
        let res = sqlx::query(
            "UPDATE school_class SET head_teacher_id = ? WHERE id = ? AND status = 'active'",
        )
        .bind(head_teacher_id)
        .bind(class_id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(res.rows_affected() == 1)
    }

    async fn list_school_teachers(
        &self,
        school_id: &str,
    ) -> DomainResult<Vec<domain::class::TeacherBrief>> {
        let rows = sqlx::query(
            "SELECT u.user_id, u.real_name
               FROM user_school_member m
               JOIN school_member_role r
                 ON r.school_id = m.school_id AND r.user_id = m.user_id
               JOIN `user` u ON u.user_id = m.user_id
              WHERE m.school_id = ? AND m.status = 'active'
                AND r.role_key = 'teacher' AND r.status = 'active'
                AND u.approval_status = 'APPROVED' AND u.account_closed = 0
                AND CAST(u.role AS CHAR) IN ('TEACHER', 'INTERN', 'ADMIN')
              ORDER BY u.real_name, u.user_id",
        )
        .bind(school_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.into_iter()
            .map(|r| {
                Ok(domain::class::TeacherBrief {
                    user_id: r.try_get("user_id").map_err(map_err)?,
                    real_name: r.try_get("real_name").map_err(map_err)?,
                })
            })
            .collect()
    }

    async fn ensure_active(
        &self,
        class_name: &str,
        enrollment_year: i32,
        owner: Option<&str>,
    ) -> DomainResult<String> {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM school_class
              WHERE class_name = ? AND enrollment_year = ? AND owner_id <=> ? AND status = 'active'
              LIMIT 1",
        )
        .bind(class_name)
        .bind(enrollment_year as i16)
        .bind(owner)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        if let Some(id) = existing {
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO school_class (id, class_name, enrollment_year, owner_id, status, expires_at)
             VALUES (?, ?, ?, ?, 'active', DATE_ADD(NOW(), INTERVAL 1 YEAR))",
        )
        .bind(&id)
        .bind(class_name)
        .bind(enrollment_year as i16)
        .bind(owner)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(id)
    }

    async fn sweep_expired(&self) -> DomainResult<(u64, u64)> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let due: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM school_class WHERE status = 'active' AND expires_at <= NOW() FOR UPDATE",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(map_err)?;
        if due.is_empty() {
            tx.commit().await.map_err(map_err)?;
            return Ok((0, 0));
        }
        let placeholders = vec!["?"; due.len()].join(", ");
        let mark = format!(
            "UPDATE school_class SET status = 'expired', expired_at = NOW() WHERE id IN ({placeholders}) AND status='active'"
        );
        let mut q = sqlx::query(&mark);
        for id in &due {
            q = q.bind(id);
        }
        let expired = q.execute(&mut *tx).await.map_err(map_err)?.rows_affected();
        let left = format!(
            "UPDATE class_member SET status='left', left_at=NOW() WHERE class_id IN ({placeholders}) AND status='active'"
        );
        let mut q = sqlx::query(&left);
        for id in &due {
            q = q.bind(id);
        }
        let unbound = q.execute(&mut *tx).await.map_err(map_err)?.rows_affected();
        let detach = format!("DELETE FROM course_class WHERE class_id IN ({placeholders})");
        let mut q = sqlx::query(&detach);
        for id in &due {
            q = q.bind(id);
        }
        q.execute(&mut *tx).await.map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok((expired, unbound))
    }

    async fn list_in_school(
        &self,
        school_id: &str,
        owner: Option<&str>,
    ) -> DomainResult<Vec<SchoolClass>> {
        let sql = match owner {
            Some(_) => format!(
                "SELECT {COLS} FROM school_class c
                  WHERE c.school_id = ? AND c.owner_id = ?
                  ORDER BY c.status, c.expires_at DESC LIMIT 500"
            ),
            None => format!(
                "SELECT {COLS} FROM school_class c
                  WHERE c.school_id = ? ORDER BY c.status, c.expires_at DESC LIMIT 500"
            ),
        };
        let mut q = sqlx::query(&sql).bind(school_id);
        if let Some(o) = owner {
            q = q.bind(o);
        }
        let rows = q.fetch_all(&self.pool).await.map_err(map_err)?;
        rows.into_iter().map(from_row).collect()
    }
}

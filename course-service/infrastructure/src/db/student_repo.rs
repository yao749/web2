//! 全校学生名册 + 导入批次的 MySQL 仓储。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::repository::{StudentImportRepository, StudentRepository};
use domain::student::{
    ImportBatch, ImportStatus, RetentionApplication, RetentionStatus, Student, StudentRow,
};
use sqlx::{MySqlPool, Row};

/// 多取一条用于检测超限；不能把静默截断的名册交给用户。
fn ensure_export_limit(row_count: usize) -> DomainResult<()> {
    if row_count > 5000 {
        return Err(DomainError::invalid(
            "导出结果超过 5000 人，请按学校、入学年份或班级缩小范围后重试",
        ));
    }
    Ok(())
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

/// 取/建活跃班级（同名同年同 owner），有效期一年。
async fn ensure_active_class(
    pool: &MySqlPool,
    class_name: &str,
    year: i32,
    owner: Option<&str>,
) -> DomainResult<String> {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM school_class
          WHERE class_name = ? AND enrollment_year = ? AND owner_id <=> ? AND status = 'active'
            AND class_type = 'homeroom' LIMIT 1",
    )
    .bind(class_name)
    .bind(year as i16)
    .bind(owner)
    .fetch_optional(pool)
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
    .bind(year as i16)
    .bind(owner)
    .execute(pool)
    .await
    .map_err(map_err)?;
    Ok(id)
}

/// 全校学生名册仓储实现。
pub struct MySqlStudentRepository {
    pool: MySqlPool,
}

impl MySqlStudentRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn export_rows_to_students(rows: Vec<sqlx::mysql::MySqlRow>) -> DomainResult<Vec<Student>> {
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(Student {
            id: r.try_get("id").map_err(map_err)?,
            school_id: r.try_get("school_id").map_err(map_err)?,
            row: StudentRow {
                student_no: r.try_get("student_no").map_err(map_err)?,
                student_name: r.try_get("student_name").map_err(map_err)?,
                enrollment_year: r.try_get::<i16, _>("enrollment_year").map_err(map_err)? as i32,
                class_name: r.try_get("class_name").map_err(map_err)?,
                school: String::new(),
            },
            class_id: r.try_get("class_id").map_err(map_err)?,
            current_cohort_year: r
                .try_get::<Option<i16>, _>("current_cohort_year")
                .map_err(map_err)?
                .map(|v| v as i32),
            created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
        });
    }
    Ok(out)
}

fn retention_select_sql(scope: RetentionScope) -> String {
    let mut sql = String::from(
        "SELECT r.id, r.student_id, r.student_no, r.student_name, r.school_id,
                r.applicant_id, r.applicant_name, r.reason,
                r.current_cohort, r.target_cohort, r.target_class_id,
                COALESCE(c.class_name, r.target_class_name) AS target_class_name,
                r.status, r.reviewer_id, r.reviewer_name, r.review_note,
                r.reviewed_at, r.applied_cohort, r.created_at
           FROM student_retention_application r
           LEFT JOIN school_class c ON c.id=r.target_class_id
          WHERE ",
    );
    // 范围 SQL 固定为内部枚举，值始终单独绑定，不拼接用户输入。
    sql.push_str(match scope {
        RetentionScope::Applicant => "r.applicant_id=?",
        RetentionScope::School => "r.school_id=?",
        RetentionScope::All => "1=1",
    });
    sql.push_str(" ORDER BY r.status='PENDING' DESC, r.created_at DESC LIMIT ?");
    sql
}

#[derive(Clone, Copy)]
enum RetentionScope {
    Applicant,
    School,
    All,
}

fn retention_from_row(r: &sqlx::mysql::MySqlRow) -> DomainResult<RetentionApplication> {
    let status: String = r.try_get("status").map_err(map_err)?;
    Ok(RetentionApplication {
        id: r.try_get("id").map_err(map_err)?,
        student_id: r.try_get("student_id").map_err(map_err)?,
        student_no: r.try_get("student_no").map_err(map_err)?,
        student_name: r.try_get("student_name").map_err(map_err)?,
        school_id: r.try_get("school_id").map_err(map_err)?,
        applicant_id: r.try_get("applicant_id").map_err(map_err)?,
        applicant_name: r.try_get("applicant_name").map_err(map_err)?,
        reason: r.try_get("reason").map_err(map_err)?,
        current_cohort: r.try_get::<i16, _>("current_cohort").map_err(map_err)? as i32,
        target_cohort: r.try_get::<i16, _>("target_cohort").map_err(map_err)? as i32,
        target_class_id: r.try_get("target_class_id").map_err(map_err)?,
        target_class_name: r.try_get("target_class_name").map_err(map_err)?,
        status: RetentionStatus::parse(&status)?,
        reviewer_id: r.try_get("reviewer_id").map_err(map_err)?,
        reviewer_name: r.try_get("reviewer_name").map_err(map_err)?,
        review_note: r.try_get("review_note").map_err(map_err)?,
        reviewed_at: r
            .try_get::<Option<NaiveDateTime>, _>("reviewed_at")
            .map_err(map_err)?
            .map(to_utc),
        applied_cohort: r
            .try_get::<Option<i16>, _>("applied_cohort")
            .map_err(map_err)?
            .map(|v| v as i32),
        created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
    })
}

#[async_trait]
impl StudentRepository for MySqlStudentRepository {
    async fn upsert_many(&self, rows: &[StudentRow], owner: Option<&str>) -> DomainResult<u64> {
        if rows.is_empty() {
            return Ok(0);
        }
        // 先按 (班级,年份) 取/建活跃行政班；导入不改变学生已加入的兴趣班。
        let mut class_ids: std::collections::HashMap<(String, i32), String> =
            std::collections::HashMap::new();
        for r in rows {
            let key = (r.class_name.clone(), r.enrollment_year);
            if let std::collections::hash_map::Entry::Vacant(v) = class_ids.entry(key) {
                let id = ensure_active_class(&self.pool, &r.class_name, r.enrollment_year, owner)
                    .await?;
                v.insert(id);
            }
        }
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        for class_id in class_ids.values() {
            let existing: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM school_class WHERE id=? AND class_type='homeroom' FOR UPDATE",
            )
            .bind(class_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_err)?;
            if existing != 1 {
                return Err(DomainError::conflict(
                    "导入目标不是行政班，请新建行政班后导入",
                ));
            }
        }
        let mut affected = 0u64;
        const CHUNK: usize = 200;
        for chunk in rows.chunks(CHUNK) {
            let placeholders = vec!["(?, ?, ?, ?, ?)"; chunk.len()].join(", ");
            let sql = format!(
                "INSERT INTO student (student_no, enrollment_year, class_name, student_name, class_id)
                 VALUES {placeholders}
                 ON DUPLICATE KEY UPDATE student_name = VALUES(student_name), class_id = VALUES(class_id)"
            );
            let mut q = sqlx::query(&sql);
            for r in chunk {
                let cid = &class_ids[&(r.class_name.clone(), r.enrollment_year)];
                q = q
                    .bind(&r.student_no)
                    .bind(r.enrollment_year as i16)
                    .bind(&r.class_name)
                    .bind(&r.student_name)
                    .bind(cid);
            }
            affected += q.execute(&mut *tx).await.map_err(map_err)?.rows_affected();
        }
        // 仅同步本批次涉及的行政班，避免整校重建成员关系。
        // 转班后旧行政班成员关系退出，但学生加入的兴趣班关系不受影响。
        let class_ids: Vec<String> = class_ids.into_values().collect();
        for chunk in class_ids.chunks(CHUNK) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let leave_sql = format!(
                "UPDATE class_member cm
                 JOIN student s ON s.id=cm.student_id
                 JOIN school_class sc ON sc.id=cm.class_id AND sc.class_type='homeroom'
                 SET cm.status='left', cm.left_at=NOW(), cm.note='导入时转入其他行政班'
                 WHERE cm.status='active' AND s.class_id IN ({placeholders})
                   AND cm.class_id<>s.class_id"
            );
            let mut leave_q = sqlx::query(&leave_sql);
            for class_id in chunk {
                leave_q = leave_q.bind(class_id);
            }
            leave_q.execute(&mut *tx).await.map_err(map_err)?;

            let sql = format!(
                "INSERT INTO class_member (class_id,student_id,status,joined_at,left_at,note)
                 SELECT DISTINCT s.class_id,s.id,'active',NOW(),NULL,'导入时同步行政班成员'
                 FROM student s JOIN school_class sc ON sc.id=s.class_id AND sc.class_type='homeroom'
                 WHERE s.class_id IN ({placeholders})
                 ON DUPLICATE KEY UPDATE status='active', left_at=NULL, note='导入时同步行政班成员'"
            );
            let mut q = sqlx::query(&sql);
            for class_id in chunk {
                q = q.bind(class_id);
            }
            q.execute(&mut *tx).await.map_err(map_err)?;
        }
        tx.commit().await.map_err(map_err)?;
        Ok(affected)
    }

    async fn upsert_many_bound(&self, rows: &[StudentRow], class_id: &str) -> DomainResult<u64> {
        if rows.is_empty() {
            return Ok(0);
        }
        let mut affected = 0u64;
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let class_type: Option<String> = sqlx::query_scalar(
            "SELECT class_type FROM school_class WHERE id=? AND status='active' FOR UPDATE",
        )
        .bind(class_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        if class_type.as_deref() != Some("homeroom") {
            return Err(DomainError::conflict("导入目标不是本人有效行政班"));
        }
        const CHUNK: usize = 200;
        for chunk in rows.chunks(CHUNK) {
            let placeholders = vec!["(?, ?, ?, ?, ?)"; chunk.len()].join(", ");
            let sql = format!(
                "INSERT INTO student (student_no, enrollment_year, class_name, student_name, class_id)
                 VALUES {placeholders}
                 ON DUPLICATE KEY UPDATE student_name = VALUES(student_name), class_id = VALUES(class_id)"
            );
            let mut q = sqlx::query(&sql);
            for r in chunk {
                q = q
                    .bind(&r.student_no)
                    .bind(r.enrollment_year as i16)
                    .bind(&r.class_name)
                    .bind(&r.student_name)
                    .bind(class_id);
            }
            affected += q.execute(&mut *tx).await.map_err(map_err)?.rows_affected();
        }
        sqlx::query(
            "INSERT INTO class_member (class_id,student_id,status,joined_at,left_at,note)
             SELECT ?,id,'active',NOW(),NULL,'导入时同步行政班成员' FROM student WHERE class_id=?
             ON DUPLICATE KEY UPDATE status='active', left_at=NULL, note='导入时同步行政班成员'",
        )
        .bind(class_id)
        .bind(class_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(affected)
    }

    async fn list(
        &self,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(i64, Vec<Student>)> {
        let kw = format!("%{}%", keyword.trim());
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM student
              WHERE ? = '%%' OR student_no LIKE ? OR student_name LIKE ? OR class_name LIKE ?",
        )
        .bind(&kw)
        .bind(&kw)
        .bind(&kw)
        .bind(&kw)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        let rows = sqlx::query(
            "SELECT id, school_id, student_no, enrollment_year, current_cohort_year, class_name, class_id, student_name, created_at
               FROM student
              WHERE ? = '%%' OR student_no LIKE ? OR student_name LIKE ? OR class_name LIKE ?
              ORDER BY enrollment_year DESC, class_name, student_no
              LIMIT ? OFFSET ?",
        )
        .bind(&kw)
        .bind(&kw)
        .bind(&kw)
        .bind(&kw)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(Student {
                id: r.try_get("id").map_err(map_err)?,
                row: StudentRow {
                    student_no: r.try_get("student_no").map_err(map_err)?,
                    student_name: r.try_get("student_name").map_err(map_err)?,
                    enrollment_year: r.try_get::<i16, _>("enrollment_year").map_err(map_err)?
                        as i32,
                    class_name: r.try_get("class_name").map_err(map_err)?,
                    school: String::new(),
                },
                class_id: r.try_get("class_id").map_err(map_err)?,
                school_id: r.try_get("school_id").map_err(map_err)?,
                current_cohort_year: r
                    .try_get::<Option<i16>, _>("current_cohort_year")
                    .map_err(map_err)?
                    .map(|v| v as i32),
                created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
            });
        }
        Ok((total, out))
    }

    async fn delete(&self, ids: &[i64]) -> DomainResult<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let placeholders = vec!["?"; ids.len()].join(", ");
        let sql = format!("DELETE FROM student WHERE id IN ({placeholders})");
        let mut q = sqlx::query(&sql);
        for id in ids {
            q = q.bind(id);
        }
        Ok(q.execute(&self.pool)
            .await
            .map_err(map_err)?
            .rows_affected())
    }

    async fn upsert_many_for_school(
        &self,
        school_id: &str,
        rows: &[StudentRow],
        owner: Option<&str>,
    ) -> DomainResult<u64> {
        if rows.is_empty() {
            return Ok(0);
        }
        if school_id.is_empty() {
            return Err(DomainError::invalid("学校编号不能为空"));
        }
        let mut class_ids: std::collections::HashMap<(String, i32), String> =
            std::collections::HashMap::new();
        for r in rows {
            let key = (r.class_name.clone(), r.enrollment_year);
            if let std::collections::hash_map::Entry::Vacant(v) = class_ids.entry(key) {
                let id = ensure_school_class(
                    &self.pool,
                    school_id,
                    &r.class_name,
                    r.enrollment_year,
                    owner,
                )
                .await?;
                v.insert(id);
            }
        }
        let mut affected = 0u64;
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        for class_id in class_ids.values() {
            let class_type: Option<String> = sqlx::query_scalar(
                "SELECT class_type FROM school_class
                 WHERE id=? AND school_id=? AND status='active' FOR UPDATE",
            )
            .bind(class_id)
            .bind(school_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_err)?;
            if class_type.as_deref() != Some("homeroom") {
                return Err(DomainError::conflict("导入目标不是本校有效行政班"));
            }
        }

        const CHUNK: usize = 200;
        for chunk in rows.chunks(CHUNK) {
            let placeholders = vec!["(?, ?, ?, ?, ?, ?)"; chunk.len()].join(", ");
            let sql = format!(
                "INSERT INTO student
                   (school_id, student_no, enrollment_year, class_name, student_name, class_id)
                 VALUES {placeholders}
                 ON DUPLICATE KEY UPDATE
                   student_name = VALUES(student_name),
                   class_id = VALUES(class_id)"
            );
            let mut q = sqlx::query(&sql);
            for r in chunk {
                let class_id = &class_ids[&(r.class_name.clone(), r.enrollment_year)];
                q = q
                    .bind(school_id)
                    .bind(&r.student_no)
                    .bind(r.enrollment_year as i16)
                    .bind(&r.class_name)
                    .bind(&r.student_name)
                    .bind(class_id);
            }
            affected += q.execute(&mut *tx).await.map_err(map_err)?.rows_affected();
        }

        let target_class_ids: Vec<String> = class_ids.into_values().collect();
        for chunk in target_class_ids.chunks(CHUNK) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            // 转班后旧行政班成员关系退出，兴趣班成员关系不受影响。
            let leave_sql = format!(
                "UPDATE class_member cm
                 JOIN student s ON s.id=cm.student_id
                 JOIN school_class sc ON sc.id=cm.class_id AND sc.class_type='homeroom'
                 SET cm.status='left', cm.left_at=NOW(), cm.note='导入时转入其他行政班'
                 WHERE cm.status='active' AND s.school_id=? AND s.class_id IN ({placeholders})
                   AND cm.class_id<>s.class_id"
            );
            let mut leave_q = sqlx::query(&leave_sql).bind(school_id);
            for class_id in chunk {
                leave_q = leave_q.bind(class_id);
            }
            leave_q.execute(&mut *tx).await.map_err(map_err)?;

            let sync_sql = format!(
                "INSERT INTO class_member
                   (class_id,student_id,status,joined_at,left_at,note)
                 SELECT s.class_id,s.id,'active',NOW(),NULL,'导入时同步行政班成员'
                 FROM student s
                 JOIN school_class sc ON sc.id=s.class_id AND sc.class_type='homeroom'
                 WHERE s.school_id=? AND s.class_id IN ({placeholders})
                 ON DUPLICATE KEY UPDATE
                   status='active', left_at=NULL, note='导入时同步行政班成员'"
            );
            let mut sync_q = sqlx::query(&sync_sql).bind(school_id);
            for class_id in chunk {
                sync_q = sync_q.bind(class_id);
            }
            sync_q.execute(&mut *tx).await.map_err(map_err)?;
        }

        tx.commit().await.map_err(map_err)?;
        Ok(affected)
    }

    async fn list_in_school(
        &self,
        school_id: &str,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(i64, Vec<Student>)> {
        let kw = format!("%{}%", keyword.trim());
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM student WHERE school_id = ?
              AND (? = '%%' OR student_no LIKE ? OR student_name LIKE ? OR class_name LIKE ?)",
        )
        .bind(school_id)
        .bind(&kw)
        .bind(&kw)
        .bind(&kw)
        .bind(&kw)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        let rows = sqlx::query(
            "SELECT id, school_id, student_no, enrollment_year, current_cohort_year, class_name, class_id, student_name, created_at
               FROM student
              WHERE school_id = ?
                AND (? = '%%' OR student_no LIKE ? OR student_name LIKE ? OR class_name LIKE ?)
              ORDER BY enrollment_year DESC, class_name, student_no LIMIT ? OFFSET ?",
        )
        .bind(school_id).bind(&kw).bind(&kw).bind(&kw).bind(&kw)
        .bind(limit).bind(offset).fetch_all(&self.pool).await.map_err(map_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(Student {
                id: r.try_get("id").map_err(map_err)?,
                school_id: r.try_get("school_id").map_err(map_err)?,
                row: StudentRow {
                    student_no: r.try_get("student_no").map_err(map_err)?,
                    student_name: r.try_get("student_name").map_err(map_err)?,
                    enrollment_year: r.try_get::<i16, _>("enrollment_year").map_err(map_err)?
                        as i32,
                    class_name: r.try_get("class_name").map_err(map_err)?,
                    school: String::new(),
                },
                class_id: r.try_get("class_id").map_err(map_err)?,
                current_cohort_year: r
                    .try_get::<Option<i16>, _>("current_cohort_year")
                    .map_err(map_err)?
                    .map(|v| v as i32),
                created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
            });
        }
        Ok((total, out))
    }

    async fn delete_in_school(&self, school_id: &str, ids: &[i64]) -> DomainResult<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let placeholders = vec!["?"; ids.len()].join(", ");
        let sql = format!("DELETE FROM student WHERE school_id = ? AND id IN ({placeholders})");
        let mut q = sqlx::query(&sql).bind(school_id);
        for id in ids {
            q = q.bind(id);
        }
        Ok(q.execute(&self.pool)
            .await
            .map_err(map_err)?
            .rows_affected())
    }

    async fn export_students(
        &self,
        school_id: Option<&str>,
        enrollment_year: Option<i32>,
        class_id: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<Student>> {
        let mut sql = String::from(
            "SELECT id, school_id, student_no, enrollment_year, current_cohort_year,
                    class_name, class_id, student_name, created_at
               FROM student WHERE (? IS NULL OR school_id=?)
                  AND (? IS NULL OR enrollment_year=?)
                  AND (? IS NULL OR class_id=?)",
        );
        sql.push_str(" ORDER BY school_id, enrollment_year DESC, class_name, student_no LIMIT ?");
        let q = sqlx::query(&sql)
            .bind(school_id)
            .bind(school_id)
            .bind(enrollment_year.map(|v| v as i16))
            .bind(enrollment_year.map(|v| v as i16))
            .bind(class_id)
            .bind(class_id)
            .bind(limit.clamp(1, 5000) + 1);
        let rows = q.fetch_all(&self.pool).await.map_err(map_err)?;
        ensure_export_limit(rows.len())?;
        export_rows_to_students(rows)
    }

    async fn export_students_in_school(
        &self,
        school_id: &str,
        enrollment_year: Option<i32>,
        class_id: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<Student>> {
        let rows = sqlx::query(
            "SELECT id, school_id, student_no, enrollment_year, current_cohort_year,
                    class_name, class_id, student_name, created_at
               FROM student
              WHERE school_id=?
                AND (? IS NULL OR enrollment_year=?)
                AND (? IS NULL OR class_id=?)
              ORDER BY enrollment_year DESC, class_name, student_no LIMIT ?",
        )
        .bind(school_id)
        .bind(enrollment_year.map(|v| v as i16))
        .bind(enrollment_year.map(|v| v as i16))
        .bind(class_id)
        .bind(class_id)
        .bind(limit.clamp(1, 5000) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        ensure_export_limit(rows.len())?;
        export_rows_to_students(rows)
    }

    async fn find_student(&self, id: i64) -> DomainResult<Option<Student>> {
        let rows = sqlx::query(
            "SELECT id, school_id, student_no, enrollment_year, current_cohort_year,
                    class_name, class_id, student_name, created_at
               FROM student WHERE id=?",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(export_rows_to_students(rows)?.into_iter().next())
    }

    async fn find_student_by_no(
        &self,
        school_id: &str,
        student_no: &str,
    ) -> DomainResult<Option<Student>> {
        let rows = sqlx::query(
            "SELECT id, school_id, student_no, enrollment_year, current_cohort_year,
                    class_name, class_id, student_name, created_at
               FROM student WHERE school_id=? AND student_no=? LIMIT 1",
        )
        .bind(school_id)
        .bind(student_no)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(export_rows_to_students(rows)?.into_iter().next())
    }

    async fn find_retention_application(
        &self,
        id: i64,
    ) -> DomainResult<Option<RetentionApplication>> {
        let row = sqlx::query(
            "SELECT r.id, r.student_id, r.student_no, r.student_name, r.school_id,
                    r.applicant_id, r.applicant_name, r.reason,
                    r.current_cohort, r.target_cohort, r.target_class_id,
                    COALESCE(c.class_name, r.target_class_name) AS target_class_name,
                    r.status, r.reviewer_id, r.reviewer_name, r.review_note,
                    r.reviewed_at, r.applied_cohort, r.created_at
               FROM student_retention_application r
               LEFT JOIN school_class c ON c.id=r.target_class_id
              WHERE r.id=?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        row.as_ref().map(retention_from_row).transpose()
    }

    async fn create_retention_application(&self, app: &RetentionApplication) -> DomainResult<i64> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let student: Option<(String, i16, Option<i16>, Option<String>)> = sqlx::query_as(
            "SELECT school_id, enrollment_year, current_cohort_year, class_id
               FROM student WHERE id=? FOR UPDATE",
        )
        .bind(app.student_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let (school_id, enrollment_year, current_cohort, _) =
            student.ok_or(DomainError::NotFound)?;
        if school_id != app.school_id {
            return Err(DomainError::Forbidden);
        }
        let current_cohort = current_cohort
            .map(i32::from)
            .unwrap_or(enrollment_year as i32);
        if current_cohort != app.current_cohort || app.target_cohort >= app.current_cohort {
            return Err(DomainError::conflict("学生届别已变化或目标届别不合法"));
        }
        let class_ok: Option<String> = sqlx::query_scalar(
            "SELECT id FROM school_class
              WHERE id=? AND school_id=? AND status='active' AND class_type='homeroom'
              FOR UPDATE",
        )
        .bind(&app.target_class_id)
        .bind(&app.school_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        if class_ok.is_none() {
            return Err(DomainError::invalid("目标班级不是本校有效行政班"));
        }
        let pending: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM student_retention_application
              WHERE student_id=? AND status='PENDING' LIMIT 1 FOR UPDATE",
        )
        .bind(app.student_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        if pending.is_some() {
            return Err(DomainError::conflict("该学生已有待审批的留级申请"));
        }
        let id = sqlx::query(
            "INSERT INTO student_retention_application
               (student_id, student_no, student_name, school_id, applicant_id,
                applicant_name, reason, current_cohort, target_cohort,
                target_class_id, target_class_name, status, applied_cohort)
             VALUES (?,?,?,?,?,?,?,?,?,?,?, 'PENDING', ?)",
        )
        .bind(app.student_id)
        .bind(&app.student_no)
        .bind(&app.student_name)
        .bind(&app.school_id)
        .bind(&app.applicant_id)
        .bind(&app.applicant_name)
        .bind(&app.reason)
        .bind(app.current_cohort as i16)
        .bind(app.target_cohort as i16)
        .bind(&app.target_class_id)
        .bind(&app.target_class_name)
        .bind(app.applied_cohort)
        .execute(&mut *tx)
        .await
        .map_err(|e| match e {
            sqlx::Error::Database(ref de) if de.code().as_deref() == Some("23000") => {
                DomainError::conflict("该学生已有待审批的留级申请")
            }
            other => map_err(other),
        })?
        .last_insert_id() as i64;
        tx.commit().await.map_err(map_err)?;
        Ok(id)
    }

    async fn list_retention_by_applicant(
        &self,
        applicant_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<RetentionApplication>> {
        let rows = sqlx::query(&retention_select_sql(RetentionScope::Applicant))
            .bind(applicant_id)
            .bind(limit.clamp(1, 200))
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.iter().map(retention_from_row).collect()
    }

    async fn list_retention_by_school(
        &self,
        school_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<RetentionApplication>> {
        let rows = sqlx::query(&retention_select_sql(RetentionScope::School))
            .bind(school_id)
            .bind(limit.clamp(1, 200))
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.iter().map(retention_from_row).collect()
    }

    async fn list_retention_all(&self, limit: i64) -> DomainResult<Vec<RetentionApplication>> {
        let rows = sqlx::query(&retention_select_sql(RetentionScope::All))
            .bind(limit.clamp(1, 200))
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.iter().map(retention_from_row).collect()
    }

    async fn review_retention_application(
        &self,
        application_id: i64,
        reviewer_id: &str,
        reviewer_name: &str,
        approve: bool,
        review_note: &str,
    ) -> DomainResult<RetentionApplication> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let locked: Option<(i64, i64, String, i16, i16, String)> = sqlx::query_as(
            "SELECT id, student_id, school_id, current_cohort, target_cohort, target_class_id
               FROM student_retention_application
              WHERE id=? AND status='PENDING' FOR UPDATE",
        )
        .bind(application_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let (_, student_id, school_id, current_cohort, target_cohort, target_class_id) =
            locked.ok_or_else(|| DomainError::conflict("申请不存在或已处理"))?;

        if !approve {
            sqlx::query(
                "UPDATE student_retention_application
                    SET status='REJECTED', reviewer_id=?, reviewer_name=?, review_note=?,
                        reviewed_at=NOW(), applied_cohort=NULL
                  WHERE id=? AND status='PENDING'",
            )
            .bind(reviewer_id)
            .bind(reviewer_name)
            .bind(review_note)
            .bind(application_id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
            tx.commit().await.map_err(map_err)?;
            return self
                .find_retention_application(application_id)
                .await?
                .ok_or(DomainError::NotFound);
        }

        let (target_class_name, _): (String, i16) = sqlx::query_as(
            "SELECT class_name, enrollment_year FROM school_class
              WHERE id=? AND school_id=? AND status='active' AND class_type='homeroom'
              FOR UPDATE",
        )
        .bind(&target_class_id)
        .bind(&school_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?
        .ok_or_else(|| DomainError::invalid("目标班级不是本校有效行政班"))?;

        let (_, enrollment_year, current_cohort_col, current_class_id): (
            i64,
            i16,
            Option<i16>,
            Option<String>,
        ) = sqlx::query_as(
            "SELECT id, enrollment_year, current_cohort_year, class_id
               FROM student WHERE id=? AND school_id=? FOR UPDATE",
        )
        .bind(student_id)
        .bind(&school_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?
        .ok_or_else(|| DomainError::conflict("学生不存在或已不属于申请学校"))?;
        let effective_cohort = current_cohort_col
            .map(i32::from)
            .unwrap_or(enrollment_year as i32);
        {
            if effective_cohort != current_cohort as i32
                || (target_cohort as i32) >= effective_cohort
            {
                return Err(DomainError::conflict("学生届别已变化或目标届别不合法"));
            }
            if current_class_id.as_deref() == Some(target_class_id.as_str()) {
                return Err(DomainError::conflict("学生已在目标行政班"));
            }
            if let Some(old_class_id) = current_class_id.as_deref() {
                sqlx::query(
                    "UPDATE class_member SET status='left', left_at=NOW(), note='留级特批转入其他行政班'
                      WHERE class_id=? AND student_id=? AND status='active'",
                )
                .bind(old_class_id)
                .bind(student_id)
                .execute(&mut *tx)
                .await
                .map_err(map_err)?;
            }
            sqlx::query(
                "INSERT INTO class_member (class_id,student_id,status,joined_at,left_at,note)
                 VALUES (?,?, 'active', NOW(), NULL, '留级特批转入行政班')
                 ON DUPLICATE KEY UPDATE status='active', left_at=NULL,
                   note='留级特批转入行政班'",
            )
            .bind(&target_class_id)
            .bind(student_id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
            sqlx::query(
                "UPDATE student SET current_cohort_year=?, class_id=?, class_name=?
                  WHERE id=? AND school_id=?",
            )
            .bind(target_cohort)
            .bind(&target_class_id)
            .bind(&target_class_name)
            .bind(student_id)
            .bind(&school_id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        }

        let status = if approve { "APPROVED" } else { "REJECTED" };
        sqlx::query(
            "UPDATE student_retention_application
                SET status=?, reviewer_id=?, reviewer_name=?, review_note=?, reviewed_at=NOW(),
                    applied_cohort=?
              WHERE id=? AND status='PENDING'",
        )
        .bind(status)
        .bind(reviewer_id)
        .bind(reviewer_name)
        .bind(review_note)
        .bind(if approve { Some(target_cohort) } else { None })
        .bind(application_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;

        self.find_retention_application(application_id)
            .await?
            .ok_or(DomainError::NotFound)
    }
}

async fn ensure_school_class(
    pool: &MySqlPool,
    school_id: &str,
    class_name: &str,
    year: i32,
    owner: Option<&str>,
) -> DomainResult<String> {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM school_class
          WHERE school_id = ? AND class_name = ? AND enrollment_year = ?
            AND owner_id <=> ? AND status = 'active' AND class_type = 'homeroom' LIMIT 1",
    )
    .bind(school_id)
    .bind(class_name)
    .bind(year as i16)
    .bind(owner)
    .fetch_optional(pool)
    .await
    .map_err(map_err)?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    sqlx::query(
        "INSERT INTO school_class (id, school_id, class_name, enrollment_year, owner_id, status, expires_at)
         VALUES (?, ?, ?, ?, ?, 'active', DATE_ADD(NOW(), INTERVAL 1 YEAR))",
    ).bind(&id).bind(school_id).bind(class_name).bind(year as i16).bind(owner)
        .execute(pool).await.map_err(map_err)?;
    Ok(id)
}

pub struct MySqlStudentImportRepository {
    pool: MySqlPool,
}

impl MySqlStudentImportRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn batch_from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<ImportBatch> {
    let rows_json: String = r.try_get("rows_json").map_err(map_err)?;
    let rows: Vec<StudentRow> =
        serde_json::from_str(&rows_json).map_err(|e| DomainError::internal(e.to_string()))?;
    let status: String = r.try_get("status").map_err(map_err)?;
    Ok(ImportBatch {
        id: r.try_get("id").map_err(map_err)?,
        teacher_id: r.try_get("teacher_id").map_err(map_err)?,
        teacher_name: r.try_get("teacher_name").map_err(map_err)?,
        file_name: r.try_get("file_name").map_err(map_err)?,
        status: ImportStatus::parse(&status)?,
        rows,
        review_note: r.try_get("review_note").map_err(map_err)?,
        reviewed_by: r.try_get("reviewed_by").map_err(map_err)?,
        reviewed_at: r
            .try_get::<Option<NaiveDateTime>, _>("reviewed_at")
            .map_err(map_err)?
            .map(to_utc),
        created_at: to_utc(r.try_get("created_at").map_err(map_err)?),
        school_id: r.try_get("school_id").map_err(map_err)?,
    })
}

const COLS: &str = "id, teacher_id, teacher_name, file_name, status, rows_json,
                    review_note, reviewed_by, reviewed_at, created_at, school_id";

#[async_trait]
impl StudentImportRepository for MySqlStudentImportRepository {
    async fn insert(&self, b: &ImportBatch) -> DomainResult<()> {
        let rows_json =
            serde_json::to_string(&b.rows).map_err(|e| DomainError::internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO student_import
               (id, teacher_id, teacher_name, file_name, status, row_count, rows_json,
                review_note, reviewed_by, reviewed_at, school_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&b.id)
        .bind(&b.teacher_id)
        .bind(&b.teacher_name)
        .bind(&b.file_name)
        .bind(b.status.as_str())
        .bind(b.rows.len() as i32)
        .bind(&rows_json)
        .bind(&b.review_note)
        .bind(&b.reviewed_by)
        .bind(b.reviewed_at.map(|t| t.naive_utc()))
        .bind(&b.school_id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn find(&self, id: &str) -> DomainResult<Option<ImportBatch>> {
        let sql = format!("SELECT {COLS} FROM student_import WHERE id = ?");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(batch_from_row).transpose()
    }

    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<ImportBatch>> {
        let sql = format!(
            "SELECT {COLS} FROM student_import WHERE teacher_id = ?
              ORDER BY created_at DESC LIMIT ?"
        );
        let rows = sqlx::query(&sql)
            .bind(teacher_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(batch_from_row).collect()
    }

    async fn list_by_status(
        &self,
        status: Option<ImportStatus>,
        limit: i64,
    ) -> DomainResult<Vec<ImportBatch>> {
        let rows = match status {
            Some(s) => {
                let sql = format!(
                    "SELECT {COLS} FROM student_import WHERE status = ?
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
                    format!("SELECT {COLS} FROM student_import ORDER BY created_at DESC LIMIT ?");
                sqlx::query(&sql)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(map_err)?
            }
        };
        rows.into_iter().map(batch_from_row).collect()
    }

    async fn list_by_school(
        &self,
        school_id: &str,
        status: Option<ImportStatus>,
        limit: i64,
    ) -> DomainResult<Vec<ImportBatch>> {
        let rows = match status {
            Some(s) => {
                let sql = format!(
                    "SELECT {COLS} FROM student_import
                      WHERE school_id = ? AND status = ?
                      ORDER BY created_at DESC LIMIT ?"
                );
                sqlx::query(&sql)
                    .bind(school_id)
                    .bind(s.as_str())
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(map_err)?
            }
            None => {
                let sql = format!(
                    "SELECT {COLS} FROM student_import
                      WHERE school_id = ? ORDER BY created_at DESC LIMIT ?"
                );
                sqlx::query(&sql)
                    .bind(school_id)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(map_err)?
            }
        };
        rows.into_iter().map(batch_from_row).collect()
    }

    async fn set_status(
        &self,
        id: &str,
        status: ImportStatus,
        reviewer: &str,
        note: &str,
    ) -> DomainResult<()> {
        sqlx::query(
            "UPDATE student_import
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

    async fn delete(&self, id: &str) -> DomainResult<()> {
        sqlx::query("DELETE FROM student_import WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }
}

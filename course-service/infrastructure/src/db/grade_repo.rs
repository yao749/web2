//! 成绩台账 MySQL 仓储：upsert 覆盖写 + 条件查询 + 在线考试班级快照解析。

use async_trait::async_trait;
use chrono::NaiveDate;
use domain::error::{DomainError, DomainResult};
use domain::grade::{GradeFilter, GradeRecord, NewGradeRecord, StudentClassSnapshot};
use domain::repository::GradeRepository;
use sqlx::{MySqlPool, QueryBuilder, Row};

pub struct MySqlGradeRepository {
    pool: MySqlPool,
}

impl MySqlGradeRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

// sqlx 0.8 的 MySQL 驱动不支持 DECIMAL→f64 直接解码，统一 CAST 成 DOUBLE
const COLS: &str = "id, school_id, exam_name, subject, exam_date, source, source_ref, course_id, exam_id, \
    student_key, student_name, class_id, class_name, \
    CAST(score AS DOUBLE) AS score, CAST(full_score AS DOUBLE) AS full_score, CAST(score_rate AS DOUBLE) AS score_rate";

fn row_to_grade(row: sqlx::mysql::MySqlRow) -> DomainResult<GradeRecord> {
    Ok(GradeRecord {
        id: row.try_get("id").map_err(map_err)?,
        school_id: row.try_get("school_id").map_err(map_err)?,
        exam_name: row.try_get("exam_name").map_err(map_err)?,
        subject: row.try_get("subject").map_err(map_err)?,
        exam_date: row.try_get::<NaiveDate, _>("exam_date").map_err(map_err)?,
        source: row.try_get("source").map_err(map_err)?,
        source_ref: row.try_get("source_ref").map_err(map_err)?,
        course_id: row.try_get("course_id").map_err(map_err)?,
        exam_id: row.try_get("exam_id").map_err(map_err)?,
        student_key: row.try_get("student_key").map_err(map_err)?,
        student_name: row.try_get("student_name").map_err(map_err)?,
        class_id: row.try_get("class_id").map_err(map_err)?,
        class_name: row.try_get("class_name").map_err(map_err)?,
        score: row.try_get::<f64, _>("score").map_err(map_err)?,
        full_score: row.try_get::<f64, _>("full_score").map_err(map_err)?,
        score_rate: row.try_get::<f64, _>("score_rate").map_err(map_err)?,
    })
}

#[async_trait]
impl GradeRepository for MySqlGradeRepository {
    async fn upsert_many(&self, rows: &[NewGradeRecord]) -> DomainResult<u64> {
        if rows.is_empty() {
            return Ok(0);
        }
        const CHUNK: usize = 200;
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let mut affected = 0u64;
        for chunk in rows.chunks(CHUNK) {
            let placeholders =
                vec!["(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"; chunk.len()].join(", ");
            let sql = format!(
                "INSERT INTO grade_ledger
                   (school_id, exam_name, subject, exam_date, source, source_ref, course_id, exam_id,
                    student_key, student_name, class_id, class_name, score, full_score, score_rate)
                 VALUES {placeholders}
                 ON DUPLICATE KEY UPDATE
                   school_id = VALUES(school_id),
                   exam_name = VALUES(exam_name),
                   subject = VALUES(subject),
                   exam_date = VALUES(exam_date),
                   course_id = COALESCE(VALUES(course_id), course_id),
                   exam_id = COALESCE(VALUES(exam_id), exam_id),
                   student_name = IF(VALUES(student_name) = '', student_name, VALUES(student_name)),
                   class_id = COALESCE(VALUES(class_id), class_id),
                   class_name = IF(VALUES(class_name) = '', class_name, VALUES(class_name)),
                   score = VALUES(score),
                   full_score = VALUES(full_score),
                   score_rate = VALUES(score_rate)"
            );
            let mut q = sqlx::query(&sql);
            for r in chunk {
                q = q
                    .bind(r.school_id.as_deref())
                    .bind(&r.exam_name)
                    .bind(&r.subject)
                    .bind(r.exam_date)
                    .bind(&r.source)
                    .bind(&r.source_ref)
                    .bind(r.course_id.as_deref())
                    .bind(r.exam_id.as_deref())
                    .bind(&r.student_key)
                    .bind(&r.student_name)
                    .bind(r.class_id.as_deref())
                    .bind(&r.class_name)
                    .bind(r.score)
                    .bind(r.full_score)
                    .bind(r.score_rate);
            }
            let res = q.execute(&mut *tx).await.map_err(map_err)?;
            affected += res.rows_affected();
        }
        tx.commit().await.map_err(map_err)?;
        Ok(affected)
    }

    async fn list(&self, filter: &GradeFilter) -> DomainResult<Vec<GradeRecord>> {
        let limit = if filter.limit <= 0 {
            5000
        } else {
            filter.limit.min(50_000)
        };
        let mut qb: QueryBuilder<'_, sqlx::MySql> =
            QueryBuilder::new(format!("SELECT {COLS} FROM grade_ledger WHERE 1 = 1"));
        if let Some(v) = filter.school_id.as_deref().filter(|s| !s.is_empty()) {
            qb.push(" AND school_id = ").push_bind(v);
        }
        if let Some(v) = filter.exam_name.as_deref().filter(|s| !s.is_empty()) {
            qb.push(" AND exam_name = ").push_bind(v);
        }
        if let Some(v) = filter.subject.as_deref().filter(|s| !s.is_empty()) {
            qb.push(" AND subject = ").push_bind(v);
        }
        if let Some(v) = filter.exam_date {
            qb.push(" AND exam_date = ").push_bind(v);
        }
        if let Some(v) = filter.class_id.as_deref().filter(|s| !s.is_empty()) {
            qb.push(" AND class_id = ").push_bind(v);
        }
        let key = filter.student_key.as_deref().filter(|s| !s.is_empty());
        let keys: Vec<&String> = filter
            .student_keys
            .iter()
            .filter(|s| !s.trim().is_empty())
            .collect();
        if let Some(k) = key.filter(|_| !keys.is_empty()) {
            // 兼容 sqlx 0.8：IN 列表逐项 push_bind
            qb.push(" AND (student_key = ")
                .push_bind(k)
                .push(" OR student_key IN (");
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    qb.push(", ");
                }
                qb.push_bind(*k);
            }
            qb.push("))");
        } else if let Some(k) = key {
            qb.push(" AND student_key = ").push_bind(k);
        } else if !keys.is_empty() {
            qb.push(" AND student_key IN (");
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    qb.push(", ");
                }
                qb.push_bind(*k);
            }
            qb.push(")");
        }
        qb.push(" ORDER BY exam_date ASC, id ASC LIMIT ")
            .push_bind(limit);
        let rows = qb.build().fetch_all(&self.pool).await.map_err(map_err)?;
        rows.into_iter().map(row_to_grade).collect()
    }

    async fn resolve_course_student_class(
        &self,
        course_id: &str,
        student_key: &str,
    ) -> DomainResult<Option<StudentClassSnapshot>> {
        // 学生键与 student.student_no 同规则归一化（去空格、转小写）
        let key = student_key.trim().to_lowercase();
        if key.is_empty() {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT sc.id AS class_id, sc.class_name, sc.school_id
               FROM course_class cc
               JOIN school_class sc ON sc.id = cc.class_id AND sc.status = 'active'
               JOIN class_member cm ON cm.class_id = sc.id AND cm.status = 'active'
               JOIN student s ON s.id = cm.student_id
              WHERE cc.course_id = ? AND LOWER(TRIM(s.student_no)) = ?
              ORDER BY (sc.class_type = 'homeroom') DESC, sc.created_at ASC
              LIMIT 1",
        )
        .bind(course_id)
        .bind(&key)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        match row {
            Some(r) => Ok(Some(StudentClassSnapshot {
                class_id: r.try_get("class_id").map_err(map_err)?,
                class_name: r.try_get("class_name").map_err(map_err)?,
                school_id: r.try_get("school_id").map_err(map_err)?,
            })),
            None => Ok(None),
        }
    }
}

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::account_closure::{AccountClosureRequest, AccountDataSummary, PendingFileCleanup};
use domain::account_closure_port::AccountClosureRepository;
use domain::error::{DomainError, DomainResult};
use domain::user::UserId;
use sqlx::mysql::{MySqlConnection, MySqlRow};
use sqlx::{MySqlPool, Row};

pub struct MySqlAccountClosureRepository {
    pool: MySqlPool,
}

impl MySqlAccountClosureRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn time(value: Option<NaiveDateTime>) -> Option<DateTime<Utc>> {
    value.map(|t| DateTime::from_naive_utc_and_offset(t, Utc))
}

fn request(row: &MySqlRow) -> DomainResult<AccountClosureRequest> {
    Ok(AccountClosureRequest {
        id: row.try_get("id").map_err(map_err)?,
        user_id: row.try_get("user_id").map_err(map_err)?,
        real_name: row.try_get("real_name").map_err(map_err)?,
        reason: row.try_get("reason").map_err(map_err)?,
        status: row.try_get("status").map_err(map_err)?,
        created_at: time(row.try_get("created_at").map_err(map_err)?)
            .ok_or_else(|| DomainError::internal("注销申请缺少创建时间"))?,
        reviewed_at: time(row.try_get("reviewed_at").map_err(map_err)?),
        review_note: row.try_get("review_note").map_err(map_err)?,
    })
}

const REQUEST_SELECT: &str = "SELECT r.id, r.user_id, u.real_name, r.reason, r.status,
    r.created_at, r.reviewed_at, r.review_note
    FROM teacher_account_closure_request r
    JOIN `user` u ON u.user_id = r.user_id";

#[async_trait]
impl AccountClosureRepository for MySqlAccountClosureRepository {
    async fn request_closure(
        &self,
        user_id: &UserId,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<AccountClosureRequest> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let existing: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM teacher_account_closure_request
             WHERE user_id = ? AND status = 'PENDING' ORDER BY id DESC LIMIT 1 FOR UPDATE",
        )
        .bind(user_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let id = if let Some(id) = existing {
            id
        } else {
            let result = sqlx::query(
                "INSERT INTO teacher_account_closure_request
                 (user_id, reason, status, created_at) VALUES (?, ?, 'PENDING', ?)",
            )
            .bind(user_id.as_str())
            .bind(reason)
            .bind(now.naive_utc())
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
            result.last_insert_id()
        };
        tx.commit().await.map_err(map_err)?;
        self.my_requests(user_id)
            .await?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| DomainError::internal("注销申请写入后读取失败"))
    }

    async fn my_requests(&self, user_id: &UserId) -> DomainResult<Vec<AccountClosureRequest>> {
        let rows = sqlx::query(&format!(
            "{REQUEST_SELECT} WHERE r.user_id = ? ORDER BY r.id DESC LIMIT 20"
        ))
        .bind(user_id.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.iter().map(request).collect()
    }

    async fn find_request(&self, request_id: u64) -> DomainResult<Option<AccountClosureRequest>> {
        let row: Option<MySqlRow> = sqlx::query(&format!("{REQUEST_SELECT} WHERE r.id = ?"))
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.as_ref().map(request).transpose()
    }

    async fn list_requests(
        &self,
        status: Option<&str>,
        school: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<AccountClosureRequest>> {
        let rows = sqlx::query(&format!(
            "{REQUEST_SELECT} WHERE (? IS NULL OR r.status = ?)
             AND (? IS NULL OR u.school = ?) ORDER BY r.id DESC LIMIT ?"
        ))
        .bind(status)
        .bind(status)
        .bind(school)
        .bind(school)
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        rows.iter().map(request).collect()
    }

    async fn reject_request(
        &self,
        request_id: u64,
        reviewer: &str,
        note: Option<&str>,
        now: DateTime<Utc>,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM teacher_account_closure_request WHERE id = ? FOR UPDATE",
        )
        .bind(request_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let status = status.ok_or(DomainError::NotFound)?;
        if status != "PENDING" {
            return Err(DomainError::conflict("该注销申请已经处理"));
        }
        sqlx::query(
            "UPDATE teacher_account_closure_request
             SET status='REJECTED', reviewed_by=?, reviewed_at=?, review_note=? WHERE id=?",
        )
        .bind(reviewer)
        .bind(now.naive_utc())
        .bind(note)
        .bind(request_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn approve_and_cleanup(
        &self,
        request_id: u64,
        reviewer: &str,
        note: Option<&str>,
        now: DateTime<Utc>,
    ) -> DomainResult<AccountDataSummary> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let row: Option<MySqlRow> = sqlx::query(
            "SELECT user_id, status FROM teacher_account_closure_request WHERE id = ? FOR UPDATE",
        )
        .bind(request_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let row = row.ok_or(DomainError::NotFound)?;
        let status: String = row.try_get("status").map_err(map_err)?;
        if status != "PENDING" {
            return Err(DomainError::conflict("该注销申请已经处理"));
        }
        let user_id: String = row.try_get("user_id").map_err(map_err)?;
        let closed: Option<i8> =
            sqlx::query_scalar("SELECT account_closed FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(&user_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_err)?;
        if closed.ok_or(DomainError::NotFound)? != 0 {
            return Err(DomainError::conflict("该账号已注销"));
        }
        let summary = cleanup_tx(&mut tx, &user_id, now).await?;
        sqlx::query(
            "UPDATE teacher_account_closure_request
             SET status='APPROVED', reviewed_by=?, reviewed_at=?, review_note=? WHERE id=?",
        )
        .bind(reviewer)
        .bind(now.naive_utc())
        .bind(note)
        .bind(request_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(summary)
    }

    async fn close_and_cleanup(
        &self,
        user_id: &UserId,
        reviewer: &str,
        reason: &str,
        now: DateTime<Utc>,
    ) -> DomainResult<AccountDataSummary> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let closed: Option<i8> =
            sqlx::query_scalar("SELECT account_closed FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(user_id.as_str())
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_err)?;
        if closed.ok_or(DomainError::NotFound)? != 0 {
            return Err(DomainError::conflict("该账号已注销"));
        }
        let request_id: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM teacher_account_closure_request
             WHERE user_id=? AND status='PENDING' ORDER BY id DESC LIMIT 1 FOR UPDATE",
        )
        .bind(user_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let request_id = if let Some(id) = request_id {
            id
        } else {
            let result = sqlx::query(
                "INSERT INTO teacher_account_closure_request
                 (user_id, reason, status, created_at) VALUES (?, ?, 'PENDING', ?)",
            )
            .bind(user_id.as_str())
            .bind(reason)
            .bind(now.naive_utc())
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
            result.last_insert_id()
        };
        let summary = cleanup_tx(&mut tx, user_id.as_str(), now).await?;
        sqlx::query(
            "UPDATE teacher_account_closure_request
             SET status='APPROVED', reviewed_by=?, reviewed_at=?, review_note='平台管理员直接注销'
             WHERE id=?",
        )
        .bind(reviewer)
        .bind(now.naive_utc())
        .bind(request_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(summary)
    }

    async fn claim_pending_file(&self) -> DomainResult<Option<PendingFileCleanup>> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let row: Option<MySqlRow> = sqlx::query(
            "SELECT id, user_id, stored_path FROM account_file_cleanup
             WHERE deleted_at IS NULL ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let item = PendingFileCleanup {
            id: row.try_get("id").map_err(map_err)?,
            user_id: row.try_get("user_id").map_err(map_err)?,
            path: row.try_get("stored_path").map_err(map_err)?,
        };
        sqlx::query("UPDATE account_file_cleanup SET attempts=attempts+1 WHERE id=?")
            .bind(item.id)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;
        Ok(Some(item))
    }

    async fn complete_pending_file(&self, id: u64) -> DomainResult<()> {
        sqlx::query("DELETE FROM account_file_cleanup WHERE id=?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn fail_pending_file(&self, id: u64, error: &str) -> DomainResult<()> {
        sqlx::query("UPDATE account_file_cleanup SET last_error=? WHERE id=?")
            .bind(error.chars().take(500).collect::<String>())
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn data_summary(&self, user_id: &UserId) -> DomainResult<AccountDataSummary> {
        let uid = user_id.as_str();
        let count = |table: &str, column: &str| {
            format!("SELECT COUNT(*) FROM `{table}` WHERE `{column}` = ?")
        };
        let courses: i64 = sqlx::query_scalar(&count("course", "teacher_id"))
            .bind(uid)
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;
        let course_files: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM course_file f JOIN course c ON c.course_id = f.course_id
             WHERE c.teacher_id = ?",
        )
        .bind(uid)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        let exams: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM course_exam e JOIN course c ON c.course_id = e.course_id
             WHERE c.teacher_id = ?",
        )
        .bind(uid)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        let programming_problems: i64 =
            sqlx::query_scalar(&count("programming_problem", "creator_id"))
                .bind(uid)
                .fetch_one(&self.pool)
                .await
                .map_err(map_err)?;
        let certificates: i64 = sqlx::query_scalar(&count("teacher_certificate", "teacher_id"))
            .bind(uid)
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;
        let schedules: i64 = sqlx::query_scalar(&count("teacher_schedule", "teacher_id"))
            .bind(uid)
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;
        let suggestions: i64 = sqlx::query_scalar(&count("teacher_suggestion", "teacher_id"))
            .bind(uid)
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;
        let active_sessions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM user_session WHERE user_id = ? AND revoked_at IS NULL",
        )
        .bind(uid)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        let rows: Vec<MySqlRow> = sqlx::query(
            "SELECT stored_path FROM course_file f JOIN course c ON c.course_id = f.course_id
             WHERE c.teacher_id = ? UNION SELECT stored_path FROM teacher_certificate
             WHERE teacher_id = ? UNION SELECT stored_path FROM teacher_schedule
             WHERE teacher_id = ? UNION SELECT stored_path FROM teacher_theme WHERE teacher_id = ?",
        )
        .bind(uid)
        .bind(uid)
        .bind(uid)
        .bind(uid)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        let files_to_delete = rows
            .iter()
            .filter_map(|r| r.try_get("stored_path").ok())
            .collect();
        Ok(AccountDataSummary {
            courses,
            course_files,
            exams,
            programming_problems,
            certificates,
            schedules,
            suggestions,
            active_sessions,
            files_to_delete,
        })
    }
}

/// 所有数据库清理与注销审批共用一个事务；调用方已锁目标 user 行。
async fn cleanup_tx(
    tx: &mut MySqlConnection,
    uid: &str,
    now: DateTime<Utc>,
) -> DomainResult<AccountDataSummary> {
    let files: Vec<String> = sqlx::query_scalar(
            "SELECT stored_path FROM course_file f JOIN course c ON c.course_id=f.course_id WHERE c.teacher_id=?
             UNION SELECT stored_path FROM teacher_certificate WHERE teacher_id=?
             UNION SELECT stored_path FROM teacher_schedule WHERE teacher_id=?
             UNION SELECT stored_path FROM teacher_theme WHERE teacher_id=?",
        )
        .bind(uid)
        .bind(uid)
        .bind(uid)
        .bind(uid)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_err)?;
    for path in &files {
        sqlx::query(
            "INSERT INTO account_file_cleanup (user_id, stored_path, created_at) VALUES (?, ?, ?)",
        )
        .bind(uid)
        .bind(path)
        .bind(now.naive_utc())
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
    }
    let summary = AccountDataSummary {
        files_to_delete: files,
        ..AccountDataSummary::default()
    };
    // 先清除该账号作为审批人的引用，保留审批历史供审计。
    sqlx::query("UPDATE teacher_account_closure_request SET reviewed_by=NULL WHERE reviewed_by=?")
        .bind(uid)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
    sqlx::query("UPDATE teacher_subject_application SET reviewed_by=NULL WHERE reviewed_by=?")
        .bind(uid)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
    sqlx::query("UPDATE school_admin_application SET reviewed_by=NULL WHERE reviewed_by=?")
        .bind(uid)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
    sqlx::query("UPDATE intern_account_request SET reviewed_by=NULL WHERE reviewed_by=?")
        .bind(uid)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
    // 只删当前拥有的课程；已成功转让的课程 teacher_id 已变更，保留。
    let steps: [&str; 16] = [
            "DELETE s FROM programming_submission s JOIN course c ON c.course_id=s.course_id WHERE c.teacher_id=?",
            "DELETE l FROM course_discussion_like l JOIN course c ON c.course_id=l.course_id WHERE c.teacher_id=?",
            "DELETE d FROM course_discussion d JOIN course c ON c.course_id=d.course_id WHERE c.teacher_id=?",
            "DELETE a FROM deck_answer a JOIN course c ON c.course_id=a.course_id WHERE c.teacher_id=?",
            "DELETE s FROM class_session s JOIN course c ON c.course_id=s.course_id WHERE c.teacher_id=?",
            "DELETE cc FROM course_class cc JOIN course c ON c.course_id=cc.course_id WHERE c.teacher_id=?",
            "DELETE es FROM course_exam_submission es JOIN course_exam e ON e.exam_id=es.exam_id JOIN course c ON c.course_id=e.course_id WHERE c.teacher_id=?",
            "DELETE e FROM course_exam e JOIN course c ON c.course_id=e.course_id WHERE c.teacher_id=?",
            "DELETE cs FROM course_student cs JOIN course c ON c.course_id=cs.course_id WHERE c.teacher_id=?",
            "DELETE m FROM course_material m JOIN course c ON c.course_id=m.course_id WHERE c.teacher_id=?",
            "DELETE l FROM course_lesson l JOIN course c ON c.course_id=l.course_id WHERE c.teacher_id=?",
            "DELETE f FROM course_file f JOIN course c ON c.course_id=f.course_id WHERE c.teacher_id=?",
            "DELETE FROM course WHERE teacher_id=?",
            "DELETE FROM teacher_schedule WHERE teacher_id=?",
            "DELETE FROM teacher_certificate WHERE teacher_id=?",
            "DELETE FROM teacher_theme WHERE teacher_id=?",
        ];
    for sql in steps {
        sqlx::query(sql)
            .bind(uid)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
    }
    sqlx::query("DELETE FROM course_transfer WHERE from_teacher=? OR to_teacher=?")
        .bind(uid)
        .bind(uid)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
    let account_steps: [&str; 36] = [
            "DELETE FROM network_access_rules WHERE teacher_id=?",
            "DELETE FROM network_control_config WHERE teacher_id=?",
            "DELETE FROM platform_teacher_identity WHERE platform_teacher_id=?",
            "DELETE FROM platform_account_oj_identity WHERE platform_user_id=?",
            "UPDATE school_class SET owner_id=NULL WHERE owner_id=?",
            "DELETE pc FROM programming_course_assignment pc JOIN programming_problem p ON p.problem_id=pc.problem_id WHERE p.creator_id=?",
            "DELETE tc FROM programming_test_case tc JOIN programming_problem p ON p.problem_id=tc.problem_id WHERE p.creator_id=?",
            "DELETE FROM programming_submission WHERE problem_id IN (SELECT problem_id FROM programming_problem WHERE creator_id=?)",
            "DELETE FROM programming_problem WHERE creator_id=?",
            "DELETE FROM user_session WHERE user_id=?",
            "DELETE FROM teacher_ai_config WHERE teacher_id=?",
            "DELETE FROM teacher_suggestion WHERE teacher_id=?",
            "DELETE FROM teacher_subject_qualification WHERE teacher_id=?",
            "DELETE FROM teacher_subject_application WHERE teacher_id=?",
            "DELETE FROM teacher_platform_capability WHERE teacher_id=?",
            "DELETE FROM platform_capability_audit WHERE teacher_id=?",
            "DELETE sa FROM school_admin_application_audit sa JOIN school_admin_application a ON a.application_id=sa.application_id WHERE a.user_id=?",
            "DELETE FROM school_admin_application WHERE user_id=?",
            "DELETE FROM school_member_role WHERE user_id=?",
            "DELETE FROM school_admin_capability WHERE user_id=?",
            "DELETE FROM school_admin_capability_audit WHERE user_id=?",
            "DELETE FROM school_admin_capability_audit WHERE actor_id=?",
            "DELETE sa FROM school_member_role_audit sa JOIN user_school_member m ON m.school_id=sa.school_id AND m.user_id=sa.user_id WHERE m.user_id=?",
            "DELETE FROM user_school_member WHERE user_id=?",
            "UPDATE teacher_subject_application SET reviewed_by=NULL WHERE reviewed_by=?",
            "DELETE FROM platform_capability_audit WHERE actor_id=?",
            "DELETE FROM teacher_platform_capability WHERE granted_by=?",
            "DELETE FROM teacher_subject_qualification WHERE granted_by=?",
            "DELETE FROM platform_account_oj_identity WHERE mapped_by=?",
            "DELETE FROM platform_teacher_identity WHERE mapped_by=?",
            "DELETE FROM platform_student_roster_identity WHERE mapped_by=?",
            "DELETE FROM student_import WHERE teacher_id=?",
            "DELETE FROM platform_student_roster_identity_audit WHERE actor_id=?",
            "DELETE FROM notification WHERE user_id=?",
            "DELETE FROM email_code WHERE email=(SELECT email FROM `user` WHERE user_id=?)",
            // 保留不可登录的匿名壳行以维持历史引用；不保留姓名、学校、邮箱和密码。
            "UPDATE `user` SET account_closed=1, real_name='', school='', email=NULL, email_verified=0,
             password='CLOSED', must_change_pwd=0, pwd_fail_count=0, locked_until=NULL,
             active_session_id='revoked', active_session_at=NULL WHERE user_id=?",
        ];
    for sql in account_steps {
        sqlx::query(sql)
            .bind(uid)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
    }
    Ok(summary)
}

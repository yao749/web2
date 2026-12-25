use async_trait::async_trait;
use domain::{
    error::{DomainError, DomainResult},
    platform_capability::{
        PlatformCapability, TeacherCapabilityGrant, TeacherSubjectApplication,
        TeacherSubjectQualification,
    },
    platform_capability_port::PlatformCapabilityRepository,
};
use sqlx::{MySqlPool, Row};

#[derive(Clone)]
pub struct MySqlPlatformCapabilityRepository {
    pool: MySqlPool,
}

impl MySqlPlatformCapabilityRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
    fn err(e: sqlx::Error) -> DomainError {
        tracing::error!("Platform capability database operation failed: {e}");
        match e {
            sqlx::Error::RowNotFound => DomainError::NotFound,
            _ => {
                DomainError::internal("教师能力授权操作失败，请确认迁移 0032、0040 已经审阅并执行")
            }
        }
    }

    async fn list_subject_applications(
        &self,
        where_sql: &str,
        value: &str,
    ) -> DomainResult<Vec<TeacherSubjectApplication>> {
        let sql = format!("SELECT a.application_id, a.school_id, s.name AS school_name, a.teacher_id, a.subject, a.reason, a.status, COALESCE(a.review_note,'') AS review_note, a.created_at FROM teacher_subject_application a JOIN school s ON s.school_id=a.school_id WHERE {where_sql} ORDER BY a.application_id DESC");
        let rows = sqlx::query(&sql)
            .bind(value)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::err)?;
        rows.into_iter()
            .map(|r| {
                Ok(TeacherSubjectApplication {
                    application_id: r.try_get("application_id").map_err(Self::err)?,
                    school_id: r.try_get("school_id").map_err(Self::err)?,
                    school_name: r.try_get("school_name").map_err(Self::err)?,
                    teacher_id: r.try_get("teacher_id").map_err(Self::err)?,
                    subject: r.try_get("subject").map_err(Self::err)?,
                    reason: r.try_get("reason").map_err(Self::err)?,
                    status: r.try_get("status").map_err(Self::err)?,
                    review_note: r.try_get("review_note").map_err(Self::err)?,
                    created_at: r.try_get("created_at").map_err(Self::err)?,
                })
            })
            .collect()
    }

    async fn set_school_subject_tx(
        tx: &mut sqlx::MySqlConnection,
        school_id: &str,
        teacher_id: &str,
        subject: &str,
        qualified: bool,
        actor_id: &str,
    ) -> DomainResult<()> {
        let valid: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM `user` u JOIN user_school_member m ON m.user_id=u.user_id AND m.status='active' JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id AND r.role_key='teacher' AND r.status='active' JOIN school s ON s.school_id=m.school_id AND s.status='active' WHERE u.user_id=? AND CAST(u.role AS CHAR)='TEACHER' AND m.school_id=?")
            .bind(teacher_id).bind(school_id).fetch_one(&mut *tx).await.map_err(Self::err)?;
        if valid == 0 {
            return Err(DomainError::Forbidden);
        }
        if qualified {
            sqlx::query("INSERT INTO teacher_subject_qualification (school_id, teacher_id, subject, granted_by) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE granted_by=VALUES(granted_by), granted_at=CURRENT_TIMESTAMP")
                .bind(school_id).bind(teacher_id).bind(subject).bind(actor_id).execute(&mut *tx).await.map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'GRANT_SCHOOL_SUBJECT', CONCAT(?, ':', ?))")
                .bind(actor_id).bind(teacher_id).bind(school_id).bind(subject).execute(&mut *tx).await.map_err(Self::err)?;
        } else {
            sqlx::query("DELETE FROM teacher_subject_qualification WHERE school_id=? AND teacher_id=? AND subject=?")
                .bind(school_id).bind(teacher_id).bind(subject).execute(&mut *tx).await.map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'REVOKE_SCHOOL_SUBJECT', CONCAT(?, ':', ?))")
                .bind(actor_id).bind(teacher_id).bind(school_id).bind(subject).execute(&mut *tx).await.map_err(Self::err)?;
        }
        Ok(())
    }
}

#[async_trait]
impl PlatformCapabilityRepository for MySqlPlatformCapabilityRepository {
    async fn list_catalog(&self) -> DomainResult<Vec<PlatformCapability>> {
        let rows = sqlx::query("SELECT capability_key, title FROM platform_capability_catalog WHERE enabled=1 ORDER BY capability_key")
            .fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter()
            .map(|r| {
                Ok(PlatformCapability {
                    key: r.try_get("capability_key").map_err(Self::err)?,
                    title: r.try_get("title").map_err(Self::err)?,
                })
            })
            .collect()
    }

    async fn list_teacher_grants(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherCapabilityGrant>> {
        let rows = sqlx::query("SELECT teacher_id, capability_key, granted_by, granted_at FROM teacher_platform_capability WHERE teacher_id=? ORDER BY capability_key")
            .bind(teacher_id).fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter()
            .map(|r| {
                Ok(TeacherCapabilityGrant {
                    teacher_id: r.try_get("teacher_id").map_err(Self::err)?,
                    capability_key: r.try_get("capability_key").map_err(Self::err)?,
                    granted_by: r.try_get("granted_by").map_err(Self::err)?,
                    granted_at: r.try_get("granted_at").map_err(Self::err)?,
                })
            })
            .collect()
    }

    async fn list_teacher_subjects(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectQualification>> {
        let rows = sqlx::query("SELECT teacher_id, subject, granted_by, granted_at, COALESCE(school_id,'') AS school_id FROM teacher_subject_qualification WHERE teacher_id=? ORDER BY subject")
            .bind(teacher_id).fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter()
            .map(|r| {
                Ok(TeacherSubjectQualification {
                    teacher_id: r.try_get("teacher_id").map_err(Self::err)?,
                    subject: r.try_get("subject").map_err(Self::err)?,
                    school_id: r
                        .try_get::<String, _>("school_id")
                        .map_err(Self::err)
                        .ok()
                        .filter(|s| !s.is_empty()),
                    granted_by: r.try_get("granted_by").map_err(Self::err)?,
                    granted_at: r.try_get("granted_at").map_err(Self::err)?,
                })
            })
            .collect()
    }

    async fn submit_subject_application(
        &self,
        teacher_id: &str,
        school_id: &str,
        subject: &str,
        reason: &str,
    ) -> DomainResult<i64> {
        let result = sqlx::query("INSERT INTO teacher_subject_application (school_id, teacher_id, subject, reason) SELECT ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM user_school_member m JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id AND r.role_key='teacher' AND r.status='active' WHERE m.school_id=? AND m.user_id=? AND m.status='active')")
            .bind(school_id).bind(teacher_id).bind(subject).bind(reason).bind(school_id).bind(teacher_id)
            .execute(&self.pool).await.map_err(Self::err)?;
        if result.rows_affected() == 0 {
            return Err(DomainError::Forbidden);
        }
        Ok(result.last_insert_id() as i64)
    }

    async fn list_my_subject_applications(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectApplication>> {
        self.list_subject_applications("a.teacher_id=?", teacher_id)
            .await
    }

    async fn list_school_subject_applications(
        &self,
        school_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectApplication>> {
        self.list_subject_applications("a.school_id=?", school_id)
            .await
    }

    async fn review_subject_application(
        &self,
        application_id: i64,
        school_id: &str,
        reviewer_id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let row = sqlx::query("SELECT teacher_id, subject, status FROM teacher_subject_application WHERE application_id=? AND school_id=? FOR UPDATE")
            .bind(application_id).bind(school_id).fetch_optional(&mut *tx).await.map_err(Self::err)?.ok_or(DomainError::NotFound)?;
        let status: String = row.try_get("status").map_err(Self::err)?;
        if status != "pending" {
            return Err(DomainError::conflict("申请已处理"));
        }
        let teacher_id: String = row.try_get("teacher_id").map_err(Self::err)?;
        let subject: String = row.try_get("subject").map_err(Self::err)?;
        if approve {
            Self::set_school_subject_tx(
                &mut tx,
                school_id,
                &teacher_id,
                &subject,
                true,
                reviewer_id,
            )
            .await?;
        }
        sqlx::query("UPDATE teacher_subject_application SET status=?, reviewed_by=?, review_note=?, reviewed_at=CURRENT_TIMESTAMP WHERE application_id=? AND school_id=? AND status='pending'")
            .bind(if approve { "approved" } else { "rejected" }).bind(reviewer_id).bind(note).bind(application_id).bind(school_id).execute(&mut *tx).await.map_err(Self::err)?;
        tx.commit().await.map_err(Self::err)
    }

    async fn set_school_subject(
        &self,
        school_id: &str,
        teacher_id: &str,
        subject: &str,
        qualified: bool,
        actor_id: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        Self::set_school_subject_tx(&mut tx, school_id, teacher_id, subject, qualified, actor_id)
            .await?;
        tx.commit().await.map_err(Self::err)
    }

    async fn list_school_teacher_subjects(
        &self,
        school_id: &str,
        teacher_id: &str,
    ) -> DomainResult<Vec<TeacherSubjectQualification>> {
        let rows = sqlx::query("SELECT teacher_id, subject, granted_by, granted_at, school_id FROM teacher_subject_qualification WHERE school_id=? AND teacher_id=? ORDER BY subject")
            .bind(school_id).bind(teacher_id).fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter()
            .map(|r| {
                Ok(TeacherSubjectQualification {
                    teacher_id: r.try_get("teacher_id").map_err(Self::err)?,
                    subject: r.try_get("subject").map_err(Self::err)?,
                    school_id: Some(r.try_get::<String, _>("school_id").map_err(Self::err)?),
                    granted_by: r.try_get("granted_by").map_err(Self::err)?,
                    granted_at: r.try_get("granted_at").map_err(Self::err)?,
                })
            })
            .collect()
    }

    async fn has_subject(&self, teacher_id: &str, subject: &str) -> DomainResult<bool> {
        let exists: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM teacher_subject_qualification q JOIN `user` u ON u.user_id=q.teacher_id WHERE q.teacher_id=? AND q.subject=? AND CAST(u.role AS CHAR)='TEACHER' AND CAST(u.approval_status AS CHAR)='APPROVED' AND (q.school_id IS NULL OR EXISTS (SELECT 1 FROM user_school_member m JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id AND r.role_key='teacher' AND r.status='active' JOIN school s ON s.school_id=m.school_id AND s.status='active' WHERE m.school_id=q.school_id AND m.user_id=q.teacher_id AND m.status='active')))")
            .bind(teacher_id).bind(subject).fetch_one(&self.pool).await.map_err(Self::err)?;
        Ok(exists != 0)
    }

    async fn set_capability(
        &self,
        teacher_id: &str,
        capability_key: &str,
        granted: bool,
        actor: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        // 锁定教师记录，使资格撤销与能力授予按同一教师串行化。
        let target =
            sqlx::query("SELECT role, approval_status FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(teacher_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(Self::err)?
                .ok_or(DomainError::NotFound)?;
        if target.try_get::<String, _>("role").map_err(Self::err)? != "TEACHER" {
            return Err(DomainError::Forbidden);
        }
        if granted {
            let valid: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM platform_capability_catalog WHERE capability_key=? AND enabled=1")
                .bind(capability_key).fetch_one(&mut *tx).await.map_err(Self::err)?;
            if valid == 0 {
                return Err(DomainError::NotFound);
            }
            if target
                .try_get::<String, _>("approval_status")
                .map_err(Self::err)?
                != "APPROVED"
            {
                return Err(DomainError::Forbidden);
            }
            if capability_key == "programming" {
                let qualified: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM teacher_subject_qualification WHERE teacher_id=? AND subject='信息技术' AND (school_id IS NULL OR (school_id IS NOT NULL AND EXISTS (SELECT 1 FROM user_school_member m JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id AND r.role_key='teacher' AND r.status='active' JOIN school s ON s.school_id=m.school_id AND s.status='active' WHERE m.school_id=teacher_subject_qualification.school_id AND m.user_id=teacher_subject_qualification.teacher_id AND m.status='active')))")
                    .bind(teacher_id).fetch_one(&mut *tx).await.map_err(Self::err)?;
                if qualified == 0 {
                    return Err(DomainError::invalid(
                        "请先显式授予信息技术学科资格，再开通编程能力",
                    ));
                }
            }
            sqlx::query("INSERT INTO teacher_platform_capability (teacher_id, capability_key, granted_by) SELECT u.user_id, c.capability_key, ? FROM `user` u JOIN platform_capability_catalog c ON c.capability_key=? AND c.enabled=1 WHERE u.user_id=? AND CAST(u.role AS CHAR)='TEACHER' ON DUPLICATE KEY UPDATE granted_by=VALUES(granted_by), granted_at=CURRENT_TIMESTAMP")
                .bind(actor).bind(capability_key).bind(teacher_id).execute(&mut *tx).await.map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'GRANT_CAPABILITY', ?)")
                .bind(actor).bind(teacher_id).bind(capability_key).execute(&mut *tx).await.map_err(Self::err)?;
        } else {
            sqlx::query(
                "DELETE FROM teacher_platform_capability WHERE teacher_id=? AND capability_key=?",
            )
            .bind(teacher_id)
            .bind(capability_key)
            .execute(&mut *tx)
            .await
            .map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'REVOKE_CAPABILITY', ?)")
                .bind(actor).bind(teacher_id).bind(capability_key).execute(&mut *tx).await.map_err(Self::err)?;
        }
        tx.commit().await.map_err(Self::err)
    }

    async fn set_subject(
        &self,
        teacher_id: &str,
        subject: &str,
        qualified: bool,
        actor: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let target = sqlx::query("SELECT role FROM `user` WHERE user_id=? FOR UPDATE")
            .bind(teacher_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(Self::err)?
            .ok_or(DomainError::NotFound)?;
        if target.try_get::<String, _>("role").map_err(Self::err)? != "TEACHER" {
            return Err(DomainError::Forbidden);
        }
        if qualified {
            sqlx::query("INSERT INTO teacher_subject_qualification (teacher_id, subject, school_id, granted_by) SELECT user_id, ?, NULL, ? FROM `user` WHERE user_id=? AND CAST(role AS CHAR)='TEACHER' ON DUPLICATE KEY UPDATE granted_by=VALUES(granted_by), granted_at=CURRENT_TIMESTAMP")
                .bind(subject).bind(actor).bind(teacher_id).execute(&mut *tx).await.map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'GRANT_SUBJECT', ?)")
                .bind(actor).bind(teacher_id).bind(subject).execute(&mut *tx).await.map_err(Self::err)?;
        } else {
            sqlx::query(
                "DELETE FROM teacher_subject_qualification WHERE teacher_id=? AND subject=? AND school_id IS NULL",
            )
            .bind(teacher_id)
            .bind(subject)
            .execute(&mut *tx)
            .await
            .map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'REVOKE_SUBJECT', ?)")
                .bind(actor).bind(teacher_id).bind(subject).execute(&mut *tx).await.map_err(Self::err)?;
        }
        tx.commit().await.map_err(Self::err)
    }

    async fn resolve_oj_identity(&self, platform_user: &str, role: &str) -> DomainResult<String> {
        let mapped: Option<String> = match role {
            "STUDENT" => sqlx::query_scalar("SELECT u.user_id FROM platform_account_oj_identity a JOIN `user` u ON u.user_id=a.oj_user_id AND u.role='STUDENT' JOIN `user` p ON p.user_id=a.platform_user_id AND p.role='STUDENT' WHERE a.platform_user_id=?")
                .bind(platform_user).fetch_optional(&self.pool).await.map_err(Self::err)?,
            "TEACHER" => sqlx::query_scalar("SELECT u.user_id FROM platform_teacher_identity m JOIN `user` u ON u.user_id=m.oj_user_id WHERE m.platform_teacher_id=? AND CAST(u.role AS CHAR)='TEACHER' AND EXISTS (SELECT 1 FROM teacher_platform_capability g JOIN teacher_subject_qualification q ON q.teacher_id=g.teacher_id AND q.subject='信息技术' AND (q.school_id IS NULL OR EXISTS (SELECT 1 FROM user_school_member m JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id AND r.role_key='teacher' AND r.status='active' JOIN school sc ON sc.school_id=m.school_id AND sc.status='active' WHERE m.school_id=q.school_id AND m.user_id=q.teacher_id AND m.status='active')) WHERE g.teacher_id=m.platform_teacher_id AND g.capability_key='programming')")
                .bind(platform_user).fetch_optional(&self.pool).await.map_err(Self::err)?,
            "ADMIN" => sqlx::query_scalar("SELECT u.user_id FROM platform_account_oj_identity m JOIN `user` u ON u.user_id=m.oj_user_id AND CAST(u.role AS CHAR)='ADMIN' JOIN `user` p ON p.user_id=m.platform_user_id AND CAST(p.role AS CHAR)='ADMIN' WHERE m.platform_user_id=?")
                .bind(platform_user).fetch_optional(&self.pool).await.map_err(Self::err)?,
            _ => None,
        };
        mapped.ok_or(DomainError::Forbidden)
    }

    async fn set_oj_identity(
        &self,
        platform_user: &str,
        oj_user: Option<&str>,
        actor: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        sqlx::query(
            "SELECT user_id FROM `user` WHERE user_id=? AND CAST(role AS CHAR)='ADMIN' FOR UPDATE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::err)?
        .ok_or(DomainError::Forbidden)?;
        let target = sqlx::query("SELECT role FROM `user` WHERE user_id=? FOR UPDATE")
            .bind(platform_user)
            .fetch_optional(&mut *tx)
            .await
            .map_err(Self::err)?
            .ok_or(DomainError::NotFound)?;
        let role: String = target.try_get("role").map_err(Self::err)?;
        if let Some(oj_user) = oj_user {
            let oj = sqlx::query("SELECT role FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(oj_user)
                .fetch_optional(&mut *tx)
                .await
                .map_err(Self::err)?
                .ok_or(DomainError::NotFound)?;
            if oj.try_get::<String, _>("role").map_err(Self::err)? != role {
                return Err(DomainError::invalid("平台账号与 OJ 账号角色必须一致"));
            }
            let table = if role == "TEACHER" {
                "platform_teacher_identity"
            } else if role == "STUDENT" || role == "ADMIN" {
                "platform_account_oj_identity"
            } else {
                return Err(DomainError::Forbidden);
            };
            let sql = if table == "platform_teacher_identity" {
                "INSERT INTO platform_teacher_identity (platform_teacher_id, oj_user_id, mapped_by) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE oj_user_id=VALUES(oj_user_id), mapped_by=VALUES(mapped_by), mapped_at=CURRENT_TIMESTAMP"
            } else {
                "INSERT INTO platform_account_oj_identity (platform_user_id, oj_user_id, mapped_by) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE oj_user_id=VALUES(oj_user_id), mapped_by=VALUES(mapped_by), mapped_at=CURRENT_TIMESTAMP"
            };
            sqlx::query(sql)
                .bind(platform_user)
                .bind(oj_user)
                .bind(actor)
                .execute(&mut *tx)
                .await
                .map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'MAP_OJ_IDENTITY', ?)").bind(actor).bind(platform_user).bind(oj_user).execute(&mut *tx).await.map_err(Self::err)?;
        } else {
            sqlx::query("DELETE FROM platform_teacher_identity WHERE platform_teacher_id=?")
                .bind(platform_user)
                .execute(&mut *tx)
                .await
                .map_err(Self::err)?;
            sqlx::query("DELETE FROM platform_account_oj_identity WHERE platform_user_id=?")
                .bind(platform_user)
                .execute(&mut *tx)
                .await
                .map_err(Self::err)?;
            sqlx::query("INSERT INTO platform_capability_audit (actor_id, teacher_id, action, target_key) VALUES (?, ?, 'UNMAP_OJ_IDENTITY', 'explicit-unmap')").bind(actor).bind(platform_user).execute(&mut *tx).await.map_err(Self::err)?;
        }
        tx.commit().await.map_err(Self::err)
    }

    async fn list_oj_identity(&self, platform_user: &str) -> DomainResult<Option<String>> {
        sqlx::query_scalar("SELECT oj_user_id FROM platform_teacher_identity WHERE platform_teacher_id=? UNION ALL SELECT oj_user_id FROM platform_account_oj_identity WHERE platform_user_id=?")
            .bind(platform_user).bind(platform_user).fetch_optional(&self.pool).await.map_err(Self::err)
    }

    async fn grant_for(&self, teacher_id: &str, capability_key: &str) -> DomainResult<bool> {
        let exists: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM teacher_platform_capability g JOIN platform_capability_catalog c ON c.capability_key=g.capability_key AND c.enabled=1 JOIN `user` u ON u.user_id=g.teacher_id WHERE g.teacher_id=? AND g.capability_key=? AND CAST(u.role AS CHAR)='TEACHER' AND CAST(u.approval_status AS CHAR)='APPROVED' AND (g.capability_key<>'programming' OR EXISTS (SELECT 1 FROM teacher_subject_qualification s WHERE s.teacher_id=g.teacher_id AND s.subject='信息技术' AND (s.school_id IS NULL OR EXISTS (SELECT 1 FROM user_school_member m JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id AND r.role_key='teacher' AND r.status='active' JOIN school sc ON sc.school_id=m.school_id AND sc.status='active' WHERE m.school_id=s.school_id AND m.user_id=s.teacher_id AND m.status='active')))))")
            .bind(teacher_id).bind(capability_key).fetch_one(&self.pool).await.map_err(Self::err)?;
        Ok(exists != 0)
    }
}

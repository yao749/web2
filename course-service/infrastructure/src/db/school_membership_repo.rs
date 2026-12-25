use async_trait::async_trait;
use domain::error::{DomainError, DomainResult};
use domain::school::School;
use domain::school_membership::{SchoolId, SchoolMembership, SchoolRole, MAX_SCHOOL_ADMINS};
use domain::school_membership_port::{
    SchoolAdminApplication, SchoolAdminApplicationStatus, SchoolMembershipRepository,
};
use sqlx::{MySqlPool, Row};

pub struct MySqlSchoolMembershipRepository {
    pool: MySqlPool,
}

impl MySqlSchoolMembershipRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }

    fn err(e: sqlx::Error) -> DomainError {
        tracing::error!("School membership repository failed: {e}");
        DomainError::internal("学校成员操作失败")
    }
}

#[async_trait]
impl SchoolMembershipRepository for MySqlSchoolMembershipRepository {
    async fn find_school(&self, school_id: &SchoolId) -> DomainResult<Option<School>> {
        let row = sqlx::query("SELECT school_id, name, status FROM school WHERE school_id=?")
            .bind(school_id.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(Self::err)?;
        let Some(row) = row else { return Ok(None) };
        let name: String = row.try_get("name").map_err(Self::err)?;
        let status: String = row.try_get("status").map_err(Self::err)?;
        Ok(Some(School::restore(school_id.clone(), name, &status)?))
    }

    async fn list_schools(&self) -> DomainResult<Vec<School>> {
        let rows = sqlx::query("SELECT school_id, name, status FROM school ORDER BY school_id")
            .fetch_all(&self.pool)
            .await
            .map_err(Self::err)?;
        rows.into_iter()
            .map(|row| {
                let id: String = row.try_get("school_id").map_err(Self::err)?;
                let name: String = row.try_get("name").map_err(Self::err)?;
                let status: String = row.try_get("status").map_err(Self::err)?;
                School::restore(SchoolId::new(id)?, name, &status)
            })
            .collect()
    }

    async fn insert_school(&self, school: &School) -> DomainResult<()> {
        let result = sqlx::query("INSERT INTO school(school_id,name,status) VALUES(?,?,'active')")
            .bind(school.id().as_str())
            .bind(school.name())
            .execute(&self.pool)
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
                Err(DomainError::conflict("学校编号或名称已存在"))
            }
            Err(e) => Err(Self::err(e)),
        }
    }

    async fn user_exists(&self, user_id: &str) -> DomainResult<bool> {
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM `user` WHERE user_id=?")
            .bind(user_id)
            .fetch_one(&self.pool)
            .await
            .map_err(Self::err)?;
        Ok(exists > 0)
    }

    async fn add_member(&self, school_id: &SchoolId, user_id: &str) -> DomainResult<()> {
        // Platform-admin-driven enrollment is an explicit activation. Leaving the
        // member `pending` would make the subsequent role grant (including
        // appointing a school admin) impossible: change_role only accepts active
        // members. `pending` stays available in the schema for future approval flows.
        let result = sqlx::query(
            "INSERT INTO user_school_member(school_id,user_id,status) VALUES(?,?,'active')",
        )
        .bind(school_id.as_str())
        .bind(user_id)
        .execute(&self.pool)
        .await;
        match result {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
                Err(DomainError::conflict("该用户已是本校成员"))
            }
            Err(sqlx::Error::Database(db)) if db.is_foreign_key_violation() => {
                Err(DomainError::invalid("学校或平台账号不存在"))
            }
            Err(e) => Err(Self::err(e)),
        }
    }

    async fn find(
        &self,
        school_id: &SchoolId,
        user_id: &str,
    ) -> DomainResult<Option<SchoolMembership>> {
        let row = sqlx::query(
            "SELECT status FROM user_school_member WHERE school_id=? AND user_id=? LIMIT 1",
        )
        .bind(school_id.as_str())
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::err)?;
        let Some(row) = row else { return Ok(None) };
        let status: String = row.try_get("status").map_err(Self::err)?;
        let mut member = SchoolMembership::new(school_id.clone(), user_id)?;
        if status == "active" {
            member.activate();
        }
        let roles = sqlx::query_scalar::<_, String>(
            "SELECT role_key FROM school_member_role WHERE school_id=? AND user_id=? AND status='active' ORDER BY role_key",
        )
        .bind(school_id.as_str())
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::err)?;
        for role in roles {
            member.grant_role(SchoolRole::parse(&role)?)?;
        }
        Ok(Some(member))
    }

    async fn list_active_for_user(&self, user_id: &str) -> DomainResult<Vec<SchoolMembership>> {
        let ids = sqlx::query_scalar::<_, String>(
            "SELECT school_id FROM user_school_member WHERE user_id=? AND status='active' ORDER BY school_id",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::err)?;
        let mut members = Vec::with_capacity(ids.len());
        for id in ids {
            let school_id = SchoolId::new(id)?;
            if let Some(member) = self.find(&school_id, user_id).await? {
                if member.is_active() {
                    members.push(member);
                }
            }
        }
        Ok(members)
    }

    async fn count_active_role(&self, school_id: &SchoolId, role: SchoolRole) -> DomainResult<i64> {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM school_member_role r JOIN user_school_member m \
             ON m.school_id=r.school_id AND m.user_id=r.user_id AND m.status='active' \
             WHERE r.school_id=? AND r.role_key=? AND r.status='active'",
        )
        .bind(school_id.as_str())
        .bind(role.as_key())
        .fetch_one(&self.pool)
        .await
        .map_err(Self::err)
    }

    async fn list_members(
        &self,
        school_id: &SchoolId,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(Vec<SchoolMembership>, i64)> {
        let pattern = format!(
            "%{}%",
            keyword
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let rows = sqlx::query(
            "SELECT m.user_id, m.status, \
                    GROUP_CONCAT(CASE WHEN r.status='active' THEN r.role_key END ORDER BY r.role_key) AS roles, \
                    COUNT(*) OVER() AS total \
             FROM user_school_member m \
             LEFT JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id \
             WHERE m.school_id=? AND (?='' OR m.user_id LIKE ?) \
             GROUP BY m.user_id, m.status \
             ORDER BY m.user_id LIMIT ? OFFSET ?",
        )
        .bind(school_id.as_str())
        .bind(keyword)
        .bind(&pattern)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::err)?;
        let mut total = 0i64;
        let mut members = Vec::with_capacity(rows.len());
        for row in rows {
            // COUNT(*) OVER() repeats on every row; read it once. It is 0 when
            // the page is empty (offset past the end), which is correct.
            total = row.try_get::<i64, _>("total").map_err(Self::err)?;
            let user_id: String = row.try_get("user_id").map_err(Self::err)?;
            let status: String = row.try_get("status").map_err(Self::err)?;
            let mut member = SchoolMembership::new(school_id.clone(), user_id)?;
            if status == "active" {
                member.activate();
            }
            let roles: Option<String> = row.try_get("roles").map_err(Self::err)?;
            for role in roles
                .unwrap_or_default()
                .split(',')
                .filter(|r| !r.is_empty())
            {
                member.grant_role(SchoolRole::parse(role)?)?;
            }
            members.push(member);
        }
        Ok((members, total))
    }

    async fn submit_school_admin_application(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        reason: &str,
    ) -> DomainResult<i64> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        // Always lock the school first, matching change_role's lock order.
        sqlx::query("SELECT school_id FROM school WHERE school_id=? FOR UPDATE")
            .bind(school_id.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(Self::err)?
            .ok_or(DomainError::NotFound)?;
        let member_status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM user_school_member WHERE school_id=? AND user_id=? FOR UPDATE",
        )
        .bind(school_id.as_str())
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::err)?;
        let Some(member_status) = member_status else {
            return Err(DomainError::conflict(
                "请先由大管理员加入学校，再申请小管理员",
            ));
        };
        if member_status != "active" {
            return Err(DomainError::conflict("学校成员未激活，不能申请小管理员"));
        }
        let teacher: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM school_member_role WHERE school_id=? AND user_id=? AND role_key='teacher' AND status='active'",
        )
        .bind(school_id.as_str()).bind(user_id)
        .fetch_one(&mut *tx).await.map_err(Self::err)?;
        if teacher == 0 {
            return Err(DomainError::invalid("只有本校在任教师才能申请小管理员"));
        }
        if sqlx::query_scalar::<_, i64>(
            "SELECT application_id FROM school_admin_application WHERE school_id=? AND user_id=? AND status='pending'",
        ).bind(school_id.as_str()).bind(user_id).fetch_optional(&mut *tx).await.map_err(Self::err)?.is_some() {
            return Err(DomainError::conflict("已提交待审批申请，请勿重复申请"));
        }
        let result = sqlx::query(
            "INSERT INTO school_admin_application(school_id,user_id,status,reason) VALUES(?,?,'pending',?)",
        ).bind(school_id.as_str()).bind(user_id).bind(reason)
            .execute(&mut *tx).await;
        let result = match result {
            Ok(result) => result,
            Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
                return Err(DomainError::conflict("已提交待审批申请，请勿重复申请"));
            }
            Err(e) => return Err(Self::err(e)),
        };
        let id = result.last_insert_id() as i64;
        sqlx::query(
            "INSERT INTO school_admin_application_audit(application_id,action_key,actor_id,note) VALUES(?,'SUBMIT',?,?)",
        ).bind(id).bind(user_id).bind(reason)
            .execute(&mut *tx).await.map_err(Self::err)?;
        tx.commit().await.map_err(Self::err)?;
        Ok(id)
    }

    async fn list_school_admin_applications(
        &self,
        status: SchoolAdminApplicationStatus,
    ) -> DomainResult<Vec<SchoolAdminApplication>> {
        let rows = sqlx::query(
            "SELECT a.application_id,a.school_id,a.user_id,a.status,a.reason,a.review_note,a.created_at, \
             u.real_name,s.name AS school_name FROM school_admin_application a \
             JOIN `user` u ON u.user_id=a.user_id JOIN school s ON s.school_id=a.school_id \
             WHERE a.status=? ORDER BY a.created_at DESC,a.application_id DESC LIMIT 200",
        ).bind(status.as_key()).fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter()
            .map(|row| {
                Ok(SchoolAdminApplication {
                    application_id: row.try_get("application_id").map_err(Self::err)?,
                    school_id: row.try_get("school_id").map_err(Self::err)?,
                    user_id: row.try_get("user_id").map_err(Self::err)?,
                    user_name: row.try_get("real_name").map_err(Self::err)?,
                    school_name: row.try_get("school_name").map_err(Self::err)?,
                    status: match row
                        .try_get::<String, _>("status")
                        .map_err(Self::err)?
                        .as_str()
                    {
                        "approved" => SchoolAdminApplicationStatus::Approved,
                        "rejected" => SchoolAdminApplicationStatus::Rejected,
                        _ => SchoolAdminApplicationStatus::Pending,
                    },
                    reason: row.try_get("reason").map_err(Self::err)?,
                    review_note: row.try_get("review_note").map_err(Self::err)?,
                    created_at: row.try_get("created_at").map_err(Self::err)?,
                })
            })
            .collect()
    }

    async fn list_school_admin_applications_for_user(
        &self,
        user_id: &str,
    ) -> DomainResult<Vec<SchoolAdminApplication>> {
        let rows = sqlx::query(
            "SELECT a.application_id,a.school_id,a.user_id,a.status,a.reason,a.review_note,a.created_at, \
             u.real_name,s.name AS school_name FROM school_admin_application a \
             JOIN `user` u ON u.user_id=a.user_id JOIN school s ON s.school_id=a.school_id \
             WHERE a.user_id=? ORDER BY a.created_at DESC,a.application_id DESC LIMIT 200",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::err)?;
        rows.into_iter()
            .map(|row| {
                let status = match row
                    .try_get::<String, _>("status")
                    .map_err(Self::err)?
                    .as_str()
                {
                    "approved" => SchoolAdminApplicationStatus::Approved,
                    "rejected" => SchoolAdminApplicationStatus::Rejected,
                    _ => SchoolAdminApplicationStatus::Pending,
                };
                Ok(SchoolAdminApplication {
                    application_id: row.try_get("application_id").map_err(Self::err)?,
                    school_id: row.try_get("school_id").map_err(Self::err)?,
                    user_id: row.try_get("user_id").map_err(Self::err)?,
                    user_name: row.try_get("real_name").map_err(Self::err)?,
                    school_name: row.try_get("school_name").map_err(Self::err)?,
                    status,
                    reason: row.try_get("reason").map_err(Self::err)?,
                    review_note: row.try_get("review_note").map_err(Self::err)?,
                    created_at: row.try_get("created_at").map_err(Self::err)?,
                })
            })
            .collect()
    }

    async fn review_school_admin_application(
        &self,
        application_id: i64,
        reviewer_id: &str,
        approve: bool,
        note: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let request: Option<(String,String,String)> = sqlx::query_as(
            "SELECT school_id,user_id,status FROM school_admin_application WHERE application_id=? FOR UPDATE",
        ).bind(application_id).fetch_optional(&mut *tx).await.map_err(Self::err)?;
        let Some((school_id, user_id, status)) = request else {
            return Err(DomainError::NotFound);
        };
        if status != "pending" {
            return Err(DomainError::conflict("该申请已经处理"));
        }
        if user_id == reviewer_id {
            return Err(DomainError::Forbidden);
        }
        if approve {
            let member_status: String = sqlx::query_scalar(
                "SELECT status FROM user_school_member WHERE school_id=? AND user_id=? FOR UPDATE",
            )
            .bind(&school_id)
            .bind(&user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(Self::err)?
            .ok_or(DomainError::conflict("申请人的学校成员关系不存在"))?;
            if member_status != "active" {
                return Err(DomainError::conflict("申请人学校成员未激活"));
            }
            let teacher: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM school_member_role WHERE school_id=? AND user_id=? AND role_key='teacher' AND status='active'",
            ).bind(&school_id).bind(&user_id).fetch_one(&mut *tx).await.map_err(Self::err)?;
            if teacher == 0 {
                return Err(DomainError::conflict("申请人已不是本校教师，不能批准"));
            }
            // Serialize with direct role changes and concurrent approvals by locking the school.
            sqlx::query("SELECT school_id FROM school WHERE school_id=? FOR UPDATE")
                .bind(&school_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(Self::err)?
                .ok_or(DomainError::NotFound)?;
            let admins: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM school_member_role r JOIN user_school_member m \
                 ON m.school_id=r.school_id AND m.user_id=r.user_id AND m.status='active' \
                 WHERE r.school_id=? AND r.role_key='school_admin' AND r.status='active'",
            )
            .bind(&school_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(Self::err)?;
            if admins >= MAX_SCHOOL_ADMINS {
                return Err(DomainError::conflict("本校小管理员名额已满"));
            }
            sqlx::query("INSERT INTO school_member_role(school_id,user_id,role_key,status) VALUES(?,?,'school_admin','active') ON DUPLICATE KEY UPDATE status='active'")
                .bind(&school_id).bind(&user_id).execute(&mut *tx).await.map_err(Self::err)?;
            sqlx::query("INSERT INTO school_member_role_audit(school_id,user_id,role_key,action_key,actor_id,reason) VALUES(?,?,'school_admin','GRANT',?,?)")
                .bind(&school_id).bind(&user_id).bind(reviewer_id).bind(if note.is_empty() { "批准小管理员申请" } else { note })
                .execute(&mut *tx).await.map_err(Self::err)?;
        }
        let action = if approve { "APPROVE" } else { "REJECT" };
        sqlx::query("UPDATE school_admin_application SET status=?,review_note=?,reviewed_by=?,reviewed_at=NOW() WHERE application_id=? AND status='pending'")
            .bind(if approve { "approved" } else { "rejected" }).bind(note).bind(reviewer_id).bind(application_id)
            .execute(&mut *tx).await.map_err(Self::err)?;
        sqlx::query("INSERT INTO school_admin_application_audit(application_id,action_key,actor_id,note) VALUES(?,?,?,?)")
            .bind(application_id).bind(action).bind(reviewer_id).bind(note)
            .execute(&mut *tx).await.map_err(Self::err)?;
        tx.commit().await.map_err(Self::err)?;
        Ok(())
    }

    /// Locks the school row before touching roles: that serializes concurrent
    /// admin grants so the two-admin cap holds, while the member row lock keeps
    /// teacher/student exclusivity per member. Callers must have verified that a
    /// non-platform actor is not granting or revoking `school_admin`.
    async fn change_role(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        role: SchoolRole,
        grant: bool,
        actor_id: &str,
        reason: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        sqlx::query("SELECT school_id FROM school WHERE school_id=? FOR UPDATE")
            .bind(school_id.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(Self::err)?
            .ok_or(DomainError::NotFound)?;
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM user_school_member WHERE school_id=? AND user_id=? FOR UPDATE",
        )
        .bind(school_id.as_str())
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::err)?;
        let Some(status) = status else {
            return Err(DomainError::NotFound);
        };
        if status != "active" {
            return Err(DomainError::conflict("学校成员未激活，不能变更角色"));
        }
        let conflicting = match role {
            SchoolRole::Teacher => Some(SchoolRole::Student),
            SchoolRole::Student => Some(SchoolRole::Teacher),
            SchoolRole::SchoolAdmin => None,
        };
        if grant {
            if let Some(other) = conflicting {
                let active: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM school_member_role WHERE school_id=? AND user_id=? AND role_key=? AND status='active'",
                )
                .bind(school_id.as_str())
                .bind(user_id)
                .bind(other.as_key())
                .fetch_one(&mut *tx)
                .await
                .map_err(Self::err)?;
                if active > 0 {
                    return Err(DomainError::conflict("同一学校内教师与学生身份互斥"));
                }
            }
            if role == SchoolRole::SchoolAdmin {
                let admins: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM school_member_role r JOIN user_school_member m \
                     ON m.school_id=r.school_id AND m.user_id=r.user_id AND m.status='active' \
                     WHERE r.school_id=? AND r.role_key='school_admin' AND r.status='active'",
                )
                .bind(school_id.as_str())
                .fetch_one(&mut *tx)
                .await
                .map_err(Self::err)?;
                if admins >= MAX_SCHOOL_ADMINS {
                    return Err(DomainError::conflict(format!(
                        "每所学校最多 {MAX_SCHOOL_ADMINS} 名小管理员"
                    )));
                }
            }
            sqlx::query("INSERT INTO school_member_role(school_id,user_id,role_key,status) VALUES(?,?,?,'active') ON DUPLICATE KEY UPDATE status='active'")
                .bind(school_id.as_str()).bind(user_id).bind(role.as_key())
                .execute(&mut *tx).await.map_err(Self::err)?;
        } else {
            sqlx::query("UPDATE school_member_role SET status='disabled' WHERE school_id=? AND user_id=? AND role_key=?")
                .bind(school_id.as_str()).bind(user_id).bind(role.as_key())
                .execute(&mut *tx).await.map_err(Self::err)?;
        }
        sqlx::query("INSERT INTO school_member_role_audit(school_id,user_id,role_key,action_key,actor_id,reason) VALUES(?,?,?,?,?,?)")
            .bind(school_id.as_str()).bind(user_id).bind(role.as_key())
            .bind(if grant { "GRANT" } else { "REVOKE" })
            .bind(actor_id).bind(reason)
            .execute(&mut *tx).await.map_err(Self::err)?;
        tx.commit().await.map_err(Self::err)?;
        Ok(())
    }

    async fn has_school_capability(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        capability_key: &str,
    ) -> DomainResult<bool> {
        let active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM school_admin_capability c
             JOIN user_school_member m ON m.school_id=c.school_id AND m.user_id=c.user_id AND m.status='active'
             JOIN school_member_role r ON r.school_id=c.school_id AND r.user_id=c.user_id AND r.role_key='school_admin' AND r.status='active'
             JOIN school s ON s.school_id=c.school_id AND s.status='active'
             WHERE c.school_id=? AND c.user_id=? AND c.capability_key=? AND c.status='active'",
        )
        .bind(school_id.as_str()).bind(user_id).bind(capability_key)
        .fetch_one(&self.pool).await.map_err(Self::err)?;
        Ok(active > 0)
    }

    async fn set_school_capability(
        &self,
        school_id: &SchoolId,
        user_id: &str,
        capability_key: &str,
        grant: bool,
        actor_id: &str,
        reason: &str,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        sqlx::query("SELECT school_id FROM school WHERE school_id=? FOR UPDATE")
            .bind(school_id.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(Self::err)?
            .ok_or(DomainError::NotFound)?;
        let valid: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM user_school_member m
             JOIN school_member_role r ON r.school_id=m.school_id AND r.user_id=m.user_id AND r.role_key='school_admin' AND r.status='active'
             WHERE m.school_id=? AND m.user_id=? AND m.status='active'",
        ).bind(school_id.as_str()).bind(user_id).fetch_one(&mut *tx).await.map_err(Self::err)?;
        if valid == 0 {
            return Err(DomainError::conflict("目标必须是本校有效小管理员"));
        }
        sqlx::query(
            "INSERT INTO school_admin_capability(school_id,user_id,capability_key,status,updated_by,updated_at,reason)
             VALUES(?,?,?,?,?,NOW(),?)
             ON DUPLICATE KEY UPDATE status=VALUES(status),updated_by=VALUES(updated_by),updated_at=NOW(),reason=VALUES(reason)",
        ).bind(school_id.as_str()).bind(user_id).bind(capability_key)
            .bind(if grant { "active" } else { "disabled" }).bind(actor_id).bind(reason)
            .execute(&mut *tx).await.map_err(Self::err)?;
        sqlx::query(
            "INSERT INTO school_admin_capability_audit(school_id,user_id,capability_key,action_key,actor_id,reason)
             VALUES(?,?,?,?,?,?)",
        ).bind(school_id.as_str()).bind(user_id).bind(capability_key)
            .bind(if grant { "GRANT" } else { "REVOKE" }).bind(actor_id).bind(reason)
            .execute(&mut *tx).await.map_err(Self::err)?;
        tx.commit().await.map_err(Self::err)?;
        Ok(())
    }

    async fn list_capability_grants(
        &self,
        school_id: &SchoolId,
        capability_key: &str,
    ) -> DomainResult<Vec<String>> {
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT c.user_id FROM school_admin_capability c
             JOIN user_school_member m ON m.school_id=c.school_id AND m.user_id=c.user_id AND m.status='active'
             JOIN school_member_role r ON r.school_id=c.school_id AND r.user_id=c.user_id AND r.role_key='school_admin' AND r.status='active'
             WHERE c.school_id=? AND c.capability_key=? AND c.status='active' ORDER BY c.user_id",
        ).bind(school_id.as_str()).bind(capability_key).fetch_all(&self.pool).await.map_err(Self::err)?;
        Ok(rows)
    }
}

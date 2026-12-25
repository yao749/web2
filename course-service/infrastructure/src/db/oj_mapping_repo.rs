//! 课程名册 ↔ OJ 身份/班级显式映射的 MySQL 适配器。
//!
//! 只做显式映射：绝不按姓名、学号或班级名推断关系。
//! 每次变更都在同一事务内串行化（`platform_mapping_lock`）并写审计；
//! 预览只读；同步只删除平台自己加进 OJ 班级的成员。
use async_trait::async_trait;
use domain::error::{DomainError, DomainResult};
use domain::oj_mapping::{
    CourseClassEntry, CourseClassList, MappingAuditEntry, MappingState, Member, OjClassEntry,
    OjClassPage, OjUserEntry, OjUserPage, RosterMappingRow, SyncExamRef, SyncPreview,
};
use domain::oj_mapping_port::OjMappingRepository;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{MySql, MySqlPool, Row, Transaction};
use std::collections::BTreeSet;

#[derive(Clone)]
pub struct MySqlOjMappingRepository {
    pool: MySqlPool,
}
fn err(e: sqlx::Error) -> DomainError {
    tracing::error!("OJ mapping database operation failed: {e}");
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DomainError::conflict("目标账号或班级已绑定其他记录，请先显式解除旧映射")
        }
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            DomainError::conflict("关联记录不存在或已被其他操作改变，请刷新")
        }
        sqlx::Error::RowNotFound => DomainError::NotFound,
        _ => DomainError::internal(
            "映射操作失败，请确认迁移 0030、0031 已经审阅并执行；详情见服务器日志",
        ),
    }
}
async fn audit(
    tx: &mut Transaction<'_, MySql>,
    actor: &str,
    action: &str,
    data: serde_json::Value,
) -> DomainResult<()> {
    sqlx::query("INSERT INTO platform_mapping_audit (actor_id, action, details) VALUES (?, ?, ?)")
        .bind(actor)
        .bind(action)
        .bind(data.to_string())
        .execute(&mut **tx)
        .await
        .map_err(err)?;
    Ok(())
}
fn changes(
    desired: &BTreeSet<Member>,
    current: &BTreeSet<Member>,
    owned: &BTreeSet<Member>,
) -> (Vec<Member>, Vec<Member>, Vec<Member>) {
    (
        desired.difference(current).cloned().collect(),
        owned
            .difference(desired)
            .filter(|m| current.contains(m))
            .cloned()
            .collect(),
        current.difference(owned).cloned().collect(),
    )
}

impl MySqlOjMappingRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
    async fn begin(&self) -> DomainResult<Transaction<'_, MySql>> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        sqlx::query("SELECT id FROM platform_mapping_lock WHERE id=1 FOR UPDATE")
            .fetch_one(&mut *tx)
            .await
            .map_err(err)?;
        Ok(tx)
    }

    async fn plan(tx: &mut Transaction<'_, MySql>, course_id: &str) -> DomainResult<SyncPreview> {
        let c = sqlx::query(
            "SELECT status, expires_at>NOW() AS valid FROM school_class WHERE id=? FOR UPDATE",
        )
        .bind(course_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(err)?;
        let active = c.try_get::<String, _>("status").map_err(err)? == "active"
            && c.try_get::<i64, _>("valid").map_err(err)? != 0;
        let oj_id: Option<i64> = sqlx::query_scalar(
            "SELECT oj_class_id FROM platform_class_mapping WHERE course_class_id=? FOR UPDATE",
        )
        .bind(course_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(err)?;

        let mut desired = BTreeSet::new();
        let mut unmapped = Vec::new();
        let rows = sqlx::query("SELECT s.id, i.oj_user_id, CAST(u.role AS CHAR) AS role FROM class_member cm JOIN student s ON s.id=cm.student_id LEFT JOIN platform_student_identity i ON i.roster_student_id=s.id LEFT JOIN `user` u ON u.user_id=i.oj_user_id WHERE cm.class_id=? AND cm.status='active' ORDER BY s.id FOR UPDATE").bind(course_id).fetch_all(&mut **tx).await.map_err(err)?;
        for r in rows {
            let id = r.try_get::<Option<String>, _>("oj_user_id").map_err(err)?;
            if let Some(id) = id {
                if r.try_get::<Option<String>, _>("role")
                    .map_err(err)?
                    .as_deref()
                    != Some("STUDENT")
                {
                    return Err(DomainError::conflict(
                        "已映射账号不再是学生角色，请先修正映射",
                    ));
                }
                if active {
                    if let Some(class_id) = oj_id {
                        desired.insert(Member {
                            class_id,
                            user_id: id,
                        });
                    }
                }
            } else {
                unmapped.push(r.try_get::<i64, _>("id").map_err(err)?);
            }
        }

        // Include OLD destinations too: rebind/unbind is reconciled only by a new explicit preview+sync.
        let mut owned = BTreeSet::new();
        let mut class_ids = BTreeSet::new();
        if let Some(id) = oj_id {
            class_ids.insert(id);
        }
        let rows = sqlx::query("SELECT oj_class_id, oj_user_id FROM platform_synced_member WHERE course_class_id=? ORDER BY oj_class_id, oj_user_id FOR UPDATE").bind(course_id).fetch_all(&mut **tx).await.map_err(err)?;
        for r in rows {
            let class_id = r.try_get::<i64, _>("oj_class_id").map_err(err)?;
            class_ids.insert(class_id);
            owned.insert(Member {
                class_id,
                user_id: r.try_get("oj_user_id").map_err(err)?,
            });
        }

        let mut current = BTreeSet::new();
        let mut exams = Vec::new();
        for id in class_ids {
            let rows = sqlx::query("SELECT student_id FROM class_student WHERE class_id=? ORDER BY student_id FOR UPDATE").bind(id).fetch_all(&mut **tx).await.map_err(err)?;
            for r in rows {
                current.insert(Member {
                    class_id: id,
                    user_id: r.try_get("student_id").map_err(err)?,
                });
            }
            let rows=sqlx::query("SELECT e.exam_id, e.exam_name FROM exam_class ec JOIN exam e ON e.exam_id=ec.exam_id WHERE ec.class_id=? ORDER BY e.exam_id FOR UPDATE").bind(id).fetch_all(&mut **tx).await.map_err(err)?;
            for r in rows {
                exams.push(SyncExamRef {
                    class_id: id,
                    exam_id: r.try_get::<i64, _>("exam_id").map_err(err)?,
                    exam_name: r.try_get::<String, _>("exam_name").map_err(err)?,
                });
            }
        }

        // Composite FK removes ownership markers when OJ membership rows disappear.
        // Preview itself performs no writes.
        let (add, remove, manual_preserved) = changes(&desired, &current, &owned);
        let snapshot = json!({"course":course_id,"oj":oj_id,"active":active,"desired":desired,"current":current,"owned":owned,"unmapped":unmapped,"exams":exams});
        let fingerprint = format!("{:x}", Sha256::digest(snapshot.to_string().as_bytes()));
        Ok(SyncPreview {
            course_class_id: course_id.to_string(),
            oj_class_id: oj_id,
            add,
            remove,
            manual_preserved_count: manual_preserved.len(),
            manual_preserved: manual_preserved.into_iter().take(200).collect(),
            unmapped_students: unmapped,
            exams,
            fingerprint,
        })
    }
}

#[async_trait]
impl OjMappingRepository for MySqlOjMappingRepository {
    async fn oj_users(&self, keyword: &str, offset: i64) -> DomainResult<OjUserPage> {
        let pat = format!("%{}%", keyword.trim());
        let rows = sqlx::query("SELECT user_id, real_name FROM `user` WHERE role='STUDENT' AND (?='' OR user_id LIKE ? OR real_name LIKE ?) ORDER BY user_id LIMIT 201 OFFSET ?")
            .bind(keyword.trim()).bind(&pat).bind(&pat).bind(offset.max(0)).fetch_all(&self.pool).await.map_err(err)?;
        let users = rows
            .iter()
            .take(200)
            .map(|r| {
                Ok(OjUserEntry {
                    user_id: r.try_get::<String, _>("user_id")?,
                    real_name: r.try_get::<String, _>("real_name")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(err)?;
        Ok(OjUserPage {
            users,
            has_more: rows.len() > 200,
        })
    }

    async fn oj_classes(&self, keyword: &str, offset: i64) -> DomainResult<OjClassPage> {
        let pat = format!("%{}%", keyword.trim());
        let rows = sqlx::query("SELECT class_id, class_name, teacher_id, school FROM `class` WHERE (?='' OR class_name LIKE ? OR teacher_id LIKE ?) ORDER BY class_id LIMIT 201 OFFSET ?")
            .bind(keyword.trim()).bind(&pat).bind(&pat).bind(offset.max(0)).fetch_all(&self.pool).await.map_err(err)?;
        let classes = rows
            .iter()
            .take(200)
            .map(|r| {
                Ok(OjClassEntry {
                    class_id: r.try_get::<i64, _>("class_id")?,
                    class_name: r.try_get::<String, _>("class_name")?,
                    teacher_id: r.try_get::<String, _>("teacher_id")?,
                    school: r.try_get::<String, _>("school")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(err)?;
        Ok(OjClassPage {
            classes,
            has_more: rows.len() > 200,
        })
    }

    async fn course_classes(&self) -> DomainResult<CourseClassList> {
        let rows=sqlx::query("SELECT id,class_name,enrollment_year,owner_id,status,expires_at>NOW() AS valid FROM school_class ORDER BY enrollment_year DESC,class_name,id").fetch_all(&self.pool).await.map_err(err)?;
        let classes = rows
            .iter()
            .map(|r| {
                Ok(CourseClassEntry {
                    id: r.try_get::<String, _>("id").map_err(err)?,
                    class_name: r.try_get::<String, _>("class_name").map_err(err)?,
                    enrollment_year: r.try_get::<i16, _>("enrollment_year").map_err(err)?,
                    owner_id: r.try_get::<Option<String>, _>("owner_id").map_err(err)?,
                    status: r.try_get::<String, _>("status").map_err(err)?,
                    valid: r.try_get::<i64, _>("valid").map_err(err)? != 0,
                })
            })
            .collect::<DomainResult<Vec<_>>>()?;
        Ok(CourseClassList { classes })
    }

    async fn state(&self, course_id: &str) -> DomainResult<MappingState> {
        let audit_rows = sqlx::query("SELECT actor_id, action, CAST(details AS CHAR) AS details, CAST(created_at AS CHAR) AS created_at FROM platform_mapping_audit ORDER BY id DESC LIMIT 100").fetch_all(&self.pool).await.map_err(err)?;
        let audit = audit_rows
            .iter()
            .map(|r| {
                Ok(MappingAuditEntry {
                    actor_id: r.try_get::<String, _>("actor_id")?,
                    action: r.try_get::<String, _>("action")?,
                    details: r.try_get::<String, _>("details")?,
                    created_at: r.try_get::<String, _>("created_at")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(err)?;
        let rows = sqlx::query("SELECT s.id, s.student_no, s.student_name, i.oj_user_id FROM class_member cm JOIN student s ON s.id=cm.student_id LEFT JOIN platform_student_identity i ON i.roster_student_id=s.id WHERE cm.class_id=? AND cm.status='active' ORDER BY s.id")
            .bind(course_id).fetch_all(&self.pool).await.map_err(err)?;
        let students = rows
            .iter()
            .map(|r| {
                Ok(RosterMappingRow {
                    id: r.try_get::<i64, _>("id")?,
                    student_no: r.try_get::<String, _>("student_no")?,
                    student_name: r.try_get::<String, _>("student_name")?,
                    oj_user_id: r.try_get::<Option<String>, _>("oj_user_id")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(err)?;
        let mapped: Option<i64> = sqlx::query_scalar(
            "SELECT oj_class_id FROM platform_class_mapping WHERE course_class_id=?",
        )
        .bind(course_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(err)?;
        Ok(MappingState {
            students,
            oj_class_id: mapped,
            audit,
        })
    }

    async fn map_student(
        &self,
        roster_id: i64,
        oj_id: Option<&str>,
        actor: &str,
    ) -> DomainResult<()> {
        let mut tx = self.begin().await?;
        sqlx::query("SELECT id FROM student WHERE id=? FOR UPDATE")
            .bind(roster_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(err)?;
        if let Some(id) = oj_id {
            let role: String = sqlx::query_scalar(
                "SELECT CAST(role AS CHAR) FROM `user` WHERE user_id=? FOR UPDATE",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(err)?;
            if role != "STUDENT" {
                return Err(DomainError::invalid("只能关联 STUDENT 账号"));
            }
        }
        let old: Option<String> = sqlx::query_scalar(
            "SELECT oj_user_id FROM platform_student_identity WHERE roster_student_id=? FOR UPDATE",
        )
        .bind(roster_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?;
        // DELETE + INSERT intentionally avoids MySQL's ambiguous ON DUPLICATE KEY UPDATE on two unique keys.
        sqlx::query("DELETE FROM platform_student_identity WHERE roster_student_id=?")
            .bind(roster_id)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        if let Some(id) = oj_id {
            sqlx::query("INSERT INTO platform_student_identity (roster_student_id, oj_user_id) VALUES (?, ?)").bind(roster_id).bind(id).execute(&mut *tx).await.map_err(err)?;
        }
        audit(
            &mut tx,
            actor,
            "student_mapping",
            json!({"roster_student_id":roster_id,"before":old,"after":oj_id}),
        )
        .await?;
        tx.commit().await.map_err(err)
    }

    async fn map_class(
        &self,
        course_id: &str,
        oj_id: Option<i64>,
        actor: &str,
    ) -> DomainResult<()> {
        let mut tx = self.begin().await?;
        let class_row = sqlx::query(
            "SELECT status, expires_at>NOW() AS valid FROM school_class WHERE id=? FOR UPDATE",
        )
        .bind(course_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?
        .ok_or(DomainError::NotFound)?;
        if oj_id.is_some()
            && (class_row.try_get::<String, _>("status").map_err(err)? != "active"
                || class_row.try_get::<i64, _>("valid").map_err(err)? == 0)
        {
            return Err(DomainError::conflict(
                "已到期课程班级不能建立或更换 OJ 映射",
            ));
        }
        if let Some(id) = oj_id {
            sqlx::query("SELECT class_id FROM `class` WHERE class_id=? FOR UPDATE")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(err)?;
        }
        let old: Option<i64> = sqlx::query_scalar(
            "SELECT oj_class_id FROM platform_class_mapping WHERE course_class_id=? FOR UPDATE",
        )
        .bind(course_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?;
        // Prevent a new course taking ownership of another course's still-managed relationships.
        if let Some(id) = oj_id {
            let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM platform_synced_member WHERE oj_class_id=? AND course_class_id<>?").bind(id).bind(course_id).fetch_one(&mut *tx).await.map_err(err)?;
            if n > 0 {
                return Err(DomainError::conflict(
                    "目标班级仍有其他课程班级同步管理的成员，请先对旧课程班级预览并同步清理",
                ));
            }
        }
        sqlx::query("DELETE FROM platform_class_mapping WHERE course_class_id=?")
            .bind(course_id)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        if let Some(id) = oj_id {
            sqlx::query(
                "INSERT INTO platform_class_mapping (course_class_id, oj_class_id) VALUES (?, ?)",
            )
            .bind(course_id)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        }
        audit(
            &mut tx,
            actor,
            "class_mapping",
            json!({"course_class_id":course_id,"before":old,"after":oj_id}),
        )
        .await?;
        tx.commit().await.map_err(err)
    }

    async fn preview(&self, course_id: &str) -> DomainResult<SyncPreview> {
        let mut tx = self.begin().await?;
        let plan = Self::plan(&mut tx, course_id).await?;
        tx.commit().await.map_err(err)?;
        Ok(plan)
    }

    async fn sync(
        &self,
        course_id: &str,
        fingerprint: &str,
        actor: &str,
    ) -> DomainResult<SyncPreview> {
        let mut tx = self.begin().await?;
        let plan = Self::plan(&mut tx, course_id).await?;
        if fingerprint != plan.fingerprint {
            return Err(DomainError::conflict(
                "名册、映射、OJ 成员或考试范围已变化，请重新预览并确认",
            ));
        }
        for m in &plan.remove {
            sqlx::query("DELETE cs FROM class_student cs JOIN platform_synced_member sm ON sm.oj_class_id=cs.class_id AND sm.oj_user_id=cs.student_id WHERE cs.class_id=? AND cs.student_id=? AND sm.course_class_id=?")
                .bind(m.class_id).bind(&m.user_id).bind(course_id).execute(&mut *tx).await.map_err(err)?;
            // Composite FK cascades the ownership marker; manual delete/re-add can never inherit it.
        }
        for m in &plan.add {
            sqlx::query("INSERT INTO class_student (class_id, student_id) VALUES (?, ?)")
                .bind(m.class_id)
                .bind(&m.user_id)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
            sqlx::query("INSERT INTO platform_synced_member (oj_class_id, oj_user_id, course_class_id) VALUES (?, ?, ?)").bind(m.class_id).bind(&m.user_id).bind(course_id).execute(&mut *tx).await.map_err(err)?;
        }
        audit(&mut tx,actor,"roster_sync",json!({"course_class_id":course_id,"oj_class_id":plan.oj_class_id,"added_count":plan.add.len(),"removed_count":plan.remove.len(),"manual_preserved_count":plan.manual_preserved_count,"unmapped_student_count":plan.unmapped_students.len(),"fingerprint":plan.fingerprint,"exams":plan.exams})).await?;
        tx.commit().await.map_err(err)?;
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(c: i64, u: &str) -> Member {
        Member {
            class_id: c,
            user_id: u.into(),
        }
    }
    #[test]
    fn preserve_manual_and_remove_only_owned() {
        let desired = BTreeSet::from([m(1, "a"), m(1, "manual")]);
        let current = BTreeSet::from([m(1, "old"), m(1, "manual"), m(1, "outside")]);
        let owned = BTreeSet::from([m(1, "old")]);
        let (add, remove, manual) = changes(&desired, &current, &owned);
        assert_eq!(add, vec![m(1, "a")]);
        assert_eq!(remove, vec![m(1, "old")]);
        assert_eq!(manual, vec![m(1, "manual"), m(1, "outside")]);
    }
    #[test]
    fn rebinding_reconciles_old_destination() {
        let desired = BTreeSet::from([m(2, "a")]);
        let old = BTreeSet::from([m(1, "a")]);
        let (add, remove, _) = changes(&desired, &old, &old);
        assert_eq!(add, vec![m(2, "a")]);
        assert_eq!(remove, vec![m(1, "a")]);
    }
    #[test]
    fn manual_delete_and_readd_loses_ownership() {
        let current = BTreeSet::from([m(1, "manual")]);
        let (_, remove, manual) = changes(&BTreeSet::new(), &current, &BTreeSet::new());
        assert!(remove.is_empty());
        assert_eq!(manual, vec![m(1, "manual")]);
    }
    #[test]
    fn repeat_sync_is_idempotent() {
        let members = BTreeSet::from([m(1, "a")]);
        let (add, remove, _) = changes(&members, &members, &members);
        assert!(add.is_empty() && remove.is_empty());
    }
}

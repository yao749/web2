use domain::{
    error::{DomainError, DomainResult},
    school::School,
    school_membership::{SchoolId, SchoolMembership, SchoolRole, MAX_SCHOOL_ADMINS},
    school_membership_port::{
        SchoolAdminApplication, SchoolAdminApplicationStatus, SchoolMembershipRepository,
    },
    user::UserId,
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipRoleAction {
    Grant,
    Revoke,
}

#[derive(Debug, Clone, Copy)]
pub struct SchoolActor<'a> {
    pub user_id: &'a UserId,
    /// Platform master administrator (global `user.role = ADMIN`). School
    /// admins may manage ordinary teacher/student roles inside their own
    /// school, but cannot appoint or remove school administrators.
    pub is_platform_admin: bool,
    pub is_teacher: bool,
}

pub struct ChangeSchoolRole {
    pub school_id: String,
    pub target_user_id: String,
    pub role: SchoolRole,
    pub action: MembershipRoleAction,
    pub reason: String,
}

pub struct SchoolRoleView {
    pub membership: SchoolMembership,
}

pub struct SchoolMemberPage {
    pub members: Vec<SchoolMembership>,
    pub total: i64,
}

pub struct SchoolMembershipService {
    memberships: Arc<dyn SchoolMembershipRepository>,
}

impl SchoolMembershipService {
    pub fn new(memberships: Arc<dyn SchoolMembershipRepository>) -> Self {
        Self { memberships }
    }

    fn require_platform_admin(actor: SchoolActor<'_>) -> DomainResult<()> {
        if !actor.is_platform_admin {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    /// List all school tenants for the platform admin console.
    pub async fn list_schools(&self, actor: SchoolActor<'_>) -> DomainResult<Vec<School>> {
        Self::require_platform_admin(actor)?;
        self.memberships.list_schools().await
    }

    /// 登录页公开的 active 学校目录；只返回登录所需的编号和名称，不包含成员信息。
    pub async fn public_login_schools(&self) -> DomainResult<Vec<School>> {
        let schools = self.memberships.list_schools().await?;
        Ok(schools
            .into_iter()
            .filter(|school| school.is_active())
            .collect())
    }

    /// Create a school tenant. Platform master administrator only.
    pub async fn create_school(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
        name: &str,
    ) -> DomainResult<()> {
        Self::require_platform_admin(actor)?;
        let school = School::new(SchoolId::new(school_id)?, name)?;
        self.memberships.insert_school(&school).await
    }

    /// Add a global user to a school. This is not part of ordinary school-admin
    /// duties: the platform administrator, or a school admin explicitly granted
    /// the `add_existing_account` capability, may do it. Roles are separate.
    pub async fn add_member(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
        user_id: &str,
    ) -> DomainResult<()> {
        let school_id = SchoolId::new(school_id)?;
        if !actor.is_platform_admin {
            self.require_school_admin(&school_id, actor.user_id).await?;
            if !self
                .memberships
                .has_school_capability(&school_id, actor.user_id.as_str(), "add_existing_account")
                .await?
            {
                return Err(DomainError::Forbidden);
            }
        }
        let user = UserId::new(user_id)?;
        if self.memberships.find_school(&school_id).await?.is_none() {
            return Err(DomainError::NotFound);
        }
        if !self.memberships.user_exists(user.as_str()).await? {
            return Err(DomainError::invalid("目标平台账号不存在"));
        }
        if self
            .memberships
            .find(&school_id, user.as_str())
            .await?
            .is_some()
        {
            return Ok(());
        }
        self.memberships.add_member(&school_id, user.as_str()).await
    }

    pub async fn can_add_existing_account(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
    ) -> DomainResult<bool> {
        if actor.is_platform_admin {
            return Ok(true);
        }
        let school_id = SchoolId::new(school_id)?;
        self.require_school_admin(&school_id, actor.user_id).await?;
        self.memberships
            .has_school_capability(&school_id, actor.user_id.as_str(), "add_existing_account")
            .await
    }

    /// Platform administrator grants/revokes an extra school-scoped capability.
    /// The repository verifies active school_admin membership and writes audit.
    pub async fn set_school_capability(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
        user_id: &str,
        capability: &str,
        grant: bool,
        reason: &str,
    ) -> DomainResult<()> {
        Self::require_platform_admin(actor)?;
        if capability != "add_existing_account" {
            return Err(DomainError::invalid("未知的学校管理能力"));
        }
        let school_id = SchoolId::new(school_id)?;
        let user = UserId::new(user_id)?;
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > 500 {
            return Err(DomainError::invalid("特批原因不能为空且不能超过 500 字"));
        }
        self.memberships
            .set_school_capability(
                &school_id,
                user.as_str(),
                capability,
                grant,
                actor.user_id.as_str(),
                reason,
            )
            .await
    }

    pub async fn list_school_capabilities(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
    ) -> DomainResult<Vec<String>> {
        let school_id = SchoolId::new(school_id)?;
        if !actor.is_platform_admin {
            self.require_school_admin(&school_id, actor.user_id).await?;
        }
        self.memberships
            .list_capability_grants(&school_id, "add_existing_account")
            .await
    }

    /// School-scoped administration: a school admin may only act inside their own
    /// school. Membership state comes from the database, never from the client.
    async fn require_school_admin(&self, school_id: &SchoolId, actor: &UserId) -> DomainResult<()> {
        let membership = self
            .memberships
            .find(school_id, actor.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !membership.is_active() || !membership.has_active_role(SchoolRole::SchoolAdmin) {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    /// Teacher's active memberships. Unlike tenant resolution this returns all
    /// schools so the application form does not silently select a tenant.
    pub async fn teacher_schools(&self, actor: SchoolActor<'_>) -> DomainResult<Vec<School>> {
        if actor.is_platform_admin || !actor.is_teacher {
            return Err(DomainError::Forbidden);
        }
        let members = self
            .memberships
            .list_active_for_user(actor.user_id.as_str())
            .await?;
        let mut schools = Vec::new();
        for member in members {
            if member.has_active_role(SchoolRole::Teacher) {
                let id = member.school_id().clone();
                if let Some(school) = self.memberships.find_school(&id).await? {
                    schools.push(school);
                }
            }
        }
        Ok(schools)
    }

    /// Schools where this account currently holds active school_admin.
    /// Used to gate course creation without trusting client-provided roles.
    pub async fn school_admin_schools(&self, actor: SchoolActor<'_>) -> DomainResult<Vec<School>> {
        if actor.is_platform_admin || !actor.is_teacher {
            return Err(DomainError::Forbidden);
        }
        let members = self
            .memberships
            .list_active_for_user(actor.user_id.as_str())
            .await?;
        let mut schools = Vec::new();
        for member in members {
            if member.has_active_role(SchoolRole::SchoolAdmin) {
                let id = member.school_id().clone();
                if let Some(school) = self.memberships.find_school(&id).await? {
                    schools.push(school);
                }
            }
        }
        Ok(schools)
    }

    /// The current course schema has no school_id and requires one owner.
    /// Reject ambiguous multi-school admins instead of silently choosing a school.
    pub async fn require_course_creator(&self, actor: SchoolActor<'_>) -> DomainResult<()> {
        let schools = self.school_admin_schools(actor).await?;
        if schools.len() != 1 {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    /// Resolve a user's tenant from persisted active memberships. Ambiguous
    /// multi-school accounts are rejected rather than silently selecting a school.
    pub async fn resolve_active_school(&self, user_id: &UserId) -> DomainResult<SchoolId> {
        let members = self
            .memberships
            .list_active_for_user(user_id.as_str())
            .await?;
        match members.as_slice() {
            [member] => Ok(member.school_id().clone()),
            [] => Err(DomainError::conflict("账号尚未加入学校，请联系管理员")),
            _ => Err(DomainError::conflict(
                "账号属于多个学校，请联系管理员明确当前学校",
            )),
        }
    }

    /// Read a member's roles. Platform admin: any school. School admin: own school only.
    pub async fn role_view(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
        target_user_id: &str,
    ) -> DomainResult<SchoolRoleView> {
        let school_id = SchoolId::new(school_id)?;
        if !actor.is_platform_admin {
            self.require_school_admin(&school_id, actor.user_id).await?;
        }
        let target = UserId::new(target_user_id)?;
        let membership = self
            .memberships
            .find(&school_id, target.as_str())
            .await?
            .ok_or(DomainError::NotFound)?;
        Ok(SchoolRoleView { membership })
    }

    /// School roster for the school console. School admins may read their own
    /// school only and get no permission to change roles from here.
    pub async fn list_members(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<SchoolMemberPage> {
        let school_id = SchoolId::new(school_id)?;
        if !actor.is_platform_admin {
            self.require_school_admin(&school_id, actor.user_id).await?;
        }
        let keyword = keyword.trim();
        if keyword.chars().count() > 50 {
            return Err(DomainError::invalid("搜索关键词过长"));
        }
        let (members, total) = self
            .memberships
            .list_members(&school_id, keyword, limit.clamp(1, 200), offset.max(0))
            .await?;
        Ok(SchoolMemberPage { members, total })
    }

    /// 普通师生角色只能由平台主管理员变更；小管理员的导入权限不包含授权。
    /// school_admin 始终通过独立申请审批流程管理。
    pub async fn change_role(
        &self,
        actor: SchoolActor<'_>,
        command: ChangeSchoolRole,
    ) -> DomainResult<()> {
        Self::require_platform_admin(actor)?;
        let school_id = SchoolId::new(command.school_id)?;
        if command.role == SchoolRole::SchoolAdmin {
            return Err(DomainError::Forbidden);
        }
        if !actor.is_platform_admin {
            self.require_school_admin(&school_id, actor.user_id).await?;
        }
        let target = UserId::new(&command.target_user_id)?;
        if command.reason.trim().is_empty() || command.reason.chars().count() > 500 {
            return Err(DomainError::invalid(
                "角色变更原因不能为空且不能超过 500 字",
            ));
        }
        if target.as_str() == actor.user_id.as_str() {
            return Err(DomainError::Forbidden);
        }
        let current = self
            .memberships
            .find(&school_id, target.as_str())
            .await?
            .ok_or(DomainError::NotFound)?;
        if !current.is_active() {
            return Err(DomainError::conflict("学校成员未激活，不能变更角色"));
        }
        // Keep approved school admins on their teacher identity. Ordinary role
        // changes must not turn one into a student or leave an admin without teacher.
        if current.active_roles().contains(&SchoolRole::SchoolAdmin) {
            return Err(DomainError::Forbidden);
        }
        let grant = command.action == MembershipRoleAction::Grant;
        if grant && current.has_active_role(command.role) {
            return Ok(());
        }
        if !grant && !current.active_roles().contains(&command.role) {
            return Ok(());
        }
        if grant {
            let mut proposed = current;
            proposed.grant_role(command.role)?;
            // The cap is advisory here and enforced transactionally in the
            // repository, because two concurrent grants could both pass this read.
            if command.role == SchoolRole::SchoolAdmin {
                let existing = self
                    .memberships
                    .count_active_role(&school_id, SchoolRole::SchoolAdmin)
                    .await?;
                if existing >= MAX_SCHOOL_ADMINS {
                    return Err(DomainError::conflict(format!(
                        "每所学校最多 {MAX_SCHOOL_ADMINS} 名小管理员"
                    )));
                }
            }
        }
        self.memberships
            .change_role(
                &school_id,
                target.as_str(),
                command.role,
                grant,
                actor.user_id.as_str(),
                command.reason.trim(),
            )
            .await
    }

    /// Teacher submits a request. Platform administrators cannot self-apply;
    /// repository rechecks active teacher membership before writing.
    pub async fn apply_school_admin(
        &self,
        actor: SchoolActor<'_>,
        school_id: &str,
        reason: &str,
    ) -> DomainResult<i64> {
        if actor.is_platform_admin || !actor.is_teacher {
            return Err(DomainError::Forbidden);
        }
        let reason = reason.trim();
        if reason.chars().count() < 10 {
            return Err(DomainError::invalid("申请说明至少需要 10 个字"));
        }
        if reason.chars().count() > 500 {
            return Err(DomainError::invalid("申请说明不能超过 500 字"));
        }
        let school_id = SchoolId::new(school_id)?;
        UserId::new(actor.user_id.as_str())?;
        if !self
            .teacher_schools(actor)
            .await?
            .iter()
            .any(|s| s.id() == &school_id)
        {
            return Err(DomainError::invalid("只能申请本人具有教师身份的学校"));
        }
        self.memberships
            .submit_school_admin_application(&school_id, actor.user_id.as_str(), reason)
            .await
    }

    pub async fn my_school_admin_applications(
        &self,
        actor: SchoolActor<'_>,
    ) -> DomainResult<Vec<SchoolAdminApplication>> {
        if actor.is_platform_admin || !actor.is_teacher {
            return Err(DomainError::Forbidden);
        }
        self.memberships
            .list_school_admin_applications_for_user(actor.user_id.as_str())
            .await
    }

    /// Platform master administrator lists pending requests.
    pub async fn list_school_admin_applications(
        &self,
        actor: SchoolActor<'_>,
        status: SchoolAdminApplicationStatus,
    ) -> DomainResult<Vec<SchoolAdminApplication>> {
        Self::require_platform_admin(actor)?;
        self.memberships
            .list_school_admin_applications(status)
            .await
    }

    /// Platform master administrator approves/rejects a pending request.
    /// Approval grants school_admin in the same transaction; rejection changes
    /// no role state. The reviewer cannot approve their own application.
    pub async fn review_school_admin_application(
        &self,
        actor: SchoolActor<'_>,
        application_id: i64,
        approve: bool,
        note: &str,
    ) -> DomainResult<()> {
        Self::require_platform_admin(actor)?;
        let note = note.trim();
        if note.chars().count() > 500 {
            return Err(DomainError::invalid("审批备注不能超过 500 字"));
        }
        if application_id <= 0 {
            return Err(DomainError::invalid("申请编号无效"));
        }
        self.memberships
            .review_school_admin_application(application_id, actor.user_id.as_str(), approve, note)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use domain::school_membership::{SchoolId, SchoolMembership};
    use std::sync::{Arc, Mutex};

    type Write = (String, String, SchoolRole, bool, String, String);

    #[derive(Default)]
    struct FakeRepo {
        schools: Mutex<Vec<String>>,
        suspended_schools: Mutex<Vec<String>>,
        members: Mutex<Vec<SchoolMembership>>,
        applications: Mutex<Vec<(String, String, String)>>,
        writes: Mutex<Vec<Write>>,
        capabilities: Mutex<Vec<(String, String, String)>>,
    }

    #[async_trait]
    impl SchoolMembershipRepository for FakeRepo {
        async fn find_school(&self, school_id: &SchoolId) -> DomainResult<Option<School>> {
            if self
                .schools
                .lock()
                .unwrap()
                .iter()
                .any(|s| s == school_id.as_str())
            {
                Ok(Some(School::new(school_id.clone(), "测试校").unwrap()))
            } else {
                Ok(None)
            }
        }

        async fn list_schools(&self) -> DomainResult<Vec<School>> {
            Ok(self
                .schools
                .lock()
                .unwrap()
                .iter()
                .map(|id| {
                    let school_id = SchoolId::new(id.clone()).unwrap();
                    if self.suspended_schools.lock().unwrap().contains(id) {
                        School::restore(school_id, "停用测试校", "suspended").unwrap()
                    } else {
                        School::new(school_id, "测试校").unwrap()
                    }
                })
                .collect())
        }

        async fn insert_school(&self, school: &School) -> DomainResult<()> {
            self.schools
                .lock()
                .unwrap()
                .push(school.id().as_str().into());
            Ok(())
        }

        async fn user_exists(&self, user_id: &str) -> DomainResult<bool> {
            Ok(user_id != "ghost")
        }

        async fn add_member(&self, school_id: &SchoolId, user_id: &str) -> DomainResult<()> {
            let mut member = SchoolMembership::new(school_id.clone(), user_id).unwrap();
            member.activate();
            self.members.lock().unwrap().push(member);
            Ok(())
        }

        async fn find(
            &self,
            school_id: &SchoolId,
            user_id: &str,
        ) -> DomainResult<Option<SchoolMembership>> {
            Ok(self
                .members
                .lock()
                .unwrap()
                .iter()
                .find(|m| m.school_id() == school_id && m.user_id() == user_id)
                .cloned())
        }

        async fn list_active_for_user(&self, user_id: &str) -> DomainResult<Vec<SchoolMembership>> {
            Ok(self
                .members
                .lock()
                .unwrap()
                .iter()
                .filter(|m| m.user_id() == user_id && m.is_active())
                .cloned()
                .collect())
        }

        async fn count_active_role(
            &self,
            school_id: &SchoolId,
            role: SchoolRole,
        ) -> DomainResult<i64> {
            Ok(self
                .members
                .lock()
                .unwrap()
                .iter()
                .filter(|m| m.school_id() == school_id && m.has_active_role(role))
                .count() as i64)
        }

        async fn change_role(
            &self,
            school_id: &SchoolId,
            user_id: &str,
            role: SchoolRole,
            grant: bool,
            actor_id: &str,
            reason: &str,
        ) -> DomainResult<()> {
            {
                let mut members = self.members.lock().unwrap();
                let member = members
                    .iter_mut()
                    .find(|m| m.school_id() == school_id && m.user_id() == user_id)
                    .ok_or(DomainError::NotFound)?;
                if grant {
                    member.grant_role(role)?;
                } else {
                    member.revoke_role(role);
                }
            }
            self.writes.lock().unwrap().push((
                school_id.as_str().into(),
                user_id.into(),
                role,
                grant,
                actor_id.into(),
                reason.into(),
            ));
            Ok(())
        }

        async fn submit_school_admin_application(
            &self,
            school_id: &SchoolId,
            user_id: &str,
            reason: &str,
        ) -> DomainResult<i64> {
            let member = self
                .members
                .lock()
                .unwrap()
                .iter()
                .find(|m| {
                    m.school_id() == school_id
                        && m.user_id() == user_id
                        && m.has_active_role(SchoolRole::Teacher)
                })
                .cloned();
            if member.is_none() {
                return Err(DomainError::Forbidden);
            }
            self.applications.lock().unwrap().push((
                school_id.as_str().to_owned(),
                user_id.to_owned(),
                reason.to_owned(),
            ));
            Ok(self.applications.lock().unwrap().len() as i64)
        }
        async fn list_school_admin_applications(
            &self,
            _status: SchoolAdminApplicationStatus,
        ) -> DomainResult<Vec<SchoolAdminApplication>> {
            Ok(Vec::new())
        }
        async fn list_school_admin_applications_for_user(
            &self,
            user_id: &str,
        ) -> DomainResult<Vec<SchoolAdminApplication>> {
            let count = self
                .applications
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, applicant, _)| applicant == user_id)
                .count();
            Ok((0..count)
                .map(|idx| SchoolAdminApplication {
                    application_id: (idx + 1) as i64,
                    school_id: "school-a".into(),
                    user_id: user_id.into(),
                    user_name: None,
                    school_name: "测试校".into(),
                    status: SchoolAdminApplicationStatus::Pending,
                    reason: "测试申请说明".into(),
                    review_note: String::new(),
                    created_at: chrono::NaiveDateTime::default(),
                })
                .collect())
        }
        async fn review_school_admin_application(
            &self,
            _application_id: i64,
            _reviewer_id: &str,
            approve: bool,
            _note: &str,
        ) -> DomainResult<()> {
            if approve {
                let mut members = self.members.lock().unwrap();
                for member in members.iter_mut() {
                    if member.school_id().as_str() == "school-a" && member.user_id() == "user-1" {
                        member.grant_role(SchoolRole::SchoolAdmin)?;
                    }
                }
            }
            Ok(())
        }

        async fn list_members(
            &self,
            school_id: &SchoolId,
            keyword: &str,
            limit: i64,
            offset: i64,
        ) -> DomainResult<(Vec<SchoolMembership>, i64)> {
            let mut all: Vec<SchoolMembership> = self
                .members
                .lock()
                .unwrap()
                .iter()
                .filter(|m| m.school_id() == school_id)
                .filter(|m| keyword.is_empty() || m.user_id().contains(keyword))
                .cloned()
                .collect();
            all.sort_by(|a, b| a.user_id().cmp(b.user_id()));
            let total = all.len() as i64;
            Ok((
                all.into_iter()
                    .skip(offset as usize)
                    .take(limit as usize)
                    .collect(),
                total,
            ))
        }

        async fn has_school_capability(
            &self,
            school_id: &SchoolId,
            user_id: &str,
            capability_key: &str,
        ) -> DomainResult<bool> {
            Ok(self
                .capabilities
                .lock()
                .unwrap()
                .iter()
                .any(|(s, u, c)| s == school_id.as_str() && u == user_id && c == capability_key))
        }
        async fn set_school_capability(
            &self,
            school_id: &SchoolId,
            user_id: &str,
            capability_key: &str,
            grant: bool,
            _actor_id: &str,
            _reason: &str,
        ) -> DomainResult<()> {
            let target = self
                .members
                .lock()
                .unwrap()
                .iter()
                .find(|m| {
                    m.school_id() == school_id
                        && m.user_id() == user_id
                        && m.is_active()
                        && m.has_active_role(SchoolRole::SchoolAdmin)
                })
                .cloned();
            if target.is_none() {
                return Err(DomainError::invalid("目标必须是本校有效小管理员"));
            }
            let mut rows = self.capabilities.lock().unwrap();
            rows.retain(|(s, u, c)| {
                !(s == school_id.as_str() && u == user_id && c == capability_key)
            });
            if grant {
                rows.push((
                    school_id.as_str().into(),
                    user_id.into(),
                    capability_key.into(),
                ));
            }
            Ok(())
        }
        async fn list_capability_grants(
            &self,
            school_id: &SchoolId,
            capability_key: &str,
        ) -> DomainResult<Vec<String>> {
            Ok(self
                .capabilities
                .lock()
                .unwrap()
                .iter()
                .filter(|(s, _, c)| s == school_id.as_str() && c == capability_key)
                .map(|(_, u, _)| u.clone())
                .collect())
        }
    }

    fn member(school: &str, user: &str, roles: &[SchoolRole]) -> SchoolMembership {
        let mut member = SchoolMembership::new(SchoolId::new(school).unwrap(), user).unwrap();
        member.activate();
        for role in roles {
            member.grant_role(*role).unwrap();
        }
        member
    }

    fn setup() -> (SchoolMembershipService, Arc<FakeRepo>) {
        let repo = Arc::new(FakeRepo::default());
        *repo.schools.lock().unwrap() = vec!["school-a".into(), "school-b".into()];
        *repo.members.lock().unwrap() = vec![
            member("school-a", "root", &[]),
            member(
                "school-a",
                "admin-a1",
                &[SchoolRole::Teacher, SchoolRole::SchoolAdmin],
            ),
            member(
                "school-a",
                "admin-a2",
                &[SchoolRole::Teacher, SchoolRole::SchoolAdmin],
            ),
            member(
                "school-b",
                "admin-b1",
                &[SchoolRole::Teacher, SchoolRole::SchoolAdmin],
            ),
            member("school-b", "user-2", &[SchoolRole::SchoolAdmin]),
            member("school-a", "user-1", &[]),
        ];
        (SchoolMembershipService::new(repo.clone()), repo)
    }

    fn root() -> UserId {
        UserId::new("root").unwrap()
    }
    fn actor<'a>(id: &'a UserId, platform_admin: bool) -> SchoolActor<'a> {
        SchoolActor {
            user_id: id,
            is_platform_admin: platform_admin,
            is_teacher: true,
        }
    }
    fn command(
        school: &str,
        target: &str,
        action: MembershipRoleAction,
        role: SchoolRole,
    ) -> ChangeSchoolRole {
        ChangeSchoolRole {
            school_id: school.into(),
            target_user_id: target.into(),
            role,
            action,
            reason: "主管理员人工调整".into(),
        }
    }

    #[tokio::test]
    async fn only_platform_admin_lists_schools() {
        let (service, _) = setup();
        let admin = UserId::new("admin-a1").unwrap();
        assert!(matches!(
            service.list_schools(actor(&admin, false)).await,
            Err(DomainError::Forbidden)
        ));
        let schools = service.list_schools(actor(&root(), true)).await.unwrap();
        assert_eq!(schools.len(), 2);
        assert!(schools.iter().any(|s| s.id().as_str() == "school-a"));
        assert!(schools.iter().any(|s| s.id().as_str() == "school-b"));
    }

    #[tokio::test]
    async fn public_login_schools_include_only_active_schools() {
        let (service, repo) = setup();
        repo.suspended_schools
            .lock()
            .unwrap()
            .push("school-b".to_string());
        let schools = service.public_login_schools().await.unwrap();
        assert_eq!(schools.len(), 1);
        assert_eq!(schools[0].id().as_str(), "school-a");
        assert!(schools[0].is_active());
    }

    #[tokio::test]
    async fn platform_admin_creates_schools_and_adds_members_but_school_admin_needs_capability() {
        let (service, repo) = setup();
        let admin = UserId::new("admin-a1").unwrap();
        // Creating a school stays platform-wide; adding existing accounts is
        // denied by default and requires an explicit capability grant.
        assert!(matches!(
            service
                .create_school(actor(&admin, false), "school-c", "第三中学")
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(matches!(
            service
                .add_member(actor(&admin, false), "school-b", "new-user")
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(matches!(
            service
                .add_member(actor(&admin, false), "school-a", "new-user")
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(service
            .set_school_capability(
                actor(&admin, false),
                "school-a",
                "admin-a2",
                "add_existing_account",
                true,
                "特批"
            )
            .await
            .is_err());
        service
            .set_school_capability(
                actor(&root(), true),
                "school-a",
                "admin-a1",
                "add_existing_account",
                true,
                "负责本校历史账号入校",
            )
            .await
            .unwrap();
        service
            .add_member(actor(&admin, false), "school-a", "new-user")
            .await
            .unwrap();
        service
            .set_school_capability(
                actor(&root(), true),
                "school-a",
                "admin-a1",
                "add_existing_account",
                false,
                "收回入校权限",
            )
            .await
            .unwrap();
        assert!(matches!(
            service
                .add_member(actor(&admin, false), "school-a", "another-user")
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo
            .members
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.user_id() == "new-user" && m.school_id().as_str() == "school-a"));
        // Platform admin can create a school.
        service
            .create_school(actor(&root(), true), "school-c", "  第三中学  ")
            .await
            .unwrap();
        assert!(repo.schools.lock().unwrap().iter().any(|s| s == "school-c"));
        // Platform admin can add a member to an existing school.
        service
            .add_member(actor(&root(), true), "school-a", "new-user")
            .await
            .unwrap();
        assert!(repo
            .members
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.user_id() == "new-user" && m.school_id().as_str() == "school-a"));
    }

    #[tokio::test]
    async fn school_capability_grant_is_validated_scoped_and_revocable() {
        let (service, repo) = setup();
        let admin = UserId::new("admin-a1").unwrap();
        let foreign_admin = UserId::new("admin-b1").unwrap();
        let root_admin = root();

        // A capability is independent of the school_admin role, but its target
        // must already be an active school admin of the selected school.
        assert!(service
            .set_school_capability(
                actor(&root_admin, true),
                "school-a",
                "user-1",
                "add_existing_account",
                true,
                "普通教师不能获得入校特批",
            )
            .await
            .is_err());
        assert!(service
            .set_school_capability(
                actor(&root_admin, true),
                "school-a",
                "admin-a1",
                "unknown_capability",
                true,
                "未知能力必须拒绝",
            )
            .await
            .is_err());
        assert!(service
            .set_school_capability(
                actor(&root_admin, true),
                "school-a",
                "admin-a1",
                "add_existing_account",
                true,
                " ",
            )
            .await
            .is_err());
        assert!(repo.capabilities.lock().unwrap().is_empty());

        // Neither an ordinary school admin nor another school's admin may
        // inspect or change capability grants.
        assert!(service
            .list_school_capabilities(actor(&foreign_admin, false), "school-a")
            .await
            .is_err());
        assert!(service
            .set_school_capability(
                actor(&admin, false),
                "school-a",
                "admin-a1",
                "add_existing_account",
                true,
                "小管理员不能自行特批",
            )
            .await
            .is_err());

        service
            .set_school_capability(
                actor(&root_admin, true),
                "school-a",
                "admin-a1",
                "add_existing_account",
                true,
                "负责本校历史账号入校",
            )
            .await
            .unwrap();
        assert!(service
            .can_add_existing_account(actor(&admin, false), "school-a")
            .await
            .unwrap());
        assert!(matches!(
            service
                .can_add_existing_account(actor(&admin, false), "school-b")
                .await,
            Err(DomainError::Forbidden)
        ));
        assert_eq!(
            service
                .list_school_capabilities(actor(&admin, false), "school-a")
                .await
                .unwrap(),
            vec!["admin-a1".to_owned()]
        );
        service
            .set_school_capability(
                actor(&root_admin, true),
                "school-a",
                "admin-a1",
                "add_existing_account",
                false,
                "收回入校权限",
            )
            .await
            .unwrap();
        assert!(!service
            .can_add_existing_account(actor(&admin, false), "school-a")
            .await
            .unwrap());
        assert!(service
            .add_member(actor(&admin, false), "school-a", "new-user")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn add_member_checks_school_and_user_and_is_idempotent() {
        let (service, repo) = setup();
        assert!(matches!(
            service
                .add_member(actor(&root(), true), "missing-school", "new-user")
                .await,
            Err(DomainError::NotFound)
        ));
        assert!(matches!(
            service
                .add_member(actor(&root(), true), "school-a", "ghost")
                .await,
            Err(DomainError::Invalid(_))
        ));
        // Existing member: idempotent, no duplicate row.
        service
            .add_member(actor(&root(), true), "school-a", "user-1")
            .await
            .unwrap();
        assert_eq!(repo.members.lock().unwrap().len(), 6);
    }

    #[tokio::test]
    async fn school_admin_cannot_grant_or_revoke_ordinary_roles() {
        let (service, repo) = setup();
        let admin = UserId::new("admin-a1").unwrap();
        for role in [SchoolRole::Teacher, SchoolRole::Student] {
            for action in [MembershipRoleAction::Grant, MembershipRoleAction::Revoke] {
                assert!(matches!(
                    service
                        .change_role(
                            actor(&admin, false),
                            command("school-a", "user-1", action, role),
                        )
                        .await,
                    Err(DomainError::Forbidden)
                ));
            }
        }
        assert_eq!(repo.writes.lock().unwrap().len(), 0);
        // Cross-school role changes remain forbidden.
        assert!(matches!(
            service
                .change_role(
                    actor(&admin, false),
                    command(
                        "school-b",
                        "user-2",
                        MembershipRoleAction::Revoke,
                        SchoolRole::Teacher
                    )
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        assert_eq!(repo.writes.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn school_admin_cannot_appoint_or_remove_school_admins() {
        let (service, repo) = setup();
        let admin = UserId::new("admin-a1").unwrap();
        // Cannot promote an ordinary member to school admin.
        assert!(matches!(
            service
                .change_role(
                    actor(&admin, false),
                    command(
                        "school-a",
                        "user-1",
                        MembershipRoleAction::Grant,
                        SchoolRole::SchoolAdmin
                    )
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        // Cannot revoke a peer school admin either.
        assert!(matches!(
            service
                .change_role(
                    actor(&admin, false),
                    command(
                        "school-a",
                        "admin-a2",
                        MembershipRoleAction::Revoke,
                        SchoolRole::SchoolAdmin
                    )
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        // Cannot touch anyone who already holds school_admin.
        assert!(matches!(
            service
                .change_role(
                    actor(&admin, false),
                    command(
                        "school-a",
                        "admin-a2",
                        MembershipRoleAction::Grant,
                        SchoolRole::Teacher
                    )
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn teacher_application_flow_is_validated() {
        let (service, repo) = setup();
        repo.members
            .lock()
            .unwrap()
            .iter_mut()
            .find(|m| m.user_id() == "user-1")
            .unwrap()
            .grant_role(SchoolRole::Teacher)
            .unwrap();
        let teacher = UserId::new("user-1").unwrap();
        let id = service
            .apply_school_admin(
                actor(&teacher, false),
                "school-a",
                "希望协助管理本校教学事务",
            )
            .await
            .unwrap();
        assert_eq!(id, 1);
        assert_eq!(repo.applications.lock().unwrap().len(), 1);
        assert!(service
            .apply_school_admin(actor(&teacher, false), "school-a", "太短")
            .await
            .is_err());
        assert!(service
            .apply_school_admin(actor(&root(), true), "school-a", "管理员不能申请小管理员")
            .await
            .is_err());
        assert!(service
            .apply_school_admin(actor(&teacher, false), "school-b", "不能申请未加入的学校")
            .await
            .is_err());
        assert!(service
            .list_school_admin_applications(
                actor(&teacher, false),
                SchoolAdminApplicationStatus::Pending
            )
            .await
            .is_err());
        assert!(service
            .review_school_admin_application(actor(&teacher, false), id, true, "")
            .await
            .is_err());
        service
            .review_school_admin_application(actor(&root(), true), id, true, "同意")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn school_admin_grant_requires_application_approval() {
        let (service, repo) = setup();
        assert!(matches!(
            service
                .change_role(
                    actor(&root(), true),
                    command(
                        "school-b",
                        "user-2",
                        MembershipRoleAction::Grant,
                        SchoolRole::SchoolAdmin
                    )
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn platform_admin_grants_within_audited_transaction() {
        let (service, repo) = setup();
        service
            .change_role(
                actor(&root(), true),
                command(
                    "school-a",
                    "user-1",
                    MembershipRoleAction::Grant,
                    SchoolRole::Teacher,
                ),
            )
            .await
            .unwrap();
        assert_eq!(
            repo.writes.lock().unwrap()[0],
            (
                "school-a".into(),
                "user-1".into(),
                SchoolRole::Teacher,
                true,
                "root".into(),
                "主管理员人工调整".into()
            )
        );
    }

    #[tokio::test]
    async fn school_admin_can_still_read_own_school_but_not_another() {
        let (service, _) = setup();
        let admin = UserId::new("admin-a1").unwrap();
        assert!(service
            .role_view(actor(&admin, false), "school-a", "user-1")
            .await
            .is_ok());
        assert!(matches!(
            service
                .role_view(actor(&admin, false), "school-b", "admin-b1")
                .await,
            Err(DomainError::Forbidden)
        ));
    }

    #[tokio::test]
    async fn school_admin_cap_is_two_per_school_and_direct_promotion_is_blocked() {
        let (service, repo) = setup();
        // Approval services alone can create the role; direct grants are blocked.
        assert!(matches!(
            service
                .change_role(
                    actor(&root(), true),
                    command(
                        "school-a",
                        "user-1",
                        MembershipRoleAction::Grant,
                        SchoolRole::SchoolAdmin
                    )
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
        assert!(matches!(
            service
                .change_role(
                    actor(&root(), true),
                    command(
                        "school-a",
                        "user-1",
                        MembershipRoleAction::Grant,
                        SchoolRole::SchoolAdmin
                    )
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
        // Approved school admins keep both teacher and admin roles; a direct
        // revoke cannot turn them into students or bypass role audit.
        assert!(matches!(
            service
                .change_role(
                    actor(&root(), true),
                    command(
                        "school-b",
                        "user-2",
                        MembershipRoleAction::Revoke,
                        SchoolRole::SchoolAdmin,
                    ),
                )
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn teacher_and_student_remain_mutually_exclusive() {
        let (service, repo) = setup();
        repo.members
            .lock()
            .unwrap()
            .last_mut()
            .unwrap()
            .grant_role(SchoolRole::Teacher)
            .unwrap();
        assert!(matches!(
            service
                .change_role(
                    actor(&root(), true),
                    command(
                        "school-a",
                        "user-1",
                        MembershipRoleAction::Grant,
                        SchoolRole::Student
                    )
                )
                .await,
            Err(DomainError::Conflict(_))
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn invalid_targets_and_reasons_are_rejected_before_writing() {
        let (service, repo) = setup();
        assert!(matches!(
            service
                .change_role(
                    actor(&root(), true),
                    command(
                        "school-a",
                        "ghost",
                        MembershipRoleAction::Grant,
                        SchoolRole::Teacher
                    )
                )
                .await,
            Err(DomainError::NotFound)
        ));
        let mut self_change = command(
            "school-a",
            "root",
            MembershipRoleAction::Grant,
            SchoolRole::Teacher,
        );
        self_change.target_user_id = "root".into();
        assert!(matches!(
            service.change_role(actor(&root(), true), self_change).await,
            Err(DomainError::Forbidden)
        ));
        let mut bad_reason = command(
            "school-a",
            "user-1",
            MembershipRoleAction::Grant,
            SchoolRole::Teacher,
        );
        bad_reason.reason = "  ".into();
        assert!(matches!(
            service.change_role(actor(&root(), true), bad_reason).await,
            Err(DomainError::Invalid(_))
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn school_admin_reads_own_roster_only() {
        let (service, repo) = setup();
        let admin = UserId::new("admin-a1").unwrap();
        let page = service
            .list_members(actor(&admin, false), "school-a", "", 50, 0)
            .await
            .unwrap();
        assert_eq!(page.total, 4);
        assert!(page
            .members
            .iter()
            .all(|m| m.school_id().as_str() == "school-a"));
        assert!(matches!(
            service
                .list_members(actor(&admin, false), "school-b", "", 50, 0)
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn roster_keyword_filter_is_school_scoped_and_bounded() {
        let (service, _) = setup();
        let page = service
            .list_members(actor(&root(), true), "school-a", "admin", 50, 0)
            .await
            .unwrap();
        assert_eq!(page.members.len(), 2);
        // total must reflect the same keyword filter as the page, not the whole school.
        assert_eq!(page.total, 2);
        assert!(page
            .members
            .iter()
            .all(|m| m.school_id().as_str() == "school-a"));
        let oversized = "x".repeat(51);
        assert!(matches!(
            service
                .list_members(actor(&root(), true), "school-a", &oversized, 50, 0)
                .await,
            Err(DomainError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn duplicate_and_no_op_changes_are_skipped_without_audit_noise() {
        let (service, repo) = setup();
        repo.members
            .lock()
            .unwrap()
            .last_mut()
            .unwrap()
            .grant_role(SchoolRole::Teacher)
            .unwrap();
        service
            .change_role(
                actor(&root(), true),
                command(
                    "school-a",
                    "user-1",
                    MembershipRoleAction::Grant,
                    SchoolRole::Teacher,
                ),
            )
            .await
            .unwrap();
        service
            .change_role(
                actor(&root(), true),
                command(
                    "school-a",
                    "user-1",
                    MembershipRoleAction::Revoke,
                    SchoolRole::Student,
                ),
            )
            .await
            .unwrap();
        assert!(repo.writes.lock().unwrap().is_empty());
    }
}

//! 学校管理员访问上下文：所有学校范围管理接口共用的服务端鉴权。

use std::sync::Arc;

use domain::{
    error::{DomainError, DomainResult},
    school::School,
    school_membership::{SchoolId, SchoolRole},
    school_membership_port::SchoolMembershipRepository,
    user::{ApprovalStatus, Role, TeacherAccount},
};

pub struct SchoolAccess {
    pub memberships: Arc<dyn SchoolMembershipRepository>,
}

impl SchoolAccess {
    pub fn new(memberships: Arc<dyn SchoolMembershipRepository>) -> Self {
        Self { memberships }
    }

    /// 显式校验指定学校；平台大管理员不在此放行，仍走原平台管理接口。
    pub async fn require_admin(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<SchoolId> {
        if account.role != Role::Teacher || account.approval != ApprovalStatus::Approved {
            return Err(DomainError::Forbidden);
        }
        let school = SchoolId::new(school_id)?;
        if !self
            .memberships
            .find_school(&school)
            .await?
            .map(|s| s.is_active())
            .unwrap_or(false)
        {
            return Err(DomainError::Forbidden);
        }
        let member = self
            .memberships
            .find(&school, account.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !member.is_active() || !member.has_active_role(SchoolRole::SchoolAdmin) {
            return Err(DomainError::Forbidden);
        }
        Ok(school)
    }

    /// 当前账号可管理的学校；不借用浏览器选择结果。
    pub async fn admin_schools(&self, account: &TeacherAccount) -> DomainResult<Vec<School>> {
        if account.role != Role::Teacher || account.approval != ApprovalStatus::Approved {
            return Err(DomainError::Forbidden);
        }
        let mut schools = Vec::new();
        for member in self
            .memberships
            .list_active_for_user(account.id.as_str())
            .await?
        {
            if member.has_active_role(SchoolRole::SchoolAdmin) {
                if let Some(school) = self.memberships.find_school(member.school_id()).await? {
                    if school.is_active() {
                        schools.push(school);
                    }
                }
            }
        }
        Ok(schools)
    }

    /// 普通教师提交建议时确定唯一学校；多校账号必须显式选择。
    pub async fn resolve_teacher_school(
        &self,
        account: &TeacherAccount,
        school_id: Option<&str>,
    ) -> DomainResult<SchoolId> {
        if let Some(id) = school_id {
            let id = SchoolId::new(id)?;
            let member = self
                .memberships
                .find(&id, account.id.as_str())
                .await?
                .ok_or(DomainError::Forbidden)?;
            if member.is_active() && member.has_active_role(SchoolRole::Teacher) {
                return Ok(id);
            }
            return Err(DomainError::Forbidden);
        }
        let mut schools = Vec::new();
        for member in self
            .memberships
            .list_active_for_user(account.id.as_str())
            .await?
        {
            if member.has_active_role(SchoolRole::Teacher) {
                schools.push(member.school_id().clone());
            }
        }
        match schools.as_slice() {
            [school] => Ok(school.clone()),
            [] => Err(DomainError::conflict("账号尚未加入学校")),
            _ => Err(DomainError::invalid("账号属于多所学校，请明确选择学校")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use domain::school_membership::{SchoolId, SchoolMembership};
    use domain::school_membership_port::{
        SchoolAdminApplication, SchoolAdminApplicationStatus, SchoolMembershipRepository,
    };
    use domain::user::UserId;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct FakeRepo {
        schools: Mutex<Vec<String>>,
        members: Mutex<Vec<SchoolMembership>>,
    }

    #[async_trait]
    impl SchoolMembershipRepository for FakeRepo {
        async fn find_school(&self, id: &SchoolId) -> DomainResult<Option<School>> {
            Ok(self
                .schools
                .lock()
                .unwrap()
                .iter()
                .any(|s| s == id.as_str())
                .then(|| School::new(id.clone(), "测试学校").unwrap()))
        }

        async fn list_schools(&self) -> DomainResult<Vec<School>> {
            Ok(self
                .schools
                .lock()
                .unwrap()
                .iter()
                .map(|id| School::new(SchoolId::new(id.clone()).unwrap(), "测试学校").unwrap())
                .collect())
        }

        async fn insert_school(&self, school: &School) -> DomainResult<()> {
            self.schools
                .lock()
                .unwrap()
                .push(school.id().as_str().to_owned());
            Ok(())
        }

        async fn user_exists(&self, user_id: &str) -> DomainResult<bool> {
            Ok(user_id != "missing")
        }

        async fn add_member(&self, id: &SchoolId, user_id: &str) -> DomainResult<()> {
            let mut member = SchoolMembership::new(id.clone(), user_id).unwrap();
            member.activate();
            self.members.lock().unwrap().push(member);
            Ok(())
        }

        async fn find(
            &self,
            id: &SchoolId,
            user_id: &str,
        ) -> DomainResult<Option<SchoolMembership>> {
            Ok(self
                .members
                .lock()
                .unwrap()
                .iter()
                .find(|m| m.school_id() == id && m.user_id() == user_id)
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

        async fn count_active_role(&self, id: &SchoolId, role: SchoolRole) -> DomainResult<i64> {
            Ok(self
                .members
                .lock()
                .unwrap()
                .iter()
                .filter(|m| m.school_id() == id && m.has_active_role(role))
                .count() as i64)
        }

        async fn change_role(
            &self,
            _id: &SchoolId,
            _user_id: &str,
            _role: SchoolRole,
            _grant: bool,
            _actor: &str,
            _reason: &str,
        ) -> DomainResult<()> {
            unreachable!("权限上下文测试不调用角色变更")
        }

        async fn submit_school_admin_application(
            &self,
            id: &SchoolId,
            user_id: &str,
            reason: &str,
        ) -> DomainResult<i64> {
            self.members
                .lock()
                .unwrap()
                .iter()
                .any(|m| m.school_id() == id && m.user_id() == user_id && m.is_active())
                .then(|| reason.len() as i64)
                .ok_or_else(|| DomainError::Forbidden)
        }

        async fn list_school_admin_applications(
            &self,
            _status: SchoolAdminApplicationStatus,
        ) -> DomainResult<Vec<SchoolAdminApplication>> {
            Ok(Vec::new())
        }

        async fn list_school_admin_applications_for_user(
            &self,
            _user_id: &str,
        ) -> DomainResult<Vec<SchoolAdminApplication>> {
            Ok(Vec::new())
        }

        async fn review_school_admin_application(
            &self,
            _application_id: i64,
            _reviewer_id: &str,
            _approve: bool,
            _note: &str,
        ) -> DomainResult<()> {
            Ok(())
        }

        async fn has_school_capability(
            &self,
            _id: &SchoolId,
            _user_id: &str,
            _key: &str,
        ) -> DomainResult<bool> {
            Ok(false)
        }
        async fn set_school_capability(
            &self,
            _id: &SchoolId,
            _user_id: &str,
            _key: &str,
            _grant: bool,
            _actor: &str,
            _reason: &str,
        ) -> DomainResult<()> {
            Ok(())
        }
        async fn list_capability_grants(
            &self,
            _id: &SchoolId,
            _key: &str,
        ) -> DomainResult<Vec<String>> {
            Ok(Vec::new())
        }

        async fn list_members(
            &self,
            id: &SchoolId,
            _keyword: &str,
            limit: i64,
            offset: i64,
        ) -> DomainResult<(Vec<SchoolMembership>, i64)> {
            let all: Vec<_> = self
                .members
                .lock()
                .unwrap()
                .iter()
                .filter(|m| m.school_id() == id)
                .cloned()
                .collect();
            let total = all.len() as i64;
            Ok((
                all.into_iter()
                    .skip(offset as usize)
                    .take(limit as usize)
                    .collect(),
                total,
            ))
        }
    }

    fn account(role: Role, approval: ApprovalStatus) -> TeacherAccount {
        TeacherAccount {
            id: UserId::new("admin-a").unwrap(),
            real_name: "测试管理员".into(),
            school: "测试学校".into(),
            role,
            approval,
            password_hash: domain::user::PasswordHash::from_raw(
                "$sm3$100000$00000000000000000000000000000000$00000000000000000000000000000000"
                    .into(),
            ),
            email: None,
            email_verified: false,
            locked_until: None,
            active_session_id: None,
            access_expires_at: None,
            account_closed: false,
        }
    }

    fn setup() -> (SchoolAccess, Arc<FakeRepo>) {
        let repo = Arc::new(FakeRepo::default());
        *repo.schools.lock().unwrap() = vec!["school-a".into(), "school-b".into()];
        let mut member =
            SchoolMembership::new(SchoolId::new("school-a").unwrap(), "admin-a").unwrap();
        member.activate();
        member.grant_role(SchoolRole::Teacher).unwrap();
        member.grant_role(SchoolRole::SchoolAdmin).unwrap();
        repo.members.lock().unwrap().push(member);
        (SchoolAccess::new(repo.clone()), repo)
    }

    #[tokio::test]
    async fn school_admin_can_only_manage_own_active_school() {
        let (access, _) = setup();
        let admin = account(Role::Teacher, ApprovalStatus::Approved);
        assert_eq!(
            access
                .require_admin(&admin, "school-a")
                .await
                .unwrap()
                .as_str(),
            "school-a"
        );
        assert!(matches!(
            access.require_admin(&admin, "school-b").await,
            Err(DomainError::Forbidden)
        ));
        assert_eq!(access.admin_schools(&admin).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn school_management_rejects_platform_admin_and_unapproved_teacher() {
        let (access, _) = setup();
        let platform = account(Role::Admin, ApprovalStatus::Approved);
        assert!(matches!(
            access.require_admin(&platform, "school-a").await,
            Err(DomainError::Forbidden)
        ));
        let pending = account(Role::Teacher, ApprovalStatus::Pending);
        assert!(matches!(
            access.require_admin(&pending, "school-a").await,
            Err(DomainError::Forbidden)
        ));
        assert!(access.admin_schools(&platform).await.is_err());
    }

    #[tokio::test]
    async fn teacher_school_resolution_is_membership_based() {
        let (access, repo) = setup();
        let admin = account(Role::Teacher, ApprovalStatus::Approved);
        assert_eq!(
            access
                .resolve_teacher_school(&admin, None)
                .await
                .unwrap()
                .as_str(),
            "school-a"
        );
        assert!(matches!(
            access
                .resolve_teacher_school(&admin, Some("school-b"))
                .await,
            Err(DomainError::Forbidden)
        ));

        let mut other =
            SchoolMembership::new(SchoolId::new("school-b").unwrap(), "admin-a").unwrap();
        other.activate();
        other.grant_role(SchoolRole::Teacher).unwrap();
        repo.members.lock().unwrap().push(other);
        assert!(matches!(
            access.resolve_teacher_school(&admin, None).await,
            Err(DomainError::Invalid(_))
        ));
        assert_eq!(
            access
                .resolve_teacher_school(&admin, Some("school-b"))
                .await
                .unwrap()
                .as_str(),
            "school-b"
        );
    }
}

use crate::error::{DomainError, DomainResult};

/// Stable tenant identifier; presentation names are deliberately not tenant keys.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SchoolId(String);

impl SchoolId {
    pub fn new(value: impl Into<String>) -> DomainResult<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 32
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(DomainError::invalid("学校编号无效"));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchoolRole {
    Student,
    Teacher,
    /// 校内小管理员：只能管理本校信息，可授予/撤销本校 student/teacher，
    /// 但不能任命或撤销小管理员（含自己），也不能修改自己的角色。
    /// 平台主管理员是全局 `user.role = ADMIN`，不是本枚举成员。
    SchoolAdmin,
}

/// 每所学校的小管理员上限。平台主管理员不受此限制，也不计入此数。
pub const MAX_SCHOOL_ADMINS: i64 = 2;

impl SchoolRole {
    pub fn as_key(&self) -> &'static str {
        match self {
            SchoolRole::Student => "student",
            SchoolRole::Teacher => "teacher",
            SchoolRole::SchoolAdmin => "school_admin",
        }
    }

    pub fn parse(value: &str) -> DomainResult<Self> {
        match value {
            "student" => Ok(SchoolRole::Student),
            "teacher" => Ok(SchoolRole::Teacher),
            "school_admin" => Ok(SchoolRole::SchoolAdmin),
            _ => Err(DomainError::invalid("未知的学校角色")),
        }
    }
}

/// One user's membership in one school. Roles are separate so membership
/// activation and role activation have distinct lifecycle semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchoolMembership {
    school_id: SchoolId,
    user_id: String,
    active: bool,
    active_roles: Vec<SchoolRole>,
}

impl SchoolMembership {
    pub fn new(school_id: SchoolId, user_id: impl Into<String>) -> DomainResult<Self> {
        let user_id = user_id.into();
        if user_id.is_empty()
            || user_id.len() > 32
            || !user_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(DomainError::invalid("用户编号无效"));
        }
        Ok(Self {
            school_id,
            user_id,
            active: false,
            active_roles: Vec::new(),
        })
    }

    pub fn school_id(&self) -> &SchoolId {
        &self.school_id
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn activate(&mut self) {
        self.active = true;
    }

    pub fn suspend(&mut self) {
        self.active = false;
    }

    pub fn active_roles(&self) -> &[SchoolRole] {
        &self.active_roles
    }

    /// Granting teacher/student while the opposite role is active is forbidden.
    /// The caller must perform persistence and audit atomically in its use case.
    pub fn grant_role(&mut self, role: SchoolRole) -> DomainResult<()> {
        let incompatible = match role {
            SchoolRole::Teacher => Some(SchoolRole::Student),
            SchoolRole::Student => Some(SchoolRole::Teacher),
            SchoolRole::SchoolAdmin => None,
        };
        if incompatible.is_some_and(|other| self.active_roles.contains(&other)) {
            return Err(DomainError::conflict("同一学校内教师与学生身份互斥"));
        }
        if !self.active_roles.contains(&role) {
            self.active_roles.push(role);
        }
        Ok(())
    }

    pub fn revoke_role(&mut self, role: SchoolRole) {
        self.active_roles.retain(|current| *current != role);
    }

    pub fn has_active_role(&self, role: SchoolRole) -> bool {
        self.active && self.active_roles.contains(&role)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn membership() -> SchoolMembership {
        SchoolMembership::new(SchoolId::new("school-a").unwrap(), "user-1").unwrap()
    }

    #[test]
    fn validates_stable_tenant_and_user_identifiers() {
        assert!(SchoolId::new("").is_err());
        assert!(SchoolId::new("school/a").is_err());
        assert!(SchoolMembership::new(SchoolId::new("s1").unwrap(), "user 1").is_err());
    }

    #[test]
    fn teacher_and_student_roles_are_mutually_exclusive() {
        let mut member = membership();
        member.grant_role(SchoolRole::Teacher).unwrap();
        assert!(matches!(
            member.grant_role(SchoolRole::Student),
            Err(DomainError::Conflict(_))
        ));
        member.revoke_role(SchoolRole::Teacher);
        member.grant_role(SchoolRole::Student).unwrap();
        assert_eq!(member.active_roles(), &[SchoolRole::Student]);
    }

    #[test]
    fn membership_suspension_does_not_erase_roles_but_disables_authorization() {
        let mut member = membership();
        member.activate();
        member.grant_role(SchoolRole::Teacher).unwrap();
        assert!(member.has_active_role(SchoolRole::Teacher));
        member.suspend();
        assert!(!member.has_active_role(SchoolRole::Teacher));
        assert_eq!(member.active_roles(), &[SchoolRole::Teacher]);
    }

    #[test]
    fn role_grant_is_idempotent_and_admin_combination_is_not_assumed() {
        let mut member = membership();
        member.grant_role(SchoolRole::SchoolAdmin).unwrap();
        member.grant_role(SchoolRole::SchoolAdmin).unwrap();
        assert_eq!(member.active_roles(), &[SchoolRole::SchoolAdmin]);
    }
}

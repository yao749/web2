use crate::error::{DomainError, DomainResult};
use chrono::{DateTime, Utc};

/// 学号 / 工号：1~32 位，字母数字与 - _ 。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserId(String);

impl UserId {
    pub fn new(raw: &str) -> DomainResult<Self> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 32 {
            return Err(DomainError::invalid("工号/账号长度需在 1~32 个字符之间"));
        }
        if !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DomainError::invalid("账号只能包含字母、数字、- 和 _"));
        }
        Ok(UserId(s.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for UserId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// 明文口令（只在注册/登录的瞬间存在，不落库）。
#[derive(Debug, Clone)]
pub struct Password(String);

impl Password {
    pub fn new(raw: &str) -> DomainResult<Self> {
        let n = raw.chars().count();
        if n < 8 {
            return Err(DomainError::invalid("口令至少 8 位"));
        }
        if n > 64 {
            return Err(DomainError::invalid("口令不能超过 64 位"));
        }
        // 常见弱口令黑名单 + 全同字符：避免弱口令抵消 SM3 的暴力破解成本
        let lower = raw.to_ascii_lowercase();
        const WEAK: &[&str] = &[
            "password",
            "12345678",
            "123456789",
            "1234567890",
            "abcdefgh",
            "abcd1234",
            "qwertyui",
            "qwerty123",
            "admin123",
            "root1234",
            "11111111",
            "00000000",
            "88888888",
            "pass1234",
            "a12345678",
            "abc12345",
        ];
        if WEAK.contains(&lower.as_str()) {
            return Err(DomainError::invalid("口令过于常见，请换一个"));
        }
        let first = raw.chars().next().unwrap_or(' ');
        if raw.chars().all(|c| c == first) {
            return Err(DomainError::invalid("口令不能是同一个字符重复"));
        }
        Ok(Password(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 已加密的口令（`$sm3$...` 或历史 BCrypt 串）。
#[derive(Debug, Clone)]
pub struct PasswordHash(String);

impl PasswordHash {
    pub fn from_raw(raw: String) -> Self {
        PasswordHash(raw)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Student,
    Teacher,
    /// 有固定使用期限的临时教师身份，业务权限与教师一致。
    Intern,
    Admin,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Student => "STUDENT",
            Role::Teacher => "TEACHER",
            Role::Intern => "INTERN",
            Role::Admin => "ADMIN",
        }
    }

    pub fn parse(raw: &str) -> DomainResult<Self> {
        match raw.to_ascii_uppercase().as_str() {
            "STUDENT" => Ok(Role::Student),
            "TEACHER" => Ok(Role::Teacher),
            "INTERN" => Ok(Role::Intern),
            "ADMIN" => Ok(Role::Admin),
            other => Err(DomainError::invalid(format!("未知角色 {other}"))),
        }
    }

    pub fn can_manage_courses(&self) -> bool {
        matches!(self, Role::Teacher | Role::Intern | Role::Admin)
    }
}

/// 教师账号审批状态：自助注册默认 PENDING，管理员批准后才能登录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
}

impl ApprovalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "PENDING",
            ApprovalStatus::Approved => "APPROVED",
            ApprovalStatus::Rejected => "REJECTED",
        }
    }

    pub fn parse(raw: &str) -> DomainResult<Self> {
        match raw.to_ascii_uppercase().as_str() {
            "PENDING" => Ok(ApprovalStatus::Pending),
            "APPROVED" => Ok(ApprovalStatus::Approved),
            "REJECTED" => Ok(ApprovalStatus::Rejected),
            other => Err(DomainError::invalid(format!("未知审批状态 {other}"))),
        }
    }

    pub fn is_approved(&self) -> bool {
        matches!(self, ApprovalStatus::Approved)
    }
}

/// 教师账号（复用平台既有的 `user` 表，role=TEACHER）。
#[derive(Debug, Clone)]
pub struct TeacherAccount {
    pub id: UserId,
    pub real_name: String,
    pub school: String,
    pub role: Role,
    pub password_hash: PasswordHash,
    /// 管理员审批状态，只有 APPROVED 才允许登录
    pub approval: ApprovalStatus,
    /// 口令连续错误被锁到的时刻（与 Java 侧共用 user.locked_until）
    pub locked_until: Option<DateTime<Utc>>,
    /// 当前唯一在线会话 ID；新设备登录会覆盖它，旧 token 随即失效
    pub active_session_id: Option<String>,
    /// 绑定的邮箱（唯一、可空）；仅 email_verified 的邮箱可用于重置密码
    pub email: Option<String>,
    pub email_verified: bool,
    /// 实习生账号的最后可用时刻；到期后登录和已有 token 均失效。
    pub access_expires_at: Option<DateTime<Utc>>,
    /// 注销状态：CLOSED 由注销审批通过或平台管理员直接注销写入。
    pub account_closed: bool,
}

impl TeacherAccount {
    /// 账号是否仍可访问；统一供登录、会话与业务入口复用。
    pub fn ensure_access_active(&self, now: DateTime<Utc>) -> DomainResult<()> {
        if self.account_closed {
            return Err(DomainError::invalid("账号已注销，无法继续使用"));
        }
        if let Some(expires_at) = self.access_expires_at {
            if expires_at <= now {
                return Err(DomainError::invalid("账号使用期限已到，请联系管理员"));
            }
        }
        Ok(())
    }
}

/// 批量导入时解析出的一行教师（尚未建账号）。
#[derive(Debug, Clone)]
pub struct TeacherSeed {
    pub user_id: String,
    pub real_name: String,
    pub school: String,
    /// 初始密码原文；空串表示用统一默认口令
    pub password: String,
    /// 教师或实习生；空值按教师处理，兼容旧模板。
    pub role: String,
    /// 实习生必填，格式 YYYY-MM-DD，按 UTC 当日 23:59:59 到期。
    pub access_expires_at: String,
}

impl TeacherSeed {
    pub fn imported_role(&self) -> DomainResult<Role> {
        let raw = self.role.trim();
        if raw.is_empty() || raw.eq_ignore_ascii_case("教师") || raw.eq_ignore_ascii_case("老师")
        {
            return Ok(Role::Teacher);
        }
        if raw.eq_ignore_ascii_case("实习生") {
            return Ok(Role::Intern);
        }
        Err(DomainError::invalid("角色只能填写「教师」或「实习生」"))
    }
}

impl TeacherAccount {
    pub fn new(
        id: UserId,
        real_name: String,
        school: String,
        password_hash: PasswordHash,
    ) -> DomainResult<Self> {
        let real_name = real_name.trim().to_string();
        if real_name.chars().count() > 50 {
            return Err(DomainError::invalid("姓名不能超过 50 个字"));
        }
        let school = school.trim().to_string();
        if school.chars().count() > 100 {
            return Err(DomainError::invalid("学校名称不能超过 100 个字"));
        }
        Ok(TeacherAccount {
            id,
            real_name,
            school,
            role: Role::Teacher,
            password_hash,
            // 自助注册一律进待审核队列
            approval: ApprovalStatus::Pending,
            locked_until: None,
            active_session_id: None,
            email: None,
            email_verified: false,
            access_expires_at: None,
            account_closed: false,
        })
    }

    /// 导入临时账号：只有实习生必须提供未来期限。
    pub fn imported(
        id: UserId,
        real_name: String,
        school: String,
        password_hash: PasswordHash,
        role: Role,
        access_expires_at: Option<DateTime<Utc>>,
    ) -> DomainResult<Self> {
        let mut account = Self::new(id, real_name, school, password_hash)?;
        account.role = role;
        account.approval = ApprovalStatus::Approved;
        if role == Role::Intern {
            let expires_at = access_expires_at
                .ok_or_else(|| DomainError::invalid("实习生必须填写使用期限（YYYY-MM-DD）"))?;
            if expires_at <= Utc::now() {
                return Err(DomainError::invalid("实习生的使用期限必须晚于当前时间"));
            }
            account.access_expires_at = Some(expires_at);
        } else {
            account.access_expires_at = None;
        }
        Ok(account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> TeacherAccount {
        TeacherAccount::new(
            UserId::new("intern-1").unwrap(),
            "实习生".into(),
            "学校".into(),
            PasswordHash::from_raw("unused".into()),
        )
        .unwrap()
    }

    #[test]
    fn intern_requires_future_expiry_and_expiry_disables_existing_access() {
        let mut account = account();
        assert!(TeacherAccount::imported(
            account.id.clone(),
            account.real_name.clone(),
            account.school.clone(),
            PasswordHash::from_raw("unused".into()),
            Role::Intern,
            None,
        )
        .is_err());
        account.role = Role::Intern;
        account.access_expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
        assert!(account.ensure_access_active(Utc::now()).is_err());
        account.access_expires_at = Some(Utc::now() + chrono::Duration::days(1));
        assert!(account.ensure_access_active(Utc::now()).is_ok());
        account.account_closed = true;
        assert!(account.ensure_access_active(Utc::now()).is_err());
    }

    #[test]
    fn legacy_teacher_seed_remains_teacher_and_intern_seed_parses() {
        let mut seed = TeacherSeed {
            user_id: "t1".into(),
            real_name: "教师".into(),
            school: "学校".into(),
            password: String::new(),
            role: String::new(),
            access_expires_at: String::new(),
        };
        assert_eq!(seed.imported_role().unwrap(), Role::Teacher);
        seed.role = "实习生".into();
        assert_eq!(seed.imported_role().unwrap(), Role::Intern);
        seed.role = "管理员".into();
        assert!(seed.imported_role().is_err());
    }
}

//! 登录 IP 白名单：小管理员申请本校出口 IP/CIDR，大管理员审批或直接添加。
//!
//! 白名单只绕过按 IP 的登录频率限制和失败封禁，不绕过账号自身的密码错误锁定。
//! 数据库持久化保证重启后仍生效；审批/直接添加/移除后通过 `IpAllowlistRefresher`
//! 立即刷新进程内共享匹配表。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;

use domain::error::{DomainError, DomainResult};
use domain::login_ip_whitelist_port::LoginIpWhitelistRepository;
pub use domain::login_ip_whitelist_port::{LoginIpWhitelistEntry, LoginIpWhitelistStatus};
use domain::user::{Role, TeacherAccount};

use crate::school_access::SchoolAccess;

/// 运行期限流器实现这个接口；application 层只负责在数据变化后触发刷新。
pub trait IpAllowlistRefresher: Send + Sync {
    fn replace_db_rules(&self, rules: &[String]);
}

/// 把单个 IP 或 CIDR 规范化；网段不能比 /20（IPv4）或 /64（IPv6）更宽，
/// 避免误把整个公网加入免限流白名单。单个 IP 统一保存为 /32 或 /128。
pub fn normalize_ip_rule(raw: &str) -> Result<String, String> {
    let token = raw.trim();
    if token.is_empty() || token.len() > 64 {
        return Err("请输入有效的 IP 地址或 CIDR 网段".into());
    }
    let (addr_text, prefix_text) = match token.split_once('/') {
        Some((addr, prefix)) => (addr.trim(), Some(prefix.trim())),
        None => (token, None),
    };
    let addr: IpAddr = addr_text
        .parse()
        .map_err(|_| "IP 地址格式无效".to_string())?;
    match addr {
        IpAddr::V4(v4) => {
            let prefix = match prefix_text {
                Some(p) => p
                    .parse::<u8>()
                    .map_err(|_| "CIDR 前缀长度无效".to_string())?,
                None => 32,
            };
            if !(20..=32).contains(&prefix) {
                return Err("IPv4 仅支持 /20～/32 的地址或网段".into());
            }
            let mask = u32::MAX << (32 - prefix);
            let net = u32::from(v4) & mask;
            Ok(format!("{}/{}", Ipv4Addr::from(net), prefix))
        }
        IpAddr::V6(v6) => {
            let prefix = match prefix_text {
                Some(p) => p
                    .parse::<u8>()
                    .map_err(|_| "CIDR 前缀长度无效".to_string())?,
                None => 128,
            };
            if !(64..=128).contains(&prefix) {
                return Err("IPv6 仅支持 /64～/128 的地址或网段".into());
            }
            let mask = u128::MAX << (128 - prefix);
            let net = u128::from(v6) & mask;
            Ok(format!("{}/{}", Ipv6Addr::from(net), prefix))
        }
    }
}

pub struct LoginIpWhitelistService {
    repo: Arc<dyn LoginIpWhitelistRepository>,
    school_access: Arc<SchoolAccess>,
    refresher: Arc<dyn IpAllowlistRefresher>,
}

impl LoginIpWhitelistService {
    pub fn new(
        repo: Arc<dyn LoginIpWhitelistRepository>,
        school_access: Arc<SchoolAccess>,
        refresher: Arc<dyn IpAllowlistRefresher>,
    ) -> Self {
        Self {
            repo,
            school_access,
            refresher,
        }
    }

    /// 启动时把数据库已批准项加载进共享白名单；审批/直加/移除后也调用。
    pub async fn refresh_allowlist(&self) -> DomainResult<usize> {
        let rules = self.repo.list_approved_rules().await?;
        let count = rules.len();
        self.refresher.replace_db_rules(&rules);
        Ok(count)
    }

    pub async fn submit_application(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        ip_cidr: &str,
        reason: &str,
    ) -> DomainResult<i64> {
        self.school_access.require_admin(account, school_id).await?;
        let rule = normalize_ip_rule(ip_cidr).map_err(DomainError::Invalid)?;
        let reason = validate_reason(reason, "请填写申请原因（至少 2 个字）")?;
        self.repo
            .submit_application(school_id, &rule, &reason, account.id.as_str())
            .await
    }

    pub async fn list_for_school(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<Vec<LoginIpWhitelistEntry>> {
        if account.role != Role::Admin {
            self.school_access.require_admin(account, school_id).await?;
        }
        self.repo.list_for_school(school_id).await
    }

    pub async fn list_all(
        &self,
        account: &TeacherAccount,
        status: Option<&str>,
    ) -> DomainResult<Vec<LoginIpWhitelistEntry>> {
        require_platform_admin(account)?;
        let status = match status.unwrap_or("all").trim() {
            "" | "all" => None,
            key => Some(
                LoginIpWhitelistStatus::parse(key)
                    .ok_or_else(|| DomainError::invalid("status 无效"))?,
            ),
        };
        self.repo.list_all(status).await
    }

    pub async fn review(
        &self,
        account: &TeacherAccount,
        entry_id: i64,
        approve: bool,
        note: &str,
    ) -> DomainResult<()> {
        require_platform_admin(account)?;
        let note = validate_note(note)?;
        self.repo
            .review(entry_id, account.id.as_str(), approve, &note)
            .await?;
        self.refresh_allowlist().await?;
        Ok(())
    }

    pub async fn direct_add(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        ip_cidr: &str,
        reason: &str,
    ) -> DomainResult<i64> {
        require_platform_admin(account)?;
        let rule = normalize_ip_rule(ip_cidr).map_err(DomainError::Invalid)?;
        let reason = if reason.trim().is_empty() {
            "主管理员直接添加".to_string()
        } else {
            validate_reason(reason, "请填写添加原因（至少 2 个字）")?
        };
        let id = self
            .repo
            .direct_add(school_id, &rule, &reason, account.id.as_str())
            .await?;
        self.refresh_allowlist().await?;
        Ok(id)
    }

    pub async fn remove(
        &self,
        account: &TeacherAccount,
        entry_id: i64,
        note: &str,
    ) -> DomainResult<()> {
        require_platform_admin(account)?;
        let note = validate_note(note)?;
        self.repo
            .remove(entry_id, account.id.as_str(), &note)
            .await?;
        self.refresh_allowlist().await?;
        Ok(())
    }
}

fn require_platform_admin(account: &TeacherAccount) -> DomainResult<()> {
    if account.role == Role::Admin {
        Ok(())
    } else {
        Err(DomainError::Forbidden)
    }
}

fn validate_reason(raw: &str, empty_msg: &str) -> DomainResult<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() < 2 {
        return Err(DomainError::invalid(empty_msg));
    }
    if trimmed.chars().count() > 500 {
        return Err(DomainError::invalid("原因不能超过 500 个字"));
    }
    Ok(trimmed.to_string())
}

fn validate_note(raw: &str) -> DomainResult<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > 500 {
        return Err(DomainError::invalid("审批备注不能超过 500 个字"));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use domain::error::DomainError;
    use domain::login_ip_whitelist_port::LoginIpWhitelistRepository;
    use domain::user::{ApprovalStatus, PasswordHash, UserId};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct FakeRepo {
        entries: Mutex<Vec<LoginIpWhitelistEntry>>,
        next_id: Mutex<i64>,
        direct_rules: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl LoginIpWhitelistRepository for FakeRepo {
        async fn list_for_school(
            &self,
            school_id: &str,
        ) -> DomainResult<Vec<LoginIpWhitelistEntry>> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.school_id == school_id)
                .cloned()
                .collect())
        }
        async fn list_all(
            &self,
            status: Option<LoginIpWhitelistStatus>,
        ) -> DomainResult<Vec<LoginIpWhitelistEntry>> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .iter()
                .filter(|e| status.map(|s| e.status == s).unwrap_or(true))
                .cloned()
                .collect())
        }
        async fn submit_application(
            &self,
            school_id: &str,
            ip_cidr: &str,
            reason: &str,
            requested_by: &str,
        ) -> DomainResult<i64> {
            let mut id = self.next_id.lock().unwrap();
            *id += 1;
            let now = chrono::Local::now().naive_local();
            self.entries.lock().unwrap().push(LoginIpWhitelistEntry {
                entry_id: *id,
                school_id: school_id.into(),
                school_name: "测试学校".into(),
                ip_cidr: ip_cidr.into(),
                reason: reason.into(),
                status: LoginIpWhitelistStatus::Pending,
                requested_by: requested_by.into(),
                requested_by_name: "测试申请人".into(),
                reviewed_by: None,
                reviewed_by_name: String::new(),
                reviewed_at: None,
                review_note: String::new(),
                created_at: now,
            });
            Ok(*id)
        }
        async fn review(
            &self,
            entry_id: i64,
            _reviewer_id: &str,
            approve: bool,
            note: &str,
        ) -> DomainResult<()> {
            let mut entries = self.entries.lock().unwrap();
            let Some(entry) = entries.iter_mut().find(|e| e.entry_id == entry_id) else {
                return Err(DomainError::NotFound);
            };
            if entry.status != LoginIpWhitelistStatus::Pending {
                return Err(DomainError::conflict("该申请已经处理"));
            }
            entry.status = if approve {
                LoginIpWhitelistStatus::Approved
            } else {
                LoginIpWhitelistStatus::Rejected
            };
            entry.review_note = note.into();
            if approve {
                self.direct_rules
                    .lock()
                    .unwrap()
                    .push(entry.ip_cidr.clone());
            }
            Ok(())
        }
        async fn direct_add(
            &self,
            school_id: &str,
            ip_cidr: &str,
            reason: &str,
            admin_id: &str,
        ) -> DomainResult<i64> {
            let id = self
                .submit_application(school_id, ip_cidr, reason, admin_id)
                .await?;
            self.review(id, admin_id, true, "主管理员直接添加").await?;
            Ok(id)
        }
        async fn remove(&self, entry_id: i64, _actor_id: &str, _note: &str) -> DomainResult<()> {
            let mut entries = self.entries.lock().unwrap();
            let before = entries.len();
            entries.retain(|e| e.entry_id != entry_id);
            if entries.len() == before {
                return Err(DomainError::NotFound);
            }
            self.direct_rules.lock().unwrap().clear();
            for e in entries
                .iter()
                .filter(|e| e.status == LoginIpWhitelistStatus::Approved)
            {
                self.direct_rules.lock().unwrap().push(e.ip_cidr.clone());
            }
            Ok(())
        }
        async fn list_approved_rules(&self) -> DomainResult<Vec<String>> {
            Ok(self.direct_rules.lock().unwrap().clone())
        }
    }

    struct FakeRefresher {
        rules: Mutex<Vec<String>>,
    }
    impl IpAllowlistRefresher for FakeRefresher {
        fn replace_db_rules(&self, rules: &[String]) {
            *self.rules.lock().unwrap() = rules.to_vec();
        }
    }

    struct FakeMemberships {
        school_admin: bool,
    }
    #[async_trait]
    impl domain::school_membership_port::SchoolMembershipRepository for FakeMemberships {
        async fn find_school(
            &self,
            id: &domain::school_membership::SchoolId,
        ) -> DomainResult<Option<domain::school::School>> {
            Ok(Some(
                domain::school::School::new(id.clone(), "测试学校").unwrap(),
            ))
        }
        async fn list_schools(&self) -> DomainResult<Vec<domain::school::School>> {
            Ok(Vec::new())
        }
        async fn insert_school(&self, _school: &domain::school::School) -> DomainResult<()> {
            Ok(())
        }
        async fn user_exists(&self, _user_id: &str) -> DomainResult<bool> {
            Ok(true)
        }
        async fn add_member(
            &self,
            _school_id: &domain::school_membership::SchoolId,
            _user_id: &str,
        ) -> DomainResult<()> {
            Ok(())
        }
        async fn find(
            &self,
            school_id: &domain::school_membership::SchoolId,
            user_id: &str,
        ) -> DomainResult<Option<domain::school_membership::SchoolMembership>> {
            let mut m =
                domain::school_membership::SchoolMembership::new(school_id.clone(), user_id)?;
            m.activate();
            m.grant_role(domain::school_membership::SchoolRole::Teacher)?;
            if self.school_admin {
                m.grant_role(domain::school_membership::SchoolRole::SchoolAdmin)?;
            }
            Ok(Some(m))
        }
        async fn list_active_for_user(
            &self,
            _user_id: &str,
        ) -> DomainResult<Vec<domain::school_membership::SchoolMembership>> {
            Ok(Vec::new())
        }
        async fn count_active_role(
            &self,
            _school_id: &domain::school_membership::SchoolId,
            _role: domain::school_membership::SchoolRole,
        ) -> DomainResult<i64> {
            Ok(0)
        }
        async fn change_role(
            &self,
            _school_id: &domain::school_membership::SchoolId,
            _user_id: &str,
            _role: domain::school_membership::SchoolRole,
            _grant: bool,
            _actor: &str,
            _reason: &str,
        ) -> DomainResult<()> {
            Ok(())
        }
        async fn list_members(
            &self,
            _school_id: &domain::school_membership::SchoolId,
            _keyword: &str,
            _limit: i64,
            _offset: i64,
        ) -> DomainResult<(Vec<domain::school_membership::SchoolMembership>, i64)> {
            Ok((Vec::new(), 0))
        }
        async fn submit_school_admin_application(
            &self,
            _school_id: &domain::school_membership::SchoolId,
            _user_id: &str,
            _reason: &str,
        ) -> DomainResult<i64> {
            Ok(1)
        }
        async fn list_school_admin_applications(
            &self,
            _status: domain::school_membership_port::SchoolAdminApplicationStatus,
        ) -> DomainResult<Vec<domain::school_membership_port::SchoolAdminApplication>> {
            Ok(Vec::new())
        }
        async fn list_school_admin_applications_for_user(
            &self,
            _user_id: &str,
        ) -> DomainResult<Vec<domain::school_membership_port::SchoolAdminApplication>> {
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
            _school_id: &domain::school_membership::SchoolId,
            _user_id: &str,
            _key: &str,
        ) -> DomainResult<bool> {
            Ok(false)
        }
        async fn set_school_capability(
            &self,
            _school_id: &domain::school_membership::SchoolId,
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
            _school_id: &domain::school_membership::SchoolId,
            _key: &str,
        ) -> DomainResult<Vec<String>> {
            Ok(Vec::new())
        }
    }

    fn account(role: Role) -> TeacherAccount {
        TeacherAccount {
            id: UserId::new("t-1").unwrap(),
            real_name: "测试账号".into(),
            school: "测试学校".into(),
            role,
            approval: ApprovalStatus::Approved,
            password_hash: PasswordHash::from_raw(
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

    fn setup(school_admin: bool) -> (LoginIpWhitelistService, Arc<FakeRepo>, Arc<FakeRefresher>) {
        let repo = Arc::new(FakeRepo::default());
        let refresher = Arc::new(FakeRefresher {
            rules: Mutex::new(Vec::new()),
        });
        let memberships = Arc::new(FakeMemberships { school_admin });
        let access = Arc::new(SchoolAccess::new(memberships));
        let service = LoginIpWhitelistService::new(repo.clone(), access, refresher.clone());
        (service, repo, refresher)
    }

    #[tokio::test]
    async fn school_admin_applies_and_platform_admin_approves_then_rules_refresh() {
        let (service, _repo, refresher) = setup(true);
        let school_admin = account(Role::Teacher);
        let platform = account(Role::Admin);

        let id = service
            .submit_application(&school_admin, "school-a", "203.0.113.10", "学校出口 IP")
            .await
            .unwrap();
        assert!(service
            .submit_application(&school_admin, "school-a", "0.0.0.0/0", "太宽")
            .await
            .is_err());
        assert!(refresher.rules.lock().unwrap().is_empty());

        service.review(&platform, id, true, "同意").await.unwrap();
        assert_eq!(
            refresher.rules.lock().unwrap().as_slice(),
            &["203.0.113.10/32".to_string()]
        );
        assert_eq!(
            service
                .list_for_school(&school_admin, "school-a")
                .await
                .unwrap()[0]
                .status,
            LoginIpWhitelistStatus::Approved
        );
    }

    #[tokio::test]
    async fn platform_admin_can_direct_add_and_remove() {
        let (service, _repo, refresher) = setup(false);
        let platform = account(Role::Admin);
        let id = service
            .direct_add(&platform, "school-a", "203.0.113.0/24", "直加")
            .await
            .unwrap();
        assert_eq!(
            refresher.rules.lock().unwrap().as_slice(),
            &["203.0.113.0/24".to_string()]
        );
        service.remove(&platform, id, "撤下").await.unwrap();
        assert!(refresher.rules.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn non_school_or_non_platform_accounts_are_forbidden() {
        let (service, _repo, _refresher) = setup(false);
        let teacher = account(Role::Teacher);
        let platform = account(Role::Admin);
        assert!(matches!(
            service
                .submit_application(&teacher, "school-a", "203.0.113.10", "申请")
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(matches!(
            service.review(&teacher, 1, true, "").await,
            Err(DomainError::Forbidden)
        ));
        assert!(matches!(
            service
                .direct_add(&teacher, "school-a", "203.0.113.10", "直加")
                .await,
            Err(DomainError::Forbidden)
        ));
        assert!(service.list_all(&platform, Some("pending")).await.is_ok());
    }
}

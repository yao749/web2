use std::sync::Arc;

use crate::school_access::SchoolAccess;
use chrono::Utc;
use domain::error::{DomainError, DomainResult};
use domain::ports::{Claims, Mailer, PasswordHasher, SecretFingerprint, TokenIssuer};
use domain::repository::{TeacherRepository, UserSessionRepository};
use domain::session::UserSession;
use domain::user::{ApprovalStatus, Password, PasswordHash, Role, TeacherAccount, UserId};

/// 口令连续错误几次就锁号（与 Java 侧同一套 `user.locked_until` 策略对齐）
const MAX_LOGIN_FAILS: i32 = 5;
/// 锁号时长（分钟）
const LOCK_MINUTES: i64 = 15;
/// last_seen_at 节流窗口：每个请求都写会把会话表打爆
const SESSION_TOUCH_SECS: i64 = 300;
/// 学生/教师勾选“记住我”后的会话上限
const REMEMBER_DAYS: i64 = 30;
/// 管理员即使勾选“记住我”，也不允许超过一天
const ADMIN_REMEMBER_MAX_HOURS: i64 = 24;

/// 登录时由 HTTP 层采集的设备信息（不参与口令校验，只写会话）。
pub struct LoginDevice {
    pub device_id: String,
    pub device_label: String,
    pub ip: String,
    pub ua: String,
    pub remember_me: bool,
}

/// 登录成功的结果：token、账号与本次会话元信息。
pub struct LoginOutcome {
    pub token: String,
    pub account: TeacherAccount,
    pub session_id: String,
    pub expires_at: chrono::DateTime<Utc>,
    pub ttl_secs: u64,
    pub remember_me: bool,
}

/// 注册 + 登录 + 会话管理用例。
pub struct AuthService {
    teachers: Arc<dyn TeacherRepository>,
    sessions: Arc<dyn UserSessionRepository>,
    hasher: Arc<dyn PasswordHasher>,
    tokens: Arc<dyn TokenIssuer>,
    mailer: Arc<dyn Mailer>,
    fingerprints: Arc<dyn SecretFingerprint>,
    /// 默认 token 有效期（未勾选“记住我”）
    default_ttl_secs: u64,
    school_access: Arc<SchoolAccess>,
}

pub struct RegisterCommand {
    pub user_id: String,
    pub password: String,
    pub real_name: String,
    pub school: String,
}

impl AuthService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        teachers: Arc<dyn TeacherRepository>,
        sessions: Arc<dyn UserSessionRepository>,
        hasher: Arc<dyn PasswordHasher>,
        tokens: Arc<dyn TokenIssuer>,
        mailer: Arc<dyn Mailer>,
        fingerprints: Arc<dyn SecretFingerprint>,
        default_ttl_hours: u64,
        school_access: Arc<SchoolAccess>,
    ) -> Self {
        Self {
            teachers,
            sessions,
            hasher,
            tokens,
            mailer,
            fingerprints,
            default_ttl_secs: default_ttl_hours.max(1) * 3600,
            school_access,
        }
    }

    /// 教师自助注册：复用平台 user 表，role 固定 TEACHER，状态 PENDING 等管理员批准。
    pub async fn register_teacher(&self, cmd: RegisterCommand) -> DomainResult<TeacherAccount> {
        let id = UserId::new(&cmd.user_id)?;
        let pwd = Password::new(&cmd.password)?;
        let hash: PasswordHash = self.hasher.hash(pwd.as_str())?;
        let account = TeacherAccount::new(id, cmd.real_name, cmd.school, hash)?;
        // 不暴露工号是否已存在：已存在时返回与新建一致的待审响应但不落库（防未认证枚举）
        if self.teachers.find_by_id(&account.id).await?.is_some() {
            return Ok(account);
        }
        self.teachers.insert(&account).await?;
        Ok(account)
    }

    /// 登录：校验口令、身份与管理员审批状态，通过才签发 token。
    ///
    /// `expected_role` 为 `None` 时按账号真实角色自动登录；
    /// 旧客户端显式传角色时仍执行角色准入校验。教师/实习生始终要求有效学校成员身份。
    ///
    /// 防爆破放在账号维度而不是 IP 维度：全校出口常常是同一个 NAT，
    /// 按 IP 限流会让正常老师互相挤掉。账号维度连续错 5 次锁 15 分钟，
    /// 与 Java 侧共用 `user.pwd_fail_count` / `user.locked_until`。
    pub async fn login(
        &self,
        user_id: &str,
        password: &str,
        expected_role: Option<Role>,
        school_id: Option<&str>,
        device: LoginDevice,
    ) -> DomainResult<LoginOutcome> {
        // 恒定时 dummy 哈希（格式合法、100000 轮）：账号不存在时跑同等成本校验，防时序枚举
        const DUMMY_HASH: &str = "$sm3$100000$00000000000000000000000000000000$0000000000000000000000000000000000000000000000000000000000000000";
        let school_id = school_id.map(str::trim).filter(|value| !value.is_empty());
        let login_name = user_id.trim();
        // 自动识别入口下，学生输入“学校 + 学号”，教师输入平台工号。
        // 先在本校学生名册中查学号；未命中再按平台账号 ID 查，避免学号与工号冲突。
        let id = match (expected_role, school_id) {
            (None, Some(school_id)) => {
                let student_no = if login_name.is_empty() || login_name.len() > 64 {
                    return Err(DomainError::BadCredentials);
                } else {
                    login_name
                };
                match self
                    .teachers
                    .find_student_by_school_and_no(school_id, student_no)
                    .await?
                {
                    Some(account) => account.id,
                    None => UserId::new(login_name)?,
                }
            }
            (Some(Role::Student), Some(school_id)) => {
                // 显式学生入口仍只接受“学校 + 学号”的显式绑定账号。
                let student_no = if login_name.is_empty() || login_name.len() > 64 {
                    return Err(DomainError::BadCredentials);
                } else {
                    login_name
                };
                let account = self
                    .teachers
                    .find_student_by_school_and_no(school_id, student_no)
                    .await?;
                match account {
                    Some(account) => account.id,
                    None => {
                        let _ = self
                            .hasher
                            .verify(password, &PasswordHash::from_raw(DUMMY_HASH.to_string()));
                        return Err(DomainError::BadCredentials);
                    }
                }
            }
            _ => UserId::new(login_name)?,
        };
        // 账号不存在与口令错误返回同一个错，避免被用来枚举工号
        let account = match self.teachers.find_by_id(&id).await? {
            Some(a) => a,
            None => {
                let _ = self
                    .hasher
                    .verify(password, &PasswordHash::from_raw(DUMMY_HASH.to_string()));
                return Err(DomainError::BadCredentials);
            }
        };
        // 先验口令；错误口令统一返回凭据错误，并按账号累计失败次数。
        if !self.hasher.verify(password, &account.password_hash) {
            self.teachers
                .mark_login_failure(&account.id, MAX_LOGIN_FAILS, LOCK_MINUTES)
                .await?;
            return Err(DomainError::BadCredentials);
        }
        // 身份和审批均通过后才能继续检查锁定、清失败计数并创建会话。
        validate_login_access(account.role, account.approval, expected_role)?;
        account.ensure_access_active(Utc::now())?;
        // 教师/实习生必须选择学校且为该校有效教师成员；不再提供免学校登录兼容入口。
        // 校验放在口令和登录状态之后，避免未认证请求枚举学校成员关系。
        if matches!(account.role, Role::Teacher | Role::Intern) {
            // 使用账号真实角色，而不是可能为空的入口角色；自动登录同样必须选学校。
            let school_id = require_teacher_login_school(school_id)?;
            if !self
                .teachers
                .is_active_teacher_member(school_id, &account.id)
                .await?
            {
                return Err(DomainError::BadCredentials);
            }
        } else if expected_role.is_none() && school_id.is_none() {
            // 统一登录页要求学校；未选学校时不能仅凭全局账号 ID 登录。
            return Err(DomainError::BadCredentials);
        }
        // 锁定判断后置到验密之后（正确口令才告知锁定，避免无口令枚举）
        if let Some(until) = account.locked_until {
            let now = Utc::now();
            if until > now {
                let mins = ((until - now).num_seconds() + 59) / 60;
                return Err(DomainError::TooManyRequests(format!(
                    "口令错误次数过多，账号已锁定，请 {mins} 分钟后再试"
                )));
            }
        }
        // 登录成功：把历史失败计数和过期锁定清掉（没有失败记录时不产生写操作）。
        let _ = self.teachers.clear_login_failure(&account.id).await;
        // 老 BCrypt 账号登录成功后透明升级为国密 SM3（失败不影响本次登录）
        if !account.password_hash.as_str().starts_with("$sm3$") {
            if let Ok(new_hash) = self.hasher.hash(password) {
                let _ = self.teachers.update_password(&account.id, &new_hash).await;
            }
        }
        // 多设备会话：每次登录生成独立 sid，写 user_session；
        // user.active_session_id 继续更新为“最近一次登录”，兼容 Java 侧旧逻辑。
        let now = Utc::now();
        let ttl_secs = self.session_ttl(account.role, device.remember_me);
        let expires_at = now + chrono::Duration::seconds(ttl_secs as i64);
        let session_id = uuid::Uuid::new_v4().simple().to_string();
        let claims = Claims {
            user_id: account.id.clone(),
            role: account.role,
            session_id: session_id.clone(),
        };
        let token = self.tokens.issue_with_ttl(&claims, ttl_secs)?;
        let session = UserSession::new(
            session_id.clone(),
            account.id.clone(),
            account.role,
            device.device_id,
            non_empty(device.device_label),
            non_empty(device.ip),
            non_empty(device.ua),
            now,
            expires_at,
            device.remember_me,
        )?;
        self.sessions.insert(&session).await?;
        // 单角色设备数上限：超出时静默挤掉最久未活跃的一台，避免把正常用户挡在门外。
        self.trim_sessions(&account, &session_id, now).await;
        self.teachers
            .set_active_session(&account.id, &session_id)
            .await?;
        Ok(LoginOutcome {
            token,
            account,
            session_id,
            expires_at,
            ttl_secs,
            remember_me: session.remember_me,
        })
    }

    /// 记住我/管理员的最长有效期策略。
    fn session_ttl(&self, role: Role, remember_me: bool) -> u64 {
        if !remember_me {
            return self.default_ttl_secs.max(600);
        }
        match role {
            // 管理员不开放长期登录，最长一天
            Role::Admin => self
                .default_ttl_secs
                .min((ADMIN_REMEMBER_MAX_HOURS * 3600) as u64)
                .max(3600),
            // 学生/教师记住 30 天，但不小于默认 TTL
            _ => self.default_ttl_secs.max((REMEMBER_DAYS * 86_400) as u64),
        }
    }

    fn max_sessions(role: Role) -> usize {
        match role {
            Role::Admin => 2,
            Role::Teacher | Role::Intern => 5,
            Role::Student => 3,
        }
    }

    async fn trim_sessions(
        &self,
        account: &TeacherAccount,
        keep_sid: &str,
        now: chrono::DateTime<Utc>,
    ) {
        let Ok(list) = self.sessions.list_active(&account.id).await else {
            return;
        };
        let max = Self::max_sessions(account.role);
        for stale in list.into_iter().skip(max) {
            if stale.sid == keep_sid {
                continue;
            }
            let _ = self
                .sessions
                .revoke(&stale.sid, &account.id, "system", "session_limit", now)
                .await;
        }
    }

    /// 已登录用户修改自己的口令：先校验原口令，再哈希新口令并落库。
    /// 新口令会递增 `user.pwd_version`，同时清除失败计数和锁定状态。
    pub async fn change_password(
        &self,
        account: &TeacherAccount,
        old_password: &str,
        new_password: &str,
    ) -> DomainResult<()> {
        if old_password.is_empty() || !self.hasher.verify(old_password, &account.password_hash) {
            return Err(DomainError::invalid("原密码不正确"));
        }
        if new_password == old_password {
            return Err(DomainError::invalid("新密码不能与原密码相同"));
        }
        let pwd = Password::new(new_password)?;
        let hash = self.hasher.hash(pwd.as_str())?;
        self.teachers.change_password(&account.id, &hash).await?;
        // 改密后所有设备重新登录，避免旧 token 继续可用
        let _ = self
            .sessions
            .revoke_all(
                &account.id,
                account.id.as_str(),
                "password_change",
                Utc::now(),
            )
            .await;
        Ok(())
    }

    /// 退出登录：只吊销当前 token 对应的这一台设备，不影响同一账号的其他设备。
    /// token 无效/过期时静默忽略（退出幂等）。
    pub async fn logout_by_token(&self, token: &str) {
        if let Ok(claims) = self.tokens.verify(token) {
            let _ = self
                .sessions
                .revoke(
                    &claims.session_id,
                    &claims.user_id,
                    claims.user_id.as_str(),
                    "logout",
                    Utc::now(),
                )
                .await;
            // 兼容字段只在仍指向这台设备时清空，其他在线设备不受影响
            let _ = self
                .teachers
                .clear_active_session(&claims.user_id, &claims.session_id)
                .await;
        }
    }

    // ---- 邮箱绑定 / 邮箱验证码重置密码 ----
    const CODE_TTL_MIN: i64 = 10;
    const CODE_RESEND_SECS: i64 = 60;

    fn norm_email(email: &str) -> String {
        email.trim().to_lowercase()
    }
    fn valid_email(email: &str) -> bool {
        if email.len() > 254 || email.contains(char::is_whitespace) {
            return false;
        }
        let Some((local, domain)) = email.split_once('@') else {
            return false;
        };
        !local.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    }
    fn gen_code() -> String {
        format!("{:06}", uuid::Uuid::new_v4().as_u128() % 1_000_000)
    }

    async fn send_code(
        &self,
        email: &str,
        purpose: &str,
        silent_cooldown: bool,
    ) -> DomainResult<()> {
        if let Some(last) = self.teachers.last_email_code_at(email, purpose).await? {
            if Utc::now().signed_duration_since(last).num_seconds() < Self::CODE_RESEND_SECS {
                // 重置场景静默回 Ok：避免用 429 区分「邮箱已绑定/未绑定」（枚举 oracle）
                if silent_cooldown {
                    return Ok(());
                }
                return Err(DomainError::TooManyRequests(
                    "发送太频繁，请 1 分钟后再试".into(),
                ));
            }
        }
        let code = Self::gen_code();
        let hash = self.fingerprints.fingerprint(&code);
        self.teachers
            .create_email_code(
                email,
                purpose,
                &hash,
                Utc::now() + chrono::Duration::minutes(Self::CODE_TTL_MIN),
            )
            .await?;
        let (subject, body) = if purpose == "BIND" {
            (
                "绑定邮箱验证码",
                format!("您的绑定邮箱验证码为 {code}，10 分钟内有效。如非本人操作请忽略。"),
            )
        } else {
            (
                "重置密码验证码",
                format!("您的重置密码验证码为 {code}，10 分钟内有效。如非本人操作请忽略。"),
            )
        };
        self.mailer.send(email, subject, &body).await
    }

    async fn consume(&self, email: &str, purpose: &str, code: &str) -> DomainResult<bool> {
        let code = code.trim();
        if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
            return Ok(false);
        }
        let hash = self.fingerprints.fingerprint(code);
        let ok = self
            .teachers
            .consume_email_code(email, purpose, &hash)
            .await?;
        if !ok {
            let _ = self.teachers.note_email_code_failure(email, purpose).await;
        }
        Ok(ok)
    }

    /// 登录态申请绑定邮箱：发验证码到目标邮箱。
    pub async fn bind_request(&self, account: &TeacherAccount, email: &str) -> DomainResult<()> {
        let email = Self::norm_email(email);
        if !Self::valid_email(&email) {
            return Err(DomainError::invalid("邮箱格式不正确"));
        }
        if let Some(other) = self.teachers.find_by_email(&email).await? {
            if other.id != account.id {
                return Err(DomainError::conflict("该邮箱已被其他账号绑定"));
            }
        }
        self.send_code(&email, "BIND", false).await
    }

    /// 登录态确认绑定：校验验证码后落邮箱并标记已验证。
    pub async fn bind_confirm(
        &self,
        account: &TeacherAccount,
        email: &str,
        code: &str,
    ) -> DomainResult<()> {
        let email = Self::norm_email(email);
        if !self.consume(&email, "BIND", code).await? {
            return Err(DomainError::invalid("验证码错误或已过期"));
        }
        if let Some(other) = self.teachers.find_by_email(&email).await? {
            if other.id != account.id {
                return Err(DomainError::conflict("该邮箱已被其他账号绑定"));
            }
        }
        self.teachers.set_email(&account.id, &email).await
    }

    /// 忘记密码：向已绑定且已验证的邮箱发重置验证码。不枚举邮箱是否存在。
    pub async fn reset_request(&self, email: &str) -> DomainResult<()> {
        let email = Self::norm_email(email);
        if !Self::valid_email(&email) {
            return Err(DomainError::invalid("邮箱格式不正确"));
        }
        let Some(acct) = self.teachers.find_by_email(&email).await? else {
            return Ok(());
        };
        if !acct.email_verified {
            return Ok(());
        }
        self.send_code(&email, "RESET", true).await
    }

    /// 忘记密码：校验验证码后重置口令（复用改密：递增 pwd_version + 吊销所有会话）。
    pub async fn reset_confirm(
        &self,
        email: &str,
        code: &str,
        new_password: &str,
    ) -> DomainResult<()> {
        let email = Self::norm_email(email);
        let Some(acct) = self.teachers.find_by_email(&email).await? else {
            return Err(DomainError::invalid("验证码错误或已过期"));
        };
        if !acct.email_verified {
            return Err(DomainError::invalid("验证码错误或已过期"));
        }
        if !self.consume(&email, "RESET", code).await? {
            return Err(DomainError::invalid("验证码错误或已过期"));
        }
        let pwd = Password::new(new_password)?;
        let hash = self.hasher.hash(pwd.as_str())?;
        self.teachers.change_password(&acct.id, &hash).await?;
        let _ = self
            .sessions
            .revoke_all(&acct.id, "system", "password_reset", Utc::now())
            .await;
        Ok(())
    }

    /// 用 token 取当前账号（用于 /me）。角色限制交给各身份中间件处理。
    pub async fn current(&self, token: &str) -> DomainResult<TeacherAccount> {
        self.current_session(token)
            .await
            .map(|(account, _)| account)
    }

    /// 取账号 + 当前 sid：会话管理接口需要知道“哪一台是当前设备”。
    pub async fn current_session(&self, token: &str) -> DomainResult<(TeacherAccount, String)> {
        let claims: Claims = self.tokens.verify(token)?;
        let account = self
            .teachers
            .find_by_id(&claims.user_id)
            .await?
            .ok_or(DomainError::Unauthorized)?;
        // 审批被撤回 / 拒绝后，已签发的 token 立即失效
        if !account.approval.is_approved() {
            return Err(DomainError::Unauthorized);
        }
        // 期限或注销检查必须覆盖已有 token，不能只在登录时拦截。
        account.ensure_access_active(Utc::now())?;
        // 会话表是唯一权威：空 sid 的旧 token 一律失效，强制重新登录。
        if claims.session_id.is_empty() {
            return Err(DomainError::Unauthorized);
        }
        let now = Utc::now();
        let session = self
            .sessions
            .find_active(&claims.session_id, now)
            .await?
            .ok_or(DomainError::SessionKicked)?;
        if session.user_id != account.id {
            return Err(DomainError::Unauthorized);
        }
        // 活跃时间节流写库：5 分钟内重复请求不产生 UPDATE
        let _ = self
            .sessions
            .touch(&claims.session_id, now, SESSION_TOUCH_SECS)
            .await;
        Ok((account, claims.session_id))
    }

    /// 当前用户自己的在线设备列表。
    pub async fn list_my_sessions(
        &self,
        account: &TeacherAccount,
    ) -> DomainResult<Vec<UserSession>> {
        self.sessions.list_active(&account.id).await
    }

    /// 管理员查看在线会话；`user_id` 为空时返回全局最近活跃会话。
    pub async fn list_all_sessions(
        &self,
        admin: &TeacherAccount,
        user_id: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<UserSession>> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        let uid = user_id
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(UserId::new)
            .transpose()?;
        self.sessions.list_active_all(uid.as_ref(), limit).await
    }

    /// 本人下线指定设备（不能下线别人的 sid）。
    pub async fn revoke_own_session(
        &self,
        account: &TeacherAccount,
        sid: &str,
    ) -> DomainResult<bool> {
        self.sessions
            .revoke(
                sid,
                &account.id,
                account.id.as_str(),
                "self_revoke",
                Utc::now(),
            )
            .await
    }

    /// 保留当前设备，下线其余所有设备。
    pub async fn revoke_other_sessions(
        &self,
        account: &TeacherAccount,
        keep_sid: &str,
    ) -> DomainResult<u64> {
        self.sessions
            .revoke_others(&account.id, keep_sid, "revoke_others", Utc::now())
            .await
    }

    /// 信任某台设备 N 天（当前只影响列表展示，后续接二次验证豁免）。
    pub async fn trust_session(
        &self,
        account: &TeacherAccount,
        sid: &str,
        days: i64,
    ) -> DomainResult<bool> {
        let days = days.clamp(1, 30);
        let until = Utc::now() + chrono::Duration::days(days);
        self.sessions.set_trusted(sid, &account.id, until).await
    }

    /// 管理员强制下线任意会话。
    pub async fn admin_revoke_session(
        &self,
        admin: &TeacherAccount,
        sid: &str,
    ) -> DomainResult<bool> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        self.sessions
            .revoke_by_sid(sid, admin.id.as_str(), "admin_revoke", Utc::now())
            .await
    }

    /// 小管理员：仅查看可加入本校的待审核教师（学校名匹配）。
    /// 注册尚未建立学校成员关系，批准时才绑定，避免注册即可自选学校越权。
    pub async fn pending_teachers_for_school(
        &self,
        account: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<Vec<TeacherAccount>> {
        self.school_access.require_admin(account, school_id).await?;
        let school = domain::school_membership::SchoolId::new(school_id)?;
        let school_name = self
            .school_access
            .memberships
            .find_school(&school)
            .await?
            .unwrap()
            .name()
            .to_string();
        let mut out = Vec::new();
        for teacher in self.teachers.list_pending_teachers(500).await? {
            if teacher.school == school_name || teacher.school == school_id {
                out.push(teacher);
            }
        }
        Ok(out)
    }

    /// 小管理员批准注册后原子地加入本校并授予 teacher；拒绝只改审批状态。
    pub async fn review_teacher_for_school(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        target: &str,
        approve: bool,
    ) -> DomainResult<TeacherAccount> {
        let sid = self.school_access.require_admin(account, school_id).await?;
        let id = UserId::new(target)?;
        let teacher = self
            .teachers
            .find_by_id(&id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let school = self
            .school_access
            .memberships
            .find_school(&sid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if teacher.school != school.name() && teacher.school != sid.as_str() {
            return Err(DomainError::Forbidden);
        }
        let status = if approve {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        self.teachers.set_approval(&id, status).await?;
        if approve
            && self
                .school_access
                .memberships
                .find(&sid, id.as_str())
                .await?
                .is_none()
        {
            self.school_access
                .memberships
                .add_member(&sid, id.as_str())
                .await?;
        }
        if approve {
            self.school_access
                .memberships
                .change_role(
                    &sid,
                    id.as_str(),
                    domain::school_membership::SchoolRole::Teacher,
                    true,
                    account.id.as_str(),
                    "小管理员批准本校教师注册",
                )
                .await?;
        }
        self.teachers
            .find_by_id(&id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    /// 小管理员查看/下线本校成员会话。数据库通过成员关系限定学校范围，
    /// 不先读取前 N 名成员，避免学校人数超过 200 时漏掉在线设备。
    pub async fn list_school_sessions(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        user_id: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<UserSession>> {
        let sid = self.school_access.require_admin(account, school_id).await?;
        let uid = user_id
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(UserId::new)
            .transpose()?;
        self.sessions
            .list_active_in_school(sid.as_str(), uid.as_ref(), limit.clamp(1, 500))
            .await
    }

    pub async fn revoke_school_session(
        &self,
        account: &TeacherAccount,
        school_id: &str,
        sid: &str,
    ) -> DomainResult<bool> {
        self.school_access.require_admin(account, school_id).await?;
        self.sessions
            .revoke_by_sid_in_school(sid, school_id, account.id.as_str(), Utc::now())
            .await
    }

    /// 管理员：待审核教师列表。
    pub async fn pending_teachers(&self, limit: i64) -> DomainResult<Vec<TeacherAccount>> {
        self.teachers.list_pending_teachers(limit).await
    }

    /// 管理员：批准 / 拒绝一个教师注册申请。
    pub async fn review_teacher(
        &self,
        admin: &TeacherAccount,
        target: &str,
        approve: bool,
    ) -> DomainResult<TeacherAccount> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        let id = UserId::new(target)?;
        let status = if approve {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        self.teachers.set_approval(&id, status).await?;
        self.teachers
            .find_by_id(&id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    pub fn role_of(account: &TeacherAccount) -> Role {
        account.role
    }
}

/// 教师/实习生学校准入：自动识别和旧显式入口均要求非空学校。
fn require_teacher_login_school(school_id: Option<&str>) -> DomainResult<&str> {
    school_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(DomainError::BadCredentials)
}

/// 登录访问校验：先身份、再审批。所有拒绝分支都发生在清理失败记录和创建会话之前。
fn validate_login_access(
    actual_role: Role,
    approval: ApprovalStatus,
    expected_role: Option<Role>,
) -> DomainResult<()> {
    if let Some(expected) = expected_role {
        if actual_role != expected {
            return Err(DomainError::BadCredentials);
        }
    }
    match approval {
        ApprovalStatus::Approved => Ok(()),
        ApprovalStatus::Pending => Err(DomainError::invalid(
            "账号已提交注册，正在等待管理员审核，通过后才能登录",
        )),
        ApprovalStatus::Rejected => Err(DomainError::invalid(
            "该账号的注册申请未通过审核，请联系管理员",
        )),
    }
}

/// 空串落库没有意义，统一转 None。
fn non_empty(value: String) -> Option<String> {
    let v = value.trim().to_string();
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

#[cfg(test)]
mod login_access_tests {
    use super::validate_login_access;
    use domain::error::DomainError;
    use domain::user::{ApprovalStatus, Role};

    #[test]
    fn rejects_wrong_role_before_approval_result() {
        let result =
            validate_login_access(Role::Teacher, ApprovalStatus::Pending, Some(Role::Student));
        assert!(matches!(result, Err(DomainError::BadCredentials)));
    }

    #[test]
    fn rejects_unapproved_account_without_granting_access() {
        let pending =
            validate_login_access(Role::Teacher, ApprovalStatus::Pending, Some(Role::Teacher));
        let rejected =
            validate_login_access(Role::Teacher, ApprovalStatus::Rejected, Some(Role::Teacher));
        assert!(
            matches!(pending, Err(DomainError::Invalid(message)) if message.contains("等待管理员审核"))
        );
        assert!(
            matches!(rejected, Err(DomainError::Invalid(message)) if message.contains("未通过审核"))
        );
    }

    #[test]
    fn approved_student_and_teacher_can_pass_role_gate() {
        assert!(validate_login_access(
            Role::Student,
            ApprovalStatus::Approved,
            Some(Role::Student)
        )
        .is_ok());
        assert!(validate_login_access(
            Role::Teacher,
            ApprovalStatus::Approved,
            Some(Role::Teacher)
        )
        .is_ok());
    }

    #[test]
    fn teacher_and_intern_require_non_empty_school() {
        for school in [None, Some(""), Some("  ")] {
            assert!(matches!(
                super::require_teacher_login_school(school),
                Err(DomainError::BadCredentials)
            ));
        }
        assert_eq!(
            super::require_teacher_login_school(Some(" school-a ")).unwrap(),
            "school-a"
        );
    }

    #[test]
    fn automatic_role_allows_every_approved_role_but_still_checks_approval() {
        for role in [Role::Student, Role::Teacher, Role::Intern, Role::Admin] {
            assert!(validate_login_access(role, ApprovalStatus::Approved, None).is_ok());
            assert!(matches!(
                validate_login_access(role, ApprovalStatus::Pending, None),
                Err(DomainError::Invalid(_))
            ));
        }
    }

    #[test]
    fn legacy_internal_call_without_expected_role_still_checks_approval() {
        assert!(validate_login_access(Role::Teacher, ApprovalStatus::Approved, None).is_ok());
        assert!(matches!(
            validate_login_access(Role::Teacher, ApprovalStatus::Pending, None),
            Err(DomainError::Invalid(_))
        ));
    }
}

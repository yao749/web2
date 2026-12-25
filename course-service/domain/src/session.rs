use chrono::{DateTime, Utc};

use crate::error::{DomainError, DomainResult};
use crate::user::{Role, UserId};

/// 设备标签 / UA 的最大长度，防止恶意客户端把超长串塞进列表页。
pub const MAX_DEVICE_LABEL: usize = 120;
pub const MAX_UA: usize = 255;
/// 会话 ID 由服务端生成（uuid simple，32 位十六进制）。
pub const SESSION_ID_LEN: usize = 32;

/// 一条登录会话：一个用户在一台设备上的一次登录。
///
/// 与 `user.active_session_id` 的区别：后者只保留“最后一次登录”，
/// 本实体保留每次登录，支持多设备在线、设备列表与远程下线。
#[derive(Debug, Clone)]
pub struct UserSession {
    pub sid: String,
    pub user_id: UserId,
    pub role: Role,
    /// 服务端签发的设备标识（HttpOnly cookie），不是 MAC/指纹
    pub device_id: String,
    /// 展示用："Chrome on Windows"
    pub device_label: Option<String>,
    pub ip: Option<String>,
    pub ua: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    /// 绝对过期时间：到点必须重新登录，不因“记住我”而无限延长
    pub expires_at: DateTime<Utc>,
    /// 登录时是否勾选“记住此设备”
    pub remember_me: bool,
    /// 信任设备到期时间（免二次验证；当前仅展示，后续接 2FA）
    pub trusted_until: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    /// 谁下的线：本人账号 / 管理员账号
    pub revoked_by: Option<String>,
    pub revoke_reason: Option<String>,
}

impl UserSession {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sid: String,
        user_id: UserId,
        role: Role,
        device_id: String,
        device_label: Option<String>,
        ip: Option<String>,
        ua: Option<String>,
        created_at: DateTime<Utc>,
        expires_at: DateTime<Utc>,
        remember_me: bool,
    ) -> DomainResult<Self> {
        if sid.len() != SESSION_ID_LEN || !sid.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(DomainError::internal("会话 ID 格式非法"));
        }
        let device_id = device_id.trim().to_string();
        if device_id.is_empty() || device_id.len() > 64 {
            return Err(DomainError::invalid("设备标识长度需在 1~64 个字符之间"));
        }
        if expires_at <= created_at {
            return Err(DomainError::internal("会话过期时间必须晚于创建时间"));
        }
        Ok(Self {
            sid,
            user_id,
            role,
            device_id,
            device_label: truncate(device_label, MAX_DEVICE_LABEL),
            ip: truncate(ip, 45),
            ua: truncate(ua, MAX_UA),
            created_at,
            last_seen_at: created_at,
            expires_at,
            remember_me,
            trusted_until: None,
            revoked_at: None,
            revoked_by: None,
            revoke_reason: None,
        })
    }

    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        self.revoked_at.is_none() && self.expires_at > now
    }

    /// 是否仍处于“信任设备”有效期。
    pub fn is_trusted(&self, now: DateTime<Utc>) -> bool {
        self.trusted_until.map(|t| t > now).unwrap_or(false)
    }
}

fn truncate(value: Option<String>, max: usize) -> Option<String> {
    let v = value?.trim().to_string();
    if v.is_empty() {
        return None;
    }
    if v.chars().count() <= max {
        return Some(v);
    }
    Some(v.chars().take(max).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(expires_in_secs: i64) -> UserSession {
        let now = Utc::now();
        UserSession::new(
            "0123456789abcdef0123456789abcdef".into(),
            UserId::new("stu1").unwrap(),
            Role::Student,
            "device-1".into(),
            Some("Chrome on Windows".into()),
            Some("127.0.0.1".into()),
            Some("Mozilla/5.0".into()),
            now,
            now + chrono::Duration::seconds(expires_in_secs),
            false,
        )
        .unwrap()
    }

    #[test]
    fn active_only_before_expiry_and_without_revoke() {
        let now = Utc::now();
        let mut s = session(60);
        assert!(s.is_active(now));
        s.revoked_at = Some(now);
        assert!(!s.is_active(now));
    }

    #[test]
    fn rejects_bad_sid_and_expiry() {
        let now = Utc::now();
        assert!(UserSession::new(
            "short".into(),
            UserId::new("stu1").unwrap(),
            Role::Student,
            "d".into(),
            None,
            None,
            None,
            now,
            now + chrono::Duration::seconds(1),
            false,
        )
        .is_err());
        assert!(UserSession::new(
            "0123456789abcdef0123456789abcdef".into(),
            UserId::new("stu1").unwrap(),
            Role::Student,
            "d".into(),
            None,
            None,
            None,
            now,
            now,
            false,
        )
        .is_err());
    }

    #[test]
    fn long_labels_are_truncated() {
        let now = Utc::now();
        let s = UserSession::new(
            "0123456789abcdef0123456789abcdef".into(),
            UserId::new("stu1").unwrap(),
            Role::Student,
            "d".into(),
            Some("x".repeat(500)),
            None,
            Some("y".repeat(1000)),
            now,
            now + chrono::Duration::seconds(60),
            false,
        )
        .unwrap();
        assert_eq!(s.device_label.unwrap().chars().count(), MAX_DEVICE_LABEL);
        assert_eq!(s.ua.unwrap().chars().count(), MAX_UA);
    }
}

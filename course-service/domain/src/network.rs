//! 上网控制领域模型。
//!
//! 平台不直接登录交换机/路由器，也不把设备地址当作可被教师任意填写的出站 URL。
//! 平台只维护“谁能上网、谁不能上网”的规则，由部署在交换机/路由器侧的轻量 Agent
//! 定时拉取策略并落地为 ACL。这样任何支持 HTTP 的设备都能接入，同时避免 SSRF。

use chrono::{DateTime, Duration, Utc};
use std::net::IpAddr;
use std::str::FromStr;

use crate::error::{DomainError, DomainResult};

pub const DEFAULT_POLL_INTERVAL_SEC: u32 = 10;
pub const MIN_POLL_INTERVAL_SEC: u32 = 5;
pub const MAX_POLL_INTERVAL_SEC: u32 = 3600;
pub const MAX_RULE_TARGETS: usize = 100;
pub const MAX_RULE_MINUTES: i64 = 24 * 60;

#[derive(Debug, Clone)]
pub struct NetworkControlConfig {
    pub enabled: bool,
    pub device_name: String,
    /// 设备密钥明文：只在新建/轮换时存在，仓储负责哈希后落库，读取时不再回填。
    pub device_key: String,
    /// 已配置过设备密钥（库里存在非空指纹）。读取时为 true，新建时为 false。
    pub has_device_key: bool,
    pub poll_interval_sec: u32,
    pub default_allow: bool,
}

impl Default for NetworkControlConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device_name: String::new(),
            device_key: String::new(),
            has_device_key: false,
            poll_interval_sec: DEFAULT_POLL_INTERVAL_SEC,
            default_allow: true,
        }
    }
}

impl NetworkControlConfig {
    pub fn validate(&self) -> DomainResult<()> {
        if self.device_name.chars().count() > 80 {
            return Err(DomainError::invalid("设备名称不能超过 80 个字符"));
        }
        if self.enabled && !self.has_device_key && self.device_key.trim().is_empty() {
            return Err(DomainError::invalid("启用上网控制前必须生成设备密钥"));
        }
        if !self.device_key.trim().is_empty() {
            validate_device_key(&self.device_key)?;
        }
        if !(MIN_POLL_INTERVAL_SEC..=MAX_POLL_INTERVAL_SEC).contains(&self.poll_interval_sec) {
            return Err(DomainError::invalid(format!(
                "轮询间隔需在 {MIN_POLL_INTERVAL_SEC}~{MAX_POLL_INTERVAL_SEC} 秒之间"
            )));
        }
        Ok(())
    }
}

pub fn validate_device_key(raw: &str) -> DomainResult<()> {
    let key = raw.trim();
    if !(24..=64).contains(&key.len()) {
        return Err(DomainError::invalid("设备密钥长度需在 24~64 个字符之间"));
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(DomainError::invalid("设备密钥只能包含字母、数字、- 和 _"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct NetworkAccessRule {
    pub id: String,
    pub teacher_id: String,
    pub target_type: String,
    pub target: String,
    pub label: String,
    pub allow: bool,
    pub reason: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

impl NetworkAccessRule {
    /// 规则工厂：目标归一化、长度、有效期等不变量都在领域层收口。
    /// 应用层只负责编排时间、ID 和仓储调用，不重复定义业务边界。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        teacher_id: String,
        target_type: &str,
        target: &str,
        label: &str,
        allow: bool,
        reason: &str,
        expires_at: Option<DateTime<Utc>>,
        created_at: DateTime<Utc>,
    ) -> DomainResult<Self> {
        let id = id.trim().to_string();
        if id.is_empty() {
            return Err(DomainError::invalid("规则 id 不能为空"));
        }
        let teacher_id = teacher_id.trim().to_string();
        if teacher_id.is_empty() {
            return Err(DomainError::invalid("规则所属教师不能为空"));
        }
        let (target_type, target) = normalize_target(target_type, target)?;
        let label = label.trim().to_string();
        if label.chars().count() > 80 {
            return Err(DomainError::invalid("目标备注不能超过 80 个字符"));
        }
        let reason = reason.trim().to_string();
        if reason.chars().count() > 160 {
            return Err(DomainError::invalid("原因不能超过 160 个字符"));
        }
        if let Some(expires) = expires_at {
            if expires <= created_at {
                return Err(DomainError::invalid("规则到期时间必须晚于创建时间"));
            }
            if expires > created_at + Duration::minutes(MAX_RULE_MINUTES) {
                return Err(DomainError::invalid(format!(
                    "规则有效期不能超过 {MAX_RULE_MINUTES} 分钟"
                )));
            }
        }
        Ok(Self {
            id,
            teacher_id,
            target_type,
            target,
            label,
            allow,
            reason,
            expires_at,
            created_at,
            revoked_at: None,
        })
    }

    /// 仓储重建规则时也走同一套不变量，避免数据库里的脏数据绕过领域校验。
    #[allow(clippy::too_many_arguments)]
    pub fn rehydrate(
        id: String,
        teacher_id: String,
        target_type: &str,
        target: &str,
        label: &str,
        allow: bool,
        reason: &str,
        expires_at: Option<DateTime<Utc>>,
        created_at: DateTime<Utc>,
        revoked_at: Option<DateTime<Utc>>,
    ) -> DomainResult<Self> {
        let mut rule = Self::new(
            id,
            teacher_id,
            target_type,
            target,
            label,
            allow,
            reason,
            expires_at,
            created_at,
        )?;
        rule.revoked_at = revoked_at;
        Ok(rule)
    }

    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        self.revoked_at.is_none() && self.expires_at.map(|expires| expires > now).unwrap_or(true)
    }

    /// 同一教师下，同一目标同一时刻只能有一条生效规则。
    /// 应用层用它做快速失败；持久化层还要用唯一约束兜底并发竞态。
    pub fn conflicts_with(&self, other: &Self, now: DateTime<Utc>) -> bool {
        self.teacher_id == other.teacher_id
            && self.target_type == other.target_type
            && self.target == other.target
            && self.is_active(now)
            && other.is_active(now)
    }
}

/// 归一化并校验控制目标。只接受 MAC 或 IP，避免把任意字符串下发给设备。
pub fn normalize_target(target_type: &str, raw: &str) -> DomainResult<(String, String)> {
    let kind = target_type.trim().to_ascii_lowercase();
    match kind.as_str() {
        "mac" => Ok(("mac".to_string(), normalize_mac(raw)?)),
        "ip" => Ok(("ip".to_string(), normalize_ip(raw)?)),
        _ => Err(DomainError::invalid("target_type 只能是 mac 或 ip")),
    }
}

fn normalize_mac(raw: &str) -> DomainResult<String> {
    let hex: String = raw
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_uppercase();
    if hex.len() != 12 {
        return Err(DomainError::invalid(
            "MAC 地址必须是 12 位十六进制，例如 AA:BB:CC:DD:EE:FF",
        ));
    }
    let mut parts = Vec::with_capacity(6);
    for i in (0..12).step_by(2) {
        parts.push(&hex[i..i + 2]);
    }
    Ok(parts.join(":"))
}

fn normalize_ip(raw: &str) -> DomainResult<String> {
    let text = raw.trim();
    let ip = IpAddr::from_str(text).map_err(|_| DomainError::invalid("IP 地址格式不正确"))?;
    Ok(ip.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_mac_and_ip() {
        assert_eq!(
            normalize_target("mac", "aa-bb-cc-dd-ee-ff").unwrap().1,
            "AA:BB:CC:DD:EE:FF"
        );
        assert_eq!(
            normalize_target("ip", " 192.168.1.20 ").unwrap().1,
            "192.168.1.20"
        );
        assert!(normalize_target("mac", "not-a-mac").is_err());
        assert!(normalize_target("ip", "192.168.1").is_err());
    }

    #[test]
    fn validates_device_key() {
        assert!(validate_device_key("0123456789abcdef0123456789abcdef").is_ok());
        assert!(validate_device_key("short").is_err());
        assert!(validate_device_key("0123456789abcdef0123456789abcde!").is_err());
    }

    #[test]
    fn rule_factory_enforces_domain_invariants() {
        let now = Utc::now();
        let rule = NetworkAccessRule::new(
            "r1".into(),
            "teacher1".into(),
            "mac",
            "aa-bb-cc-dd-ee-ff",
            " 张三 ",
            false,
            " 课堂 ",
            Some(now + Duration::minutes(30)),
            now,
        )
        .unwrap();
        assert_eq!(rule.target, "AA:BB:CC:DD:EE:FF");
        assert_eq!(rule.label, "张三");
        assert!(rule.is_active(now));

        assert!(NetworkAccessRule::new(
            "r1".into(),
            "teacher1".into(),
            "ip",
            "192.168.1.99",
            "",
            true,
            "",
            Some(now - Duration::minutes(1)),
            now,
        )
        .is_err());
        assert!(NetworkAccessRule::new(
            "r1".into(),
            "teacher1".into(),
            "ip",
            "192.168.1.99",
            "",
            true,
            "",
            Some(now + Duration::minutes(MAX_RULE_MINUTES + 1)),
            now,
        )
        .is_err());
    }

    #[test]
    fn conflicts_only_for_same_active_target() {
        let now = Utc::now();
        let a = NetworkAccessRule::new(
            "a".into(),
            "teacher1".into(),
            "ip",
            "192.168.1.99",
            "",
            false,
            "",
            Some(now + Duration::minutes(30)),
            now,
        )
        .unwrap();
        let b = NetworkAccessRule::new(
            "b".into(),
            "teacher1".into(),
            "ip",
            "192.168.1.99",
            "",
            true,
            "",
            Some(now + Duration::minutes(10)),
            now,
        )
        .unwrap();
        assert!(a.conflicts_with(&b, now));
        let mut revoked = b.clone();
        revoked.revoked_at = Some(now);
        assert!(!a.conflicts_with(&revoked, now));
        let other_target = NetworkAccessRule::new(
            "c".into(),
            "teacher1".into(),
            "ip",
            "192.168.1.100",
            "",
            true,
            "",
            Some(now + Duration::minutes(10)),
            now,
        )
        .unwrap();
        assert!(!a.conflicts_with(&other_target, now));
    }
}

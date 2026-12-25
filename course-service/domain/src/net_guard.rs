//! 出站地址安全校验（SSRF 防线）。
//!
//! 课程服务会代替教师访问外部 AI 接口与本地 Agent，这是典型的 SSRF 面。
//! 这里只允许两类目标：
//! 1. 公网 HTTPS 接口；
//! 2. 回环地址上的本地模型 / Agent：外部 AI 仅允许 Ollama 11434 或 CC-Router 23456，
//!    本地 Agent 允许任意非危险端口（Bridge 端口由教师自行配置）。
//!
//! 内网网段、链路本地（含云元数据 169.254.169.254）、组播、保留地址、
//! 带用户名口令的 URL、云元数据域名一律拒绝。DNS 解析后的二次过滤在
//! infrastructure 的 SafeDnsResolver 里完成，防止域名解析到内网绕过这里。

use std::net::IpAddr;

use url::Url;

use crate::error::{DomainError, DomainResult};

/// 外部 AI 允许的回环端口：仅 Ollama 与 CC-Router，其他本机服务仍禁止探测。
const EXTERNAL_AI_LOOPBACK_PORTS: &[u16] = &[11434, 23456];

/// 无论公网还是回环都不允许连接的管理/数据库/远程控制端口。
const BLOCKED_PORTS: &[u16] = &[
    22, 23, 25, 53, 110, 143, 445, 1433, 1521, 2049, 2375, 2376, 3306, 3389, 5432, 5900, 6379,
    9200, 9300, 11211, 27017,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopbackPolicy {
    /// 只允许 11434 与 23456（外部 AI / Ollama / CC-Router）
    ExternalAi,
    /// 任意非危险端口（本地 Agent Bridge）
    Agent,
}

/// 校验外部 AI 接口地址。
pub fn validate_external_ai_url(raw: &str) -> DomainResult<()> {
    validate_http_url(raw, "外部 AI 接口", LoopbackPolicy::ExternalAi)
}

/// 校验本地 Agent 地址。
pub fn validate_agent_url(raw: &str) -> DomainResult<()> {
    validate_http_url(raw, "本地 Agent", LoopbackPolicy::Agent)
}

fn validate_http_url(raw: &str, label: &str, policy: LoopbackPolicy) -> DomainResult<()> {
    let text = raw.trim();
    if text.is_empty() {
        return Ok(());
    }
    let url =
        Url::parse(text).map_err(|_| DomainError::invalid(format!("{label}地址格式不正确")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(DomainError::invalid(format!(
            "{label}只允许 http/https 协议"
        )));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(DomainError::invalid(format!(
            "{label}地址不能包含用户名或口令"
        )));
    }
    if url.fragment().is_some() {
        return Err(DomainError::invalid(format!("{label}地址不能带 # 片段")));
    }
    let host = url
        .host_str()
        .ok_or_else(|| DomainError::invalid(format!("{label}地址缺少主机名")))?;
    let host_lc = host.trim_matches(['[', ']']).to_ascii_lowercase();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| DomainError::invalid(format!("{label}地址端口不合法")))?;
    if port == 0 {
        return Err(DomainError::invalid(format!("{label}端口不合法")));
    }
    if BLOCKED_PORTS.contains(&port) {
        return Err(DomainError::invalid(format!(
            "{label}不允许连接管理/数据库端口 {port}"
        )));
    }

    if is_loopback_host(&host_lc) {
        let allowed = match policy {
            LoopbackPolicy::ExternalAi => EXTERNAL_AI_LOOPBACK_PORTS.contains(&port),
            LoopbackPolicy::Agent => true,
        };
        if !allowed {
            return Err(DomainError::invalid(format!(
                "{label}不允许访问本机端口 {port}；外部 AI 仅允许 Ollama 11434 或 CC-Router 23456"
            )));
        }
        return Ok(());
    }

    if looks_internal_hostname(&host_lc) {
        return Err(DomainError::invalid(format!(
            "{label}禁止访问内网/本机地址"
        )));
    }
    if let Ok(ip) = host_lc.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(DomainError::invalid(format!(
                "{label}禁止访问内网、链路本地或保留地址"
            )));
        }
    }
    if url.scheme() != "https" {
        return Err(DomainError::invalid(format!(
            "{label}的公网地址必须使用 https，避免 API Key 明文传输"
        )));
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

fn looks_internal_hostname(host: &str) -> bool {
    // 单段主机名（无点）通常是内网机器名；.local/.internal 等是内网域名后缀。
    if !host.contains('.') {
        return true;
    }
    [
        ".local",
        ".internal",
        ".lan",
        ".home",
        ".localdomain",
        ".localhost",
    ]
    .iter()
    .any(|suffix| host.ends_with(suffix))
        || host == "metadata.google.internal"
}

/// 判断 IP 是否属于内网、回环、链路本地、组播或保留段。
/// 回环地址是否放行由调用方结合“原始主机名是不是回环”决定：
/// `evil.com` 解析到 127.0.0.1 仍然会被这里判为 blocked。
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.octets()[0] == 0
                || (v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
                || (v4.octets()[0] == 198 && (18..=19).contains(&v4.octets()[1]))
                || v4.octets()[0] >= 240
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unicast_link_local()
                // fc00::/7 唯一本地地址
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                // IPv4-mapped 地址按内嵌 IPv4 判断
                || v6
                    .to_ipv4_mapped()
                    .map(|v4| is_blocked_ip(IpAddr::V4(v4)))
                    .unwrap_or(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_private_and_metadata_targets() {
        for u in [
            "http://127.0.0.1:3306/v1",
            "http://10.0.0.5/v1",
            "http://192.168.1.1/v1",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]:6379/v1",
            "http://[fd00::1]/v1",
            "http://metadata.google.internal/v1",
            "http://localhost:8000/v1",
        ] {
            assert!(validate_external_ai_url(u).is_err(), "应拒绝 {u}");
        }
    }

    #[test]
    fn allows_public_https_and_local_ollama() {
        assert!(validate_external_ai_url("https://api.openai.com/v1").is_ok());
        assert!(validate_external_ai_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(validate_external_ai_url("http://127.0.0.1:23456/v1").is_ok());
        assert!(validate_external_ai_url("http://localhost:23456/v1").is_ok());
        assert!(validate_agent_url("http://127.0.0.1:8765").is_ok());
    }

    #[test]
    fn cc_router_allowlist_does_not_open_other_local_ports() {
        assert!(validate_external_ai_url("http://127.0.0.1:23457/v1").is_err());
        assert!(validate_external_ai_url("http://127.0.0.1:3306/v1").is_err());
        assert!(validate_external_ai_url("http://127.0.0.1:8080/v1").is_err());
    }

    #[test]
    fn rejects_credentials_and_cleartext_public() {
        assert!(validate_external_ai_url("https://user:pass@api.example.com/v1").is_err());
        assert!(validate_external_ai_url("http://api.example.com/v1").is_err());
        assert!(validate_external_ai_url("ftp://api.example.com/v1").is_err());
    }

    #[test]
    fn dns_rebinding_target_is_blocked_ip() {
        assert!(is_blocked_ip("127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));
    }
}

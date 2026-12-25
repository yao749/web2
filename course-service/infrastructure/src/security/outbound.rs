//! 出站 DNS 过滤：防止“公网域名解析到内网 IP”绕过保存时的字面 IP 检查。
//!
//! 只有当请求的主机名本身就是 localhost / 回环 IP 时，才放行回环解析结果；
//! `evil.example.com -> 127.0.0.1` 这种 DNS rebinding 会被丢弃。

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use domain::net_guard::is_blocked_ip;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};

#[derive(Clone, Copy, Default)]
pub struct SafeDnsResolver;

impl SafeDnsResolver {
    pub fn shared() -> Arc<SafeDnsResolver> {
        Arc::new(Self)
    }
}

impl Resolve for SafeDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let is_loopback_name = host.eq_ignore_ascii_case("localhost")
                || host.eq_ignore_ascii_case("::1")
                || host
                    .parse::<IpAddr>()
                    .map(|ip| ip.is_loopback())
                    .unwrap_or(false);
            let lookup = tokio::net::lookup_host(format!("{host}:0"))
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?;
            let mut addrs: Vec<SocketAddr> = Vec::new();
            for addr in lookup {
                let ip = addr.ip();
                if is_blocked_ip(ip) {
                    // 仅当原始主机名确实是回环时才允许回环地址；
                    // 公网域名解析到 127.0.0.1/内网一律丢弃。
                    if is_loopback_name && ip.is_loopback() {
                        addrs.push(SocketAddr::new(ip, 0));
                    }
                    continue;
                }
                addrs.push(SocketAddr::new(ip, 0));
            }
            if addrs.is_empty() {
                return Err("目标地址解析到了内网/保留地址，已拒绝出站".into());
            }
            let iter: Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_ips_even_for_public_names() {
        assert!(is_blocked_ip("127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("10.1.2.3".parse().unwrap()));
        assert!(!is_blocked_ip("1.1.1.1".parse().unwrap()));
    }
}

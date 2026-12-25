//! 按来源 IP 的滑动窗口限流（进程内存版，单机够用）。
//! 只挂在登录/注册与匿名写入接口上；文件预览、下载、GET 轮询一律不限，
//! 保证学生电脑加载课件不受影响。
//!
//! 客户端 IP 取法：
//! - 默认取 TCP 直连地址（`ConnectInfo`）。X-Forwarded-For 是客户端能随手写的头，
//!   无脑信任等于把限流关掉（每次换一个假 IP 就能无限刷）。
//! - 前面确实挂了 Nginx/LB 时，设 `TRUST_PROXY=1`，改读 `X-Real-IP` / `X-Forwarded-For`
//!   最后一个值。这时必须保证反代是「覆盖」而不是「追加」这两个头，否则照样可伪造。
//!
//! 为什么这个开关必须存在：反代之后所有请求的直连地址都是 127.0.0.1，
//! 全校会挤进同一个 120 次/分钟的桶，几分钟就被打满，正常学生全被 429。

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// 登录 IP 白名单：学校/教室出口 NAT 的固定公网 IP。
/// 配置来自 `LOGIN_IP_WHITELIST`（逗号/分号/空白分隔，可写单个 IP 或 CIDR），
/// 以及可选的 `LOGIN_IP_WHITELIST_FILE`（每行一个 IP/CIDR，# 开头为注释）。
/// 白名单只绕过“按 IP 的登录次数限流”和“按 IP 的登录失败封禁”，
/// 不绕过账号自己的 5 次错密码锁 15 分钟。
#[derive(Clone, Debug, Default)]
pub struct IpAllowlist {
    rules: Arc<Vec<IpRule>>,
}

#[derive(Clone, Debug)]
enum IpRule {
    V4 { net: u32, prefix: u8 },
    V6 { net: u128, prefix: u8 },
}

impl IpAllowlist {
    pub fn from_env() -> Self {
        Self::from_env_and(&[])
    }

    /// 环境变量/文件（初始种子）加上数据库已批准规则，合并成一份匹配表。
    pub fn from_env_and(extra: &[String]) -> Self {
        let mut rules = Vec::new();
        if let Ok(raw) = std::env::var("LOGIN_IP_WHITELIST") {
            parse_ip_rules(&raw, &mut rules);
        }
        if let Ok(path) = std::env::var("LOGIN_IP_WHITELIST_FILE") {
            let path = path.trim();
            if !path.is_empty() {
                match std::fs::read_to_string(path) {
                    Ok(text) => {
                        let cleaned: String = text
                            .lines()
                            .map(|line| line.split('#').next().unwrap_or(""))
                            .collect::<Vec<_>>()
                            .join("\n");
                        parse_ip_rules(&cleaned, &mut rules);
                    }
                    Err(err) => eprintln!("读取登录 IP 白名单文件 {path} 失败：{err}"),
                }
            }
        }
        for item in extra {
            match parse_ip_rule(item.trim()) {
                Some(rule) => rules.push(rule),
                None => eprintln!("忽略无效的数据库登录 IP 白名单项：{item}"),
            }
        }
        Self {
            rules: Arc::new(rules),
        }
    }

    #[cfg(test)]
    pub fn parse(raw: &str) -> Self {
        let mut rules = Vec::new();
        parse_ip_rules(raw, &mut rules);
        Self {
            rules: Arc::new(rules),
        }
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        self.rules.iter().any(|rule| match (rule, ip) {
            (IpRule::V4 { net, prefix }, IpAddr::V4(addr)) => {
                let value = u32::from(addr);
                let mask = if *prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - *prefix)
                };
                (value & mask) == *net
            }
            (IpRule::V6 { net, prefix }, IpAddr::V6(addr)) => {
                let value = u128::from(addr);
                let mask = if *prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - *prefix)
                };
                (value & mask) == *net
            }
            _ => false,
        })
    }
}

/// 运行期共享白名单：启动时加载数据库已批准项，审批/直加/移除后原地刷新，
/// 让所有已构建的登录限流器和失败门立即读到新规则。
#[derive(Clone)]
pub struct SharedIpAllowlist {
    inner: Arc<RwLock<IpAllowlist>>,
}

impl Default for SharedIpAllowlist {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedIpAllowlist {
    pub fn new() -> Self {
        Self::from_allowlist(IpAllowlist::from_env())
    }

    pub fn from_allowlist(allowlist: IpAllowlist) -> Self {
        Self {
            inner: Arc::new(RwLock::new(allowlist)),
        }
    }

    #[cfg(test)]
    pub fn from_parsed(raw: &str) -> Self {
        Self::from_allowlist(IpAllowlist::parse(raw))
    }

    /// 用数据库当前已批准的 IP/CIDR 列表替换运行期规则（仍保留 env 种子）。
    #[cfg(test)]
    pub fn replace_db_rules(&self, rules: &[String]) {
        let next = IpAllowlist::from_env_and(rules);
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        *guard = next;
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(ip)
    }
}

impl application::login_ip_whitelist::IpAllowlistRefresher for SharedIpAllowlist {
    fn replace_db_rules(&self, rules: &[String]) {
        let next = IpAllowlist::from_env_and(rules);
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        *guard = next;
    }
}

fn parse_ip_rules(raw: &str, rules: &mut Vec<IpRule>) {
    for token in raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let token = token.trim();
        if token.is_empty() || token.starts_with('#') {
            continue;
        }
        match parse_ip_rule(token) {
            Some(rule) => rules.push(rule),
            None => eprintln!("忽略无效的登录 IP 白名单项：{token}"),
        }
    }
}

fn parse_ip_rule(token: &str) -> Option<IpRule> {
    let (addr_text, prefix_text) = match token.split_once('/') {
        Some((addr, prefix)) => (addr, Some(prefix)),
        None => (token, None),
    };
    let addr: IpAddr = addr_text.trim().parse().ok()?;
    match addr {
        IpAddr::V4(v4) => {
            let prefix = match prefix_text {
                Some(p) => p.trim().parse::<u8>().ok().filter(|p| *p <= 32)?,
                None => 32,
            };
            let value = u32::from(v4);
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            Some(IpRule::V4 {
                net: value & mask,
                prefix,
            })
        }
        IpAddr::V6(v6) => {
            let prefix = match prefix_text {
                Some(p) => p.trim().parse::<u8>().ok().filter(|p| *p <= 128)?,
                None => 128,
            };
            let value = u128::from(v6);
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            Some(IpRule::V6 {
                net: value & mask,
                prefix,
            })
        }
    }
}

/// 每个 IP 在 `window` 时间窗内最多 `max` 次请求，超出返回 429。
#[derive(Clone)]
pub struct RateLimiter {
    hits: Arc<Mutex<HashMap<IpAddr, VecDeque<Instant>>>>,
    max: usize,
    window: Duration,
    /// 是否从反代头里取真实客户端 IP（TRUST_PROXY=1 时开启）
    trust_proxy: bool,
    allowlist: SharedIpAllowlist,
}

impl RateLimiter {
    pub fn new(max: usize, window: Duration) -> Self {
        Self::with_allowlist(max, window, SharedIpAllowlist::new())
    }

    pub fn with_allowlist(max: usize, window: Duration, allowlist: SharedIpAllowlist) -> Self {
        Self {
            hits: Arc::new(Mutex::new(HashMap::new())),
            max,
            window,
            trust_proxy: std::env::var("TRUST_PROXY")
                .map(|v| v != "0" && v.to_lowercase() != "false")
                .unwrap_or(false),
            allowlist,
        }
    }

    fn allow(&self, ip: IpAddr) -> bool {
        if self.allowlist.contains(ip) {
            return true;
        }
        let mut map = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        // 防内存膨胀：条目过多时先清掉整窗无活动的 IP
        if map.len() > 4096 {
            map.retain(|_, q| {
                q.back()
                    .map(|t| now.duration_since(*t) < self.window)
                    .unwrap_or(false)
            });
        }
        let q = map.entry(ip).or_default();
        while q
            .front()
            .map(|t| now.duration_since(*t) >= self.window)
            .unwrap_or(false)
        {
            q.pop_front();
        }
        if q.len() >= self.max {
            return false;
        }
        q.push_back(now);
        true
    }

    /// from_fn 中间件入口。
    pub async fn check(self, req: Request<axum::body::Body>, next: Next) -> Response {
        let ip = self.client_ip(&req);
        if self.allow(ip) {
            return next.run(req).await;
        }
        (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "60")],
            Json(json!({
                "error": "操作太频繁，请稍等一分钟再试",
                "code": "rate_limited"
            })),
        )
            .into_response()
    }

    /// 真实客户端 IP：默认认 TCP 直连地址，开了 TRUST_PROXY 才看反代头。
    pub(crate) fn client_ip(&self, req: &Request<axum::body::Body>) -> IpAddr {
        resolve_client_ip(req, self.trust_proxy)
    }
}

fn resolve_client_ip(req: &Request<axum::body::Body>, trust_proxy: bool) -> IpAddr {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip())
        .unwrap_or(IpAddr::from([0, 0, 0, 0]));
    if !trust_proxy {
        return peer;
    }
    // 反代是「覆盖」写入，所以取最后一个值最接近真实客户端。
    // 多级反代场景下调大 TRUST_PROXY_HOPS 也没意义——这里只做单层。
    if let Some(ip) = req
        .headers()
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<IpAddr>().ok())
    {
        return ip;
    }
    if let Some(ip) = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(str::trim)
        .and_then(|v| v.parse::<IpAddr>().ok())
    {
        return ip;
    }
    peer
}

/// 登录失败计数：只记 401，不把正常登录算进去。
/// 同一 IP 在窗口内失败太多次就暂时拒绝登录，专门对付“一个弱口令扫大量账号”
/// 的口令喷洒——账号维度的 5 次锁号对这种攻击无效，因为每个账号只试了一次。
#[derive(Clone)]
pub struct FailureGate {
    fails: Arc<Mutex<HashMap<IpAddr, VecDeque<Instant>>>>,
    max: usize,
    window: Duration,
    trust_proxy: bool,
    allowlist: SharedIpAllowlist,
}

impl FailureGate {
    #[cfg(test)]
    pub fn new(max: usize, window: Duration) -> Self {
        Self::with_allowlist(max, window, SharedIpAllowlist::new())
    }

    pub fn with_allowlist(max: usize, window: Duration, allowlist: SharedIpAllowlist) -> Self {
        Self {
            fails: Arc::new(Mutex::new(HashMap::new())),
            max,
            window,
            trust_proxy: std::env::var("TRUST_PROXY")
                .map(|v| v != "0" && v.to_lowercase() != "false")
                .unwrap_or(false),
            allowlist,
        }
    }

    pub fn client_ip(&self, req: &Request<axum::body::Body>) -> IpAddr {
        resolve_client_ip(req, self.trust_proxy)
    }

    pub fn is_blocked(&self, ip: IpAddr) -> bool {
        if self.allowlist.contains(ip) {
            return false;
        }
        let mut map = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if map.len() > 4096 {
            map.retain(|_, q| {
                q.back()
                    .map(|t| now.duration_since(*t) < self.window)
                    .unwrap_or(false)
            });
        }
        let q = map.entry(ip).or_default();
        while q
            .front()
            .map(|t| now.duration_since(*t) >= self.window)
            .unwrap_or(false)
        {
            q.pop_front();
        }
        q.len() >= self.max
    }

    pub fn record(&self, ip: IpAddr) {
        if self.allowlist.contains(ip) {
            return;
        }
        let mut map = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(ip).or_default().push_back(Instant::now());
    }
}

pub fn too_many_login_attempts() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(header::RETRY_AFTER, "900")],
        Json(json!({
            "error": "该网络登录失败次数过多，请 15 分钟后再试",
            "code": "login_failure_limited"
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use application::login_ip_whitelist::normalize_ip_rule;

    #[test]
    fn blocks_after_limit_and_separates_ips() {
        let l = RateLimiter::new(2, Duration::from_secs(60));
        let a = IpAddr::from([192, 0, 2, 1]);
        let b = IpAddr::from([192, 0, 2, 2]);
        assert!(l.allow(a));
        assert!(l.allow(a));
        assert!(!l.allow(a));
        // 另一个 IP 有自己的桶，不受影响
        assert!(l.allow(b));
    }

    #[test]
    fn window_expiry_releases_quota() {
        let l = RateLimiter::new(1, Duration::from_millis(5));
        let ip = IpAddr::from([192, 0, 2, 3]);
        assert!(l.allow(ip));
        assert!(!l.allow(ip));
        std::thread::sleep(Duration::from_millis(15));
        assert!(l.allow(ip));
    }

    #[test]
    fn failure_gate_blocks_after_threshold_and_isolates_ips() {
        let g = FailureGate::new(2, Duration::from_secs(60));
        let a = IpAddr::from([198, 51, 100, 1]);
        let b = IpAddr::from([198, 51, 100, 2]);
        assert!(!g.is_blocked(a));
        g.record(a);
        assert!(!g.is_blocked(a));
        g.record(a);
        assert!(g.is_blocked(a));
        assert!(!g.is_blocked(b));
    }

    #[test]
    fn ip_allowlist_parses_single_cidr_and_bypasses_limits() {
        let allow = SharedIpAllowlist::from_parsed("203.0.113.10, 10.1.0.0/16, 2001:db8::/32");
        assert!(allow.contains(IpAddr::from([218, 13, 32, 187])));
        assert!(allow.contains(IpAddr::from([10, 1, 200, 7])));
        assert!(allow.contains("2001:db8::1".parse().unwrap()));
        assert!(!allow.contains(IpAddr::from([218, 13, 32, 188])));
        assert!(!allow.contains(IpAddr::from([10, 2, 0, 1])));
        assert!(!allow.contains("2001:db9::1".parse().unwrap()));

        let school = IpAddr::from([218, 13, 32, 187]);
        let other = IpAddr::from([203, 0, 113, 9]);
        let limiter = RateLimiter::with_allowlist(1, Duration::from_secs(60), allow.clone());
        assert!(limiter.allow(school));
        assert!(limiter.allow(school));
        assert!(limiter.allow(other));
        assert!(!limiter.allow(other));

        let gate = FailureGate::with_allowlist(1, Duration::from_secs(60), allow.clone());
        gate.record(school);
        gate.record(school);
        assert!(!gate.is_blocked(school));
        gate.record(other);
        assert!(gate.is_blocked(other));

        // 审批后运行期刷新，已构建的限流器立即读到新 IP。
        allow.replace_db_rules(&["203.0.113.9/32".into()]);
        assert!(allow.contains(other));
        assert!(!allow.contains(school));
        assert!(!gate.is_blocked(other));
        assert!(limiter.allow(other));
    }

    #[test]
    fn normalize_ip_rule_canonicalizes_and_rejects_broad_networks() {
        assert_eq!(
            normalize_ip_rule(" 203.0.113.10 ").unwrap(),
            "203.0.113.10/32"
        );
        assert_eq!(
            normalize_ip_rule("203.0.113.77/24").unwrap(),
            "203.0.113.0/24"
        );
        assert_eq!(normalize_ip_rule("2001:db8::1").unwrap(), "2001:db8::1/128");
        assert!(normalize_ip_rule("0.0.0.0/0").is_err());
        assert!(normalize_ip_rule("10.0.0.0/8").is_err());
        assert!(normalize_ip_rule("2001:db8::/48").is_err());
        assert!(normalize_ip_rule("not-an-ip").is_err());
        assert!(normalize_ip_rule("203.0.113.10/33").is_err());
    }
}

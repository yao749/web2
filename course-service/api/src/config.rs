use std::env;
use std::path::PathBuf;

/// 运行配置：优先读环境变量（.env 也可），缺省值只为本机开发方便。
#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub bind: String,
    pub jwt_secret: String,
    pub jwt_ttl_hours: u64,
    /// 上传根目录：相对路径按“当前工作目录”解析，落库的仍是相对路径。
    pub upload_root: PathBuf,
    /// 上传临时文件目录；默认系统临时目录，可独立挂载大容量磁盘。
    pub upload_temp_dir: PathBuf,
    /// 可选 Redis：仅用于多实例共享课程版本号；未配置时退回进程内版本。
    pub cache_redis_url: Option<String>,
    pub static_dir: PathBuf,
    /// 是否同时开 HTTPS（默认开启）
    pub tls_enabled: bool,
    pub tls_bind: String,
    pub cert_dir: PathBuf,
    /// MySQL 连接池上限。默认按 CPU 核数算（4×核数，夹在 16~64 之间）：
    /// 太小会在下课扎堆提交时排队，太大反而把 MySQL 打满。
    pub db_max_connections: u32,
    /// 单条 SQL 的执行上限（秒），防止慢查询一直占着连接。
    pub db_statement_timeout_secs: u64,
    /// 单个请求的总超时（秒），慢客户端不会一直占着连接
    pub request_timeout_secs: u64,
    /// 同时处理的请求上限，超出的直接回 503，避免雪崩
    pub max_concurrency: usize,
    /// 是否要求学生登录后才能使用身份相关接口（作答/查分/讨论）。
    /// 默认 true：课程内容、作答、查分、讨论一律要求登录，彻底关闭匿名冒名通道。
    /// 仅本机兼容旧客户端时才显式置 0。
    pub require_student_login: bool,
    /// SMTP 邮件发送（邮箱验证码）。未配置 host 时明确拒绝发信，不把验证码写日志。
    pub smtp_host: Option<String>,
    pub smtp_port: u16,
    pub smtp_user: String,
    pub smtp_pass: String,
    pub smtp_from: String,
    /// 隐式 TLS（SMTPS，常见 465 端口）。未显式配置时按端口 465 推断。
    pub smtp_secure: bool,
    /// STARTTLS 升级（常见 587 端口）。未显式配置时按端口 587 推断。
    pub smtp_starttls: bool,
}

fn database_url_from(mut get: impl FnMut(&str) -> Option<String>) -> String {
    if let Some(url) = get("DATABASE_URL").filter(|value| !value.is_empty()) {
        return url;
    }
    let host = get("MYSQL_HOST").unwrap_or_else(|| "127.0.0.1".to_string());
    let port = get("MYSQL_PORT").unwrap_or_else(|| "3306".to_string());
    let database = get("MYSQL_DB").unwrap_or_else(|| "web2".to_string());
    let user = get("MYSQL_USER").unwrap_or_else(|| "web2".to_string());
    let password = get("MYSQL_PASSWORD").unwrap_or_default();
    let user = urlencoding::encode(&user);
    let password = urlencoding::encode(&password);
    format!("mysql://{user}:{password}@{host}:{port}/{database}")
}

impl Config {
    pub fn from_env() -> Self {
        let database_url = database_url_from(|key| env::var(key).ok());
        // JWT 密钥不设兜底：缺失/过短/仍是开发默认值都直接拒绝启动，
        // 避免带着代码里公开的默认密钥上线（任何人都能伪造 admin token）。
        let jwt_secret = env::var("JWT_SECRET").unwrap_or_default();
        if jwt_secret.len() < 32 || jwt_secret.contains("dev-only") {
            eprintln!(
                "启动失败：JWT_SECRET 未配置或强度不足。请在 .env 里设置至少 32 字符的随机长字符串。\n\
                 生成示例（PowerShell）：-join ((48..57)+(65..90)+(97..122) | Get-Random -Count 64 | ForEach-Object {{[char]$_}})"
            );
            std::process::exit(1);
        }
        let smtp_port_hint: u16 = env::var("SMTP_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(25);
        Self {
            database_url,
            // 默认只监听回环：没有 .env 时也不能把明文 HTTP 暴露到局域网。
            bind: env::var("BIND").unwrap_or_else(|_| "127.0.0.1:9000".to_string()),
            jwt_secret,
            jwt_ttl_hours: env::var("JWT_TTL_HOURS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(12),
            upload_root: PathBuf::from(
                env::var("UPLOAD_ROOT").unwrap_or_else(|_| "data/uploads".to_string()),
            ),
            upload_temp_dir: PathBuf::from(
                env::var("UPLOAD_TEMP_DIR")
                    .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned()),
            ),
            cache_redis_url: env::var("CACHE_REDIS_URL")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            static_dir: PathBuf::from(
                env::var("STATIC_DIR").unwrap_or_else(|_| "static".to_string()),
            ),
            tls_enabled: env::var("TLS_ENABLED")
                .map(|v| v != "0" && v.to_lowercase() != "false")
                .unwrap_or(true),
            tls_bind: env::var("TLS_BIND").unwrap_or_else(|_| "0.0.0.0:9001".to_string()),
            cert_dir: PathBuf::from(
                env::var("CERT_DIR").unwrap_or_else(|_| "data/certs".to_string()),
            ),
            db_max_connections: env::var("DB_MAX_CONNECTIONS")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or_else(default_pool_size),
            db_statement_timeout_secs: env::var("DB_STATEMENT_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10),
            request_timeout_secs: env::var("REQUEST_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            max_concurrency: env::var("MAX_CONCURRENCY")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2048),
            require_student_login: env::var("REQUIRE_STUDENT_LOGIN")
                .ok()
                .map(|v| {
                    matches!(
                        v.trim().to_ascii_lowercase().as_str(),
                        "1" | "true" | "yes" | "on"
                    )
                })
                .unwrap_or(true),
            smtp_host: env::var("SMTP_HOST").ok().filter(|s| !s.is_empty()),
            smtp_port: smtp_port_hint,
            smtp_user: env::var("SMTP_USER").unwrap_or_default(),
            smtp_pass: env::var("SMTP_PASS").unwrap_or_default(),
            smtp_from: env::var("SMTP_FROM")
                .unwrap_or_else(|_| "course-service@localhost".to_string()),
            smtp_secure: env_flag("SMTP_SECURE").unwrap_or(smtp_port_hint == 465),
            smtp_starttls: env_flag("SMTP_STARTTLS").unwrap_or(smtp_port_hint == 587),
        }
    }
}

/// 解析布尔环境变量；未设置或为空时返回 None，交由调用方决定默认值。
fn env_flag(name: &str) -> Option<bool> {
    let v = std::env::var(name).ok()?;
    let v = v.trim().to_ascii_lowercase();
    if v.is_empty() {
        return None;
    }
    Some(matches!(v.as_str(), "1" | "true" | "yes" | "on"))
}

/// 默认连接池按 CPU 核数 × 4 计算，限制在 16~64；实际容量须经负载测试验证。
fn default_pool_size() -> u32 {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4) as u32;
    (cores * 4).clamp(16, 64)
}

#[cfg(test)]
mod tests {
    use super::database_url_from;

    fn resolve(values: &[(&str, &str)]) -> String {
        database_url_from(|key| {
            values
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn shared_database_defaults() {
        assert_eq!(resolve(&[]), "mysql://web2:@127.0.0.1:3306/web2");
    }

    #[test]
    fn shared_database_custom_settings() {
        assert_eq!(
            resolve(&[
                ("MYSQL_HOST", "mysql"),
                ("MYSQL_PORT", "3307"),
                ("MYSQL_DB", "platform"),
                ("MYSQL_USER", "teacher"),
                ("MYSQL_PASSWORD", "secret")
            ]),
            "mysql://teacher:secret@mysql:3307/platform"
        );
    }

    #[test]
    fn credentials_are_percent_encoded() {
        assert_eq!(
            resolve(&[("MYSQL_USER", "a@b"), ("MYSQL_PASSWORD", "p:/@#%")]),
            "mysql://a%40b:p%3A%2F%40%23%25@127.0.0.1:3306/web2"
        );
    }

    #[test]
    fn explicit_url_overrides_shared_settings() {
        assert_eq!(
            resolve(&[
                ("DATABASE_URL", "mysql://custom/db"),
                ("MYSQL_DB", "platform")
            ]),
            "mysql://custom/db"
        );
        assert_eq!(resolve(&[("DATABASE_URL", "")]), resolve(&[]));
    }
}

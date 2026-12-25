use std::time::Duration;

use sqlx::mysql::{MySqlPool, MySqlPoolOptions};

/// 连接池参数。默认值面向「一节课 5000 人同时在线」：
/// - 连接数不够 → 下课扎堆提交时请求排队；太多 → 把 MySQL 打满。
/// - `statement_timeout` 让慢查询自己死，不要一直占着连接拖垮整池。
#[derive(Debug, Clone, Copy)]
pub struct PoolConfig {
    pub max_connections: u32,
    pub acquire_timeout: Duration,
    pub statement_timeout: Duration,
    pub idle_timeout: Duration,
    pub max_lifetime: Duration,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            max_connections: 32,
            acquire_timeout: Duration::from_secs(8),
            statement_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(300),
            max_lifetime: Duration::from_secs(1800),
        }
    }
}

pub type PoolReadyFuture = std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>;

/// 复用同一连接池执行轻量就绪查询，供 HTTP 健康检查使用。
pub async fn ping(pool: &MySqlPool) -> bool {
    sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(pool)
        .await
        .is_ok()
}

/// 建立 MySQL 连接池。DATABASE_URL 形如：
/// mysql://<user>:<percent-encoded-password>@127.0.0.1:3306/web2
pub async fn connect(database_url: &str, max_connections: u32) -> Result<MySqlPool, sqlx::Error> {
    connect_with(
        database_url,
        PoolConfig {
            max_connections,
            ..PoolConfig::default()
        },
    )
    .await
}

pub async fn connect_with(database_url: &str, cfg: PoolConfig) -> Result<MySqlPool, sqlx::Error> {
    use sqlx::Executor;

    let ms = cfg.statement_timeout.as_millis().max(1000) as u64;

    MySqlPoolOptions::new()
        .max_connections(cfg.max_connections)
        .min_connections(cfg.max_connections.min(4))
        .acquire_timeout(cfg.acquire_timeout)
        .idle_timeout(Some(cfg.idle_timeout))
        .max_lifetime(Some(cfg.max_lifetime))
        .test_before_acquire(true)
        // MySQL 没有 sqlx 层面的语句超时开关，连上后给会话设一个：
        // max_execution_time 只对 SELECT 生效，超时直接报错，不让慢查询一直占着连接。
        .after_connect(move |conn, _meta| {
            Box::pin(async move {
                // 应用层所有时间都用 Utc::now().naive_utc() 写入；
                // 会话时区必须显式锁 UTC，否则 MySQL 容器 TZ=Asia/Shanghai 时
                // CURRENT_TIMESTAMP / ON UPDATE 会写成 +08，和 UTC 数据差 8 小时。
                conn.execute("SET SESSION time_zone = '+00:00'").await?;
                let sql = format!("SET SESSION max_execution_time = {ms}");
                conn.execute(sql.as_str()).await?;
                Ok(())
            })
        })
        .connect(database_url)
        .await
}

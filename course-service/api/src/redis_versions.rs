//! 可选 Redis 课程版本协调。Redis 不是业务事实源，故障时立即退回本地 TTL。
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use redis::AsyncCommands;

#[derive(Clone)]
pub struct RedisVersions {
    manager: redis::aio::ConnectionManager,
    failures: Arc<AtomicU64>,
}

impl RedisVersions {
    pub async fn connect(url: &str) -> Result<Self, String> {
        let client = redis::Client::open(url).map_err(|e| format!("Redis 地址无效：{e}"))?;
        let manager = client
            .get_connection_manager()
            .await
            .map_err(|e| format!("Redis 连接失败：{e}"))?;
        Ok(Self {
            manager,
            failures: Arc::new(AtomicU64::new(0)),
        })
    }

    fn key(course_id: &str) -> String {
        format!("web2:course:version:{course_id}")
    }

    pub async fn get(&self, course_id: &str) -> Option<u64> {
        let mut conn = self.manager.clone();
        match tokio::time::timeout(Duration::from_millis(200), conn.get(Self::key(course_id))).await
        {
            Ok(Ok(value)) => {
                self.failures.store(0, Ordering::Relaxed);
                Some(value)
            }
            _ => {
                self.failures.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
    }

    pub async fn bump(&self, course_id: &str) -> bool {
        let mut conn = self.manager.clone();
        let result = tokio::time::timeout(
            Duration::from_millis(200),
            conn.incr::<String, u64, u64>(Self::key(course_id), 1u64),
        )
        .await;
        match result {
            Ok(Ok(_)) => {
                self.failures.store(0, Ordering::Relaxed);
                true
            }
            _ => {
                self.failures.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    pub fn failures(&self) -> u64 {
        self.failures.load(Ordering::Relaxed)
    }
}

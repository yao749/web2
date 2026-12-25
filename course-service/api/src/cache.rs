//! 进程内 TTL 缓存 + 单飞加载 + 可选 Redis 共享课程版本号。
//!
//! Redis 只协调版本，不存个人作答或成绩；不可用时按原有短 TTL 缓存降级。
//!
//! 为什么需要这一层：学生端每 4 秒轮询一次「当前投屏」和「讨论区」，5000 人同时上课
//! 就是 ~2500 rps，而每个请求要查 4~5 次库。这些请求 99.9% 在问同一件事
//! （同一门课、同一个投屏、同一批讨论），数据库却要算 12500 次/秒。
//!
//! 这里做三件事：
//! 1) `TtlCache`：极短 TTL 的响应缓存，把 N 个并发相同请求合并成 1 次查询；
//! 2) 单飞（single-flight）：过期瞬间不会出现「5000 个请求同时回源」的击穿；
//! 3) 版本号：内容没变就直接回一个几十字节的 `unchanged`，连 body 都不发。
//!
//! 单机 TTL 缓存仍保留；配置 Redis 后课程版本跨实例一致，缓存内容不跨实例共享。

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::redis_versions::RedisVersions;

struct Entry<V> {
    value: V,
    expires_at: Instant,
    stored_at: Instant,
}

/// 带单飞的 TTL 缓存。`K` 建议用 String / (&'static str) 这类便宜可克隆的键。
pub struct TtlCache<K, V> {
    inner: Mutex<HashMap<K, Entry<V>>>,
    /// 每个 key 一把异步锁，用于把同一 key 的并发回源串起来
    inflight: Mutex<HashMap<K, Arc<tokio::sync::Mutex<()>>>>,
    ttl: Duration,
    capacity: usize,
    /// 关掉时只透传不缓存：线上排查「是不是缓存脏了」、压测做 A/B 对比都用它
    enabled: bool,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl<K, V> TtlCache<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    pub fn new(ttl: Duration, capacity: usize) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
            ttl,
            capacity: capacity.max(16),
            enabled: std::env::var("CACHE_ENABLED")
                .map(|v| v != "0" && v.to_lowercase() != "false")
                .unwrap_or(true),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    pub fn get(&self, key: &K) -> Option<V> {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        match map.get(key) {
            Some(e) if e.expires_at > now => {
                let v = e.value.clone();
                self.hits.fetch_add(1, Ordering::Relaxed);
                Some(v)
            }
            Some(_) => {
                map.remove(key);
                self.misses.fetch_add(1, Ordering::Relaxed);
                None
            }
            None => {
                self.misses.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
    }

    pub fn insert(&self, key: K, value: V) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= self.capacity && !map.contains_key(&key) {
            // 先清过期的；还满就淘汰最早写入的一条（够用，不追求严格 LRU）
            map.retain(|_, e| e.expires_at > now);
            if map.len() >= self.capacity {
                if let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, e)| e.stored_at)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest);
                }
            }
        }
        map.insert(
            key,
            Entry {
                value,
                expires_at: now + self.ttl,
                stored_at: now,
            },
        );
    }

    pub fn remove(&self, key: &K) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }

    /// 按前缀失效：`remove_prefix("ad0dde88")` 会清掉 `ad0dde88` 与 `ad0dde88|xxx`
    pub fn remove_with_prefix(&self, prefix: &str)
    where
        K: AsRef<str>,
    {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|k, _| !k.as_ref().starts_with(prefix));
    }

    pub fn clear(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// 命中率统计：(命中, 未命中)
    pub fn stats(&self) -> (u64, u64) {
        (
            self.hits.load(Ordering::Relaxed),
            self.misses.load(Ordering::Relaxed),
        )
    }

    fn inflight_lock(&self, key: &K) -> Arc<tokio::sync::Mutex<()>> {
        let mut m = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > self.capacity * 2 {
            // 只留还有人在等的锁
            m.retain(|_, a| Arc::strong_count(a) > 1);
        }
        m.entry(key.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    fn release_lock(&self, key: &K, held: &Arc<tokio::sync::Mutex<()>>) {
        let mut m = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > self.capacity * 2 {
            m.retain(|_, a| Arc::strong_count(a) > 1);
        }
        // 只剩「表里一个 + 我自己这个引用」时才算没人等
        if let Some(a) = m.get(key) {
            if Arc::ptr_eq(a, held) && Arc::strong_count(a) <= 2 {
                m.remove(key);
            }
        }
    }

    /// 未命中时加载一次并写入缓存；同一 key 的并发请求只有一个真正回源。
    pub async fn get_or_load<F, Fut, E>(&self, key: K, load: F) -> Result<V, E>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        if !self.enabled {
            return load().await;
        }
        if let Some(v) = self.get(&key) {
            return Ok(v);
        }
        let lock = self.inflight_lock(&key);
        let guard = lock.lock().await;
        // 排队期间可能已经有人填好了
        if let Some(v) = self.get(&key) {
            drop(guard);
            self.release_lock(&key, &lock);
            return Ok(v);
        }
        let result = load().await;
        if let Ok(ref v) = result {
            self.insert(key.clone(), v.clone());
        }
        drop(guard);
        self.release_lock(&key, &lock);
        result
    }
}

/// 一段已经序列化好的 JSON 响应。缓存里存字节，命中时直接拼 Response，
/// 不做二次序列化也不深拷贝 JSON 树。
#[derive(Clone)]
pub struct CachedJson {
    pub body: Arc<Vec<u8>>,
    /// 内容指纹：内容一变就变，客户端可据此判断要不要重绘
    pub etag: String,
}

impl CachedJson {
    pub fn new(body: Vec<u8>) -> Self {
        // FNV-1a 足够：只用来判等，不做安全用途
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in &body {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self {
            body: Arc::new(body),
            etag: format!("{h:016x}"),
        }
    }
}

/// 把字节拼成 JSON 响应
pub fn json_bytes_response(body: Vec<u8>) -> axum::response::Response {
    use axum::http::{header, HeaderValue};
    use axum::response::IntoResponse;
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            ),
            // 课堂实时数据，别让浏览器/代理缓存
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        body,
    )
        .into_response()
}

/// 缓存命中时的响应：附带 ETag，客户端可用 If-None-Match 换 304（省掉整包重发）
pub fn cached_json_response(
    c: &CachedJson,
    if_none_match: Option<&str>,
) -> axum::response::Response {
    use axum::http::{header, HeaderValue, StatusCode};
    use axum::response::IntoResponse;
    let etag = HeaderValue::from_str(&format!("\"{}\"", c.etag))
        .unwrap_or_else(|_| HeaderValue::from_static("\"0\""));
    if if_none_match
        .map(|v| v.trim() == format!("\"{}\"", c.etag) || v.trim() == c.etag)
        .unwrap_or(false)
    {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag.clone()),
                (
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=5"),
                ),
            ],
        )
            .into_response();
    }
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            ),
            (header::ETAG, etag),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=5"),
            ),
        ],
        axum::body::Body::from(c.body.as_ref().clone()),
    )
        .into_response()
}

/// 讨论区「与个人无关」的部分：开关 + 已序列化好的消息数组。
/// 把消息一次性序列化成字节存下来，命中时直接拼进响应，连重新序列化都省了。
pub struct DiscShared {
    pub open: bool,
    /// 已经是合法 JSON 数组的字节，元素里**不含** liked_by_me
    pub messages: Arc<Vec<u8>>,
}

/// 全站缓存集合。每类数据一个 TTL：
/// - 投屏 / 讨论区：秒级，学生要跟手
/// - 课时课件：几十秒，只有老师改课件才变，靠写操作主动失效
/// - 课程列表：十几秒
pub struct Caches {
    /// 学生端课程列表（key 固定 "all"）
    pub course_list: TtlCache<String, CachedJson>,
    /// 学生端课时 + 课件（key = course_id）
    pub lessons: TtlCache<String, CachedJson>,
    /// 学生端当前投屏的值字节（`null` 或 `{...}`，不含 `"live":` 前缀）
    pub live: TtlCache<String, Arc<Vec<u8>>>,
    /// 讨论区共享部分（key = course_id）
    pub disc: TtlCache<String, Arc<DiscShared>>,
    /// 某人在某课点过赞的 id 集合（key = "course|student"）
    pub liked: TtlCache<String, Arc<Vec<i64>>>,
    /// 课程版本号：任何影响学生所见内容的写操作都 +1
    versions: Mutex<HashMap<String, u64>>,
    /// 配置后优先使用共享版本；Redis 不可用时保留本地版本与短 TTL。
    redis: Option<RedisVersions>,
    /// 每次启动换一个前缀，避免重启后版本号回退导致客户端一直拿到「没变」
    boot: String,
}

impl Caches {
    pub fn new() -> Self {
        Self::with_redis(None)
    }

    pub fn with_redis(redis: Option<RedisVersions>) -> Self {
        let boot = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
        Self {
            course_list: TtlCache::new(Duration::from_secs(15), 8),
            lessons: TtlCache::new(Duration::from_secs(30), 512),
            live: TtlCache::new(Duration::from_millis(1000), 512),
            disc: TtlCache::new(Duration::from_millis(1500), 512),
            // 键是「课程|学号」：5000 人 × 多门课会超过旧上限 2048，命中率会被淘汰打穿，
            // 这里放宽到 8192（每项只有几十字节）
            liked: TtlCache::new(Duration::from_secs(60), 8192),
            versions: Mutex::new(HashMap::new()),
            redis,
            boot,
        }
    }

    /// 当前版本号（形如 `a1b2c3d4-17`）。配置 Redis 时各实例读取同一计数。
    pub async fn version(&self, course_id: &str) -> String {
        let local = self
            .versions
            .lock()
            .unwrap()
            .get(course_id)
            .copied()
            .unwrap_or(0);
        let shared = if let Some(redis) = &self.redis {
            match redis.get(course_id).await {
                Some(value) => Some(value),
                None if local > 0 => Some(local),
                // Redis 已配置但暂时读不到键时仍使用共享格式，避免两个实例各自生成 boot 前缀。
                None => Some(0),
            }
        } else {
            None
        };
        match shared {
            Some(value) => format!("shared-{value}"),
            None => format!("{}-{}", self.boot, local),
        }
    }

    async fn bump_version(&self, course_id: &str) {
        {
            let mut versions = self.versions.lock().unwrap_or_else(|e| e.into_inner());
            let local = versions.entry(course_id.to_string()).or_insert(0);
            *local += 1;
            if versions.len() > 8192 {
                versions.retain(|_, n| *n > 0);
            }
        }
        // Redis 故障只记录并降级，不让已提交的写操作变成失败响应。
        if let Some(redis) = &self.redis {
            redis.bump(course_id).await;
        }
    }

    /// 某门课的学生可见内容变了：清缓存 + 版本 +1
    pub async fn invalidate_course(&self, course_id: &str) {
        self.live.remove(&course_id.to_string());
        self.lessons.remove(&course_id.to_string());
        self.disc.remove(&course_id.to_string());
        self.liked.remove_with_prefix(&format!("{course_id}|"));
        self.bump_version(course_id).await;
    }

    /// 课程列表变了（新建 / 删除 / 改可见性）
    pub fn invalidate_course_list(&self) {
        self.course_list.clear();
    }

    /// 只失效讨论区（发帖、点赞时用，不动课时缓存）
    pub async fn invalidate_discussion(&self, course_id: &str) {
        self.disc.remove(&course_id.to_string());
        self.liked.remove_with_prefix(&format!("{course_id}|"));
        self.bump_version(course_id).await;
    }

    /// 只失效投屏（开始上课 / 翻页 / 下课）
    pub async fn invalidate_live(&self, course_id: &str) {
        self.live.remove(&course_id.to_string());
        self.bump_version(course_id).await;
    }

    // 内部排障快照；暂不挂公开路由，后续应接入受保护的管理/监控接口。
    #[allow(dead_code)]
    pub fn snapshot(&self) -> serde_json::Value {
        let (lh, lm) = self.live.stats();
        let (dh, dm) = self.disc.stats();
        let (sh, sm) = self.lessons.stats();
        let (ch, cm) = self.course_list.stats();
        serde_json::json!({
            "entries": self.live.len() + self.disc.len() + self.lessons.len(),
            "live": { "hit": lh, "miss": lm },
            "disc": { "hit": dh, "miss": dm },
            "lessons": { "hit": sh, "miss": sm },
            "course_list": { "hit": ch, "miss": cm },
            "shared_version": self.redis.is_some(),
            "redis_failures": self.redis.as_ref().map(RedisVersions::failures).unwrap_or(0),
        })
    }
}

impl Default for Caches {
    fn default() -> Self {
        Self::new()
    }
}

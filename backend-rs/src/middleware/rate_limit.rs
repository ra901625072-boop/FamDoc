use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Sliding-window log rate limiter matching Python `InMemoryRateLimiter`.
#[derive(Default)]
pub struct InMemoryRateLimiter {
    store: Mutex<HashMap<String, Vec<f64>>>,
}

impl InMemoryRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_rate_limited(
        &self,
        key: &str,
        max_requests: usize,
        window_seconds: u64,
        increment: bool,
    ) -> bool {
        let now = unix_now_secs();
        let cutoff = now - window_seconds as f64;
        let mut store = self.store.lock();
        let entries = store.entry(key.to_string()).or_default();
        entries.retain(|&ts| ts > cutoff);

        if entries.len() >= max_requests {
            return true;
        }
        if increment {
            entries.push(now);
        }
        false
    }

    pub fn reset_key(&self, key: &str) {
        self.store.lock().remove(key);
    }

    pub fn clear(&self) {
        self.store.lock().clear();
    }
}

/// Pluggable rate limiter with optional Redis ZSET backend and safe in-memory fallback.
/// Fixes Python's Redis bug by checking count `>= max_requests` BEFORE adding a new entry
/// so blocked callers cannot indefinitely extend their own window or bloat Redis.
#[derive(Clone)]
pub struct PluggableRateLimiter {
    in_memory: Arc<InMemoryRateLimiter>,
    redis_client: Option<redis::Client>,
    redis_failed: Arc<AtomicBool>,
}

impl PluggableRateLimiter {
    pub fn new(redis_url: Option<&str>) -> Self {
        let redis_client = redis_url.and_then(|url| match redis::Client::open(url) {
            Ok(client) => Some(client),
            Err(e) => {
                tracing::error!("Failed to initialize Redis rate limiter client: {e}");
                None
            }
        });

        Self {
            in_memory: Arc::new(InMemoryRateLimiter::new()),
            redis_client,
            redis_failed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub async fn is_rate_limited(
        &self,
        key: &str,
        max_requests: usize,
        window_seconds: u64,
        increment: bool,
    ) -> bool {
        if let Some(ref client) = self.redis_client {
            if !self.redis_failed.load(Ordering::Relaxed) {
                match self
                    .check_redis(client, key, max_requests, window_seconds, increment)
                    .await
                {
                    Ok(limited) => return limited,
                    Err(e) => {
                        tracing::warn!(
                            "Redis rate limiter exception: {e}. Falling back to in-memory."
                        );
                        self.redis_failed.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        self.in_memory
            .is_rate_limited(key, max_requests, window_seconds, increment)
    }

    async fn check_redis(
        &self,
        client: &redis::Client,
        key: &str,
        max_requests: usize,
        window_seconds: u64,
        increment: bool,
    ) -> redis::RedisResult<bool> {
        let mut conn = client.get_multiplexed_async_connection().await?;
        let zset_key = format!("rate_limit:{key}");
        let now = unix_now_secs();
        let cutoff = now - window_seconds as f64;

        let _: () = redis::cmd("ZREMRANGEBYSCORE")
            .arg(&zset_key)
            .arg(0.0)
            .arg(cutoff)
            .query_async(&mut conn)
            .await?;

        let count: usize = redis::cmd("ZCARD")
            .arg(&zset_key)
            .query_async(&mut conn)
            .await?;

        if count >= max_requests {
            return Ok(true);
        }

        if increment {
            let member = format!("{now}:{}", &uuid::Uuid::new_v4().simple().to_string()[..4]);
            let mut pipe = redis::pipe();
            pipe.cmd("ZADD")
                .arg(&zset_key)
                .arg(now)
                .arg(member)
                .ignore();
            pipe.cmd("EXPIRE")
                .arg(&zset_key)
                .arg(window_seconds as i64)
                .ignore();
            let _: () = pipe.query_async(&mut conn).await?;
        }

        Ok(false)
    }

    pub async fn reset_key(&self, key: &str) {
        if let Some(ref client) = self.redis_client {
            if !self.redis_failed.load(Ordering::Relaxed) {
                if let Ok(mut conn) = client.get_multiplexed_async_connection().await {
                    let zset_key = format!("rate_limit:{key}");
                    let _: redis::RedisResult<()> =
                        redis::cmd("DEL").arg(zset_key).query_async(&mut conn).await;
                }
            }
        }
        self.in_memory.reset_key(key);
    }

    pub fn clear_in_memory(&self) {
        self.in_memory.clear();
    }
}

fn unix_now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

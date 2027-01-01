use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Thread-safe TTL cache storing JSON values with O(1) amortized FIFO/expired eviction.
pub struct TTLCache<V: Clone> {
    inner: Mutex<CacheInner<V>>,
    default_ttl: Duration,
    max_size: usize,
}

struct CacheInner<V> {
    map: HashMap<String, (V, Instant)>,
    order: VecDeque<(String, Instant)>,
}

impl<V: Clone> TTLCache<V> {
    pub fn new(default_ttl_secs: u64, max_size: usize) -> Self {
        Self {
            inner: Mutex::new(CacheInner {
                map: HashMap::new(),
                order: VecDeque::new(),
            }),
            default_ttl: Duration::from_secs(default_ttl_secs),
            max_size: max_size.max(1),
        }
    }

    pub fn get(&self, key: &str) -> Option<V> {
        let now = Instant::now();
        let mut inner = self.inner.lock();
        match inner.map.get(key) {
            Some((val, exp)) if now <= *exp => Some(val.clone()),
            Some(_) => {
                inner.map.remove(key);
                None
            }
            None => None,
        }
    }

    pub fn set(&self, key: impl Into<String>, value: V) {
        self.set_with_ttl(key, value, self.default_ttl);
    }

    pub fn set_with_ttl(&self, key: impl Into<String>, value: V, ttl: Duration) {
        let now = Instant::now();
        let exp = now + ttl;
        let key = key.into();
        let mut inner = self.inner.lock();

        if inner.map.len() >= self.max_size && !inner.map.contains_key(&key) {
            // Drain expired entries from the front first
            while let Some((front_key, front_exp)) = inner.order.front() {
                if *front_exp < now {
                    let k = front_key.clone();
                    let fe = *front_exp;
                    inner.order.pop_front();
                    if inner.map.get(&k).is_some_and(|(_, cur_exp)| *cur_exp == fe) {
                        inner.map.remove(&k);
                    }
                } else {
                    break;
                }
            }
            // If still at capacity, evict the oldest live entry
            while inner.map.len() >= self.max_size {
                if let Some((old_key, old_exp)) = inner.order.pop_front() {
                    if inner
                        .map
                        .get(&old_key)
                        .is_some_and(|(_, cur_exp)| *cur_exp == old_exp)
                    {
                        inner.map.remove(&old_key);
                        break;
                    }
                } else {
                    break;
                }
            }
        }

        inner.map.insert(key.clone(), (value, exp));
        inner.order.push_back((key, exp));
    }

    pub fn invalidate(&self, key: &str) {
        self.inner.lock().map.remove(key);
    }

    pub fn invalidate_prefix(&self, prefix: &str) {
        let mut inner = self.inner.lock();
        inner.map.retain(|k, _| !k.starts_with(prefix));
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock();
        inner.map.clear();
        inner.order.clear();
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Shared family-scoped caches matching Python `cache.py`.
/// Note: Cached payloads MUST NOT embed per-user `preview_token` JWTs;
/// tokens are minted per caller after cache retrieval to prevent cross-user leakage.
pub struct FamilyCaches {
    pub dashboard: TTLCache<serde_json::Value>,
    pub folder_listing: TTLCache<serde_json::Value>,
    pub search: TTLCache<serde_json::Value>,
}

impl FamilyCaches {
    pub fn new(dashboard_ttl: u64, folder_ttl: u64, search_ttl: u64) -> Self {
        Self {
            dashboard: TTLCache::new(dashboard_ttl, 100),
            folder_listing: TTLCache::new(folder_ttl, 200),
            search: TTLCache::new(search_ttl, 100),
        }
    }

    pub fn invalidate_family(&self, family_id: &str) {
        self.dashboard.invalidate(&format!("stats:{family_id}"));
        self.folder_listing
            .invalidate_prefix(&format!("files:{family_id}:"));
        self.folder_listing
            .invalidate_prefix(&format!("folders:{family_id}"));
        self.search
            .invalidate_prefix(&format!("search:{family_id}:"));
        tracing::debug!(family_id, "Invalidated all caches for family");
    }
}

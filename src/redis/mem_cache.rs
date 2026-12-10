use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::config::MemCacheConfig;

/// Populated once from `GlobalConfig` before the server starts serving requests.
static MEM_CACHE_CONFIG: OnceLock<MemCacheConfig> = OnceLock::new();
/// `cache_config.service_config_ttl`, in milliseconds: how long a process keeps a service config,
/// a merchant account or a payment-flow answer it read.
static SERVICE_CONFIG_TTL_MS: OnceLock<u64> = OnceLock::new();

/// Called from `main()` immediately after the config is loaded.
/// Must be called before the first request is served.
pub fn init(config: MemCacheConfig, service_config_ttl_secs: i64) {
    let _ = MEM_CACHE_CONFIG.set(config);
    let _ = SERVICE_CONFIG_TTL_MS.set(u64::try_from(service_config_ttl_secs).unwrap_or(0) * 1000);
}

pub fn mem_cache_config() -> &'static MemCacheConfig {
    MEM_CACHE_CONFIG.get_or_init(MemCacheConfig::default)
}

/// The TTL for caches of database-backed configuration; 5 minutes until `init` runs.
pub fn service_config_ttl_ms() -> u64 {
    *SERVICE_CONFIG_TTL_MS.get_or_init(|| 300_000)
}

// ── SR V3 score cache ─────────────────────────────────────────────────────────
//
// Short-lived (75ms) in-process cache for gateway SR scores read in the routing
// hot-path (`get_cached_scores_based_on_srv3`).  The async-feedback path already
// means Redis scores lag reality by a round-trip; 75ms of additional staleness
// is imperceptible to the MAB algorithm (scores average over 200-500 txns).
//
// The analytics snapshot caller (`gateway_scoring_service.rs`) deliberately
// bypasses this cache by calling `get_score_from_redis` directly.
pub static SR_SCORE_CACHE: Lazy<TypedCache<f64>> =
    Lazy::new(|| TypedCache::new(mem_cache_config().sr_score_ttl_ms, 50_000));

// ── Generic hot-path cache ────────────────────────────────────────────────────
//
// Strongly-typed TTL cache for any Clone + Send + Sync value.
//
// Design properties:
//   - Every access takes a `std::sync::Mutex` and holds it without awaiting, so
//     a request that finds it held waits nanoseconds rather than missing a
//     value that is in memory.
//   - Values are stored as `Arc<T>`. The Mutex is held only for a HashMap
//     lookup + `Arc::clone` (one atomic increment — nanoseconds).  The actual
//     `T::clone` happens after the lock is released, so large values (e.g.
//     `Vec<GatewayOutage>`) never cause lock contention under high concurrency.
//   - `Arc::new(value)` in `store` runs before the lock is acquired for the
//     same reason.
//   - Bounded by `max_size`: a store into a full cache evicts an arbitrary
//     entry, without scanning for an expired one.
//   - `remove` and `clear` advance a generation, and
//     `get_or_load` drops a value loaded before it, so a load that raced an
//     invalidation cannot put the stale value back.
pub struct TypedCache<T: Clone + Send + Sync> {
    data: std::sync::Mutex<HashMap<String, (Arc<T>, Instant)>>,
    ttl: Duration,
    max_size: usize,
    /// Advanced, under the lock, by every `remove` and `clear`.
    generation: AtomicU64,
}

impl<T: Clone + Send + Sync> TypedCache<T> {
    pub fn new(ttl_ms: u64, max_size: usize) -> Self {
        Self {
            data: std::sync::Mutex::new(HashMap::new()),
            ttl: Duration::from_millis(ttl_ms),
            max_size,
            generation: AtomicU64::new(0),
        }
    }

    /// The cached value for `key`, or `load`'s answer, kept unless an entry was removed or the
    /// cache cleared while it loaded (the answer may predate that invalidation). An `Err` from
    /// `load` is returned and not kept, so the next call loads again.
    pub async fn get_or_load<E, F>(&self, key: &str, load: impl FnOnce() -> F) -> Result<T, E>
    where
        F: std::future::Future<Output = Result<T, E>>,
    {
        if let Some(value) = self.get(key) {
            return Ok(value);
        }
        let generation = self.generation();
        let value = load().await?;
        self.store_unless_changed(key.to_string(), value.clone(), generation);
        Ok(value)
    }

    /// Read before loading a value; pass it to `store_unless_changed` when the load ends.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Stores a value loaded after `generation` was read, unless an entry was removed, the cache
    /// cleared or a value `put` since then (the loaded value may predate that change).
    pub fn store_unless_changed(&self, key: String, value: T, generation: u64) {
        self.store_if(key, value, |current| current == generation);
    }

    /// Drops `key`, waiting for the lock if it is held.
    pub fn remove(&self, key: &str) {
        let mut data = self.lock();
        data.remove(key);
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Drops every entry, waiting for the lock if it is held.
    pub fn clear(&self) {
        let mut data = self.lock();
        data.clear();
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Arc<T>, Instant)>> {
        // The map stays consistent if a holder panicked: every update is a single insert or remove.
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Returns the cached value if present and within TTL.
    /// Lock is held only for the HashMap lookup + Arc::clone (nanoseconds).
    /// T::clone runs outside the lock so large values don't create contention.
    pub fn get(&self, key: &str) -> Option<T> {
        let arc = {
            let data = self.lock();
            let (arc, stored_at) = data.get(key)?;
            if stored_at.elapsed() >= self.ttl {
                return None;
            }
            arc.clone() // Arc::clone — one atomic increment
        }; // Mutex released here
        Some((*arc).clone()) // T::clone outside the lock
    }

    /// Stores a value. Arc allocation happens before acquiring the lock.
    pub fn store(&self, key: String, value: T) {
        self.store_if(key, value, |_| true);
    }

    fn store_if(&self, key: String, value: T, generation_ok: impl FnOnce(u64) -> bool) {
        let arc = Arc::new(value); // heap allocation before the lock
        let mut data = self.lock();
        if !generation_ok(self.generation.load(Ordering::Acquire)) {
            return;
        }
        self.insert(&mut data, key, arc);
    }

    /// Stores a value this process just wrote to its source, waiting for the lock if it is held, so
    /// the old value is never left behind. Advances the generation, so a load that started before
    /// the write cannot put the old value back.
    pub fn put(&self, key: String, value: T) {
        let arc = Arc::new(value);
        let mut data = self.lock();
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.insert(&mut data, key, arc);
    }

    fn insert(&self, data: &mut HashMap<String, (Arc<T>, Instant)>, key: String, value: Arc<T>) {
        // Any entry makes room: an expired one already reads as a miss, so looking for one first
        // would only hold the lock longer.
        if data.len() >= self.max_size && !data.contains_key(&key) {
            if let Some(evict) = data.keys().next().cloned() {
                data.remove(&evict);
            }
        }
        data.insert(key, (value, Instant::now()));
    }
}

#[cfg(test)]
mod typed_cache_tests {
    use super::TypedCache;

    #[test]
    fn a_stored_value_is_served_until_removed() {
        let cache = TypedCache::new(60_000, 10);
        cache.store("k".to_string(), 1);
        assert_eq!(cache.get("k"), Some(1));
        cache.remove("k");
        assert_eq!(cache.get("k"), None);
    }

    #[test]
    fn a_full_cache_takes_a_new_key_and_keeps_its_size() {
        let cache = TypedCache::new(60_000, 2);
        cache.store("a".to_string(), 1);
        cache.store("b".to_string(), 2);
        cache.store("b".to_string(), 3);
        assert_eq!((cache.get("a"), cache.get("b")), (Some(1), Some(3)));
        cache.store("c".to_string(), 4);
        assert_eq!(cache.get("c"), Some(4));
        let kept = ["a", "b"].iter().filter(|k| cache.get(k).is_some()).count();
        assert_eq!(kept, 1);
    }

    #[test]
    fn clear_drops_every_entry() {
        let cache = TypedCache::new(60_000, 10);
        cache.store("a".to_string(), 1);
        cache.store("b".to_string(), 2);
        cache.clear();
        assert_eq!(cache.get("a"), None);
        assert_eq!(cache.get("b"), None);
    }

    #[test]
    fn readers_at_the_same_moment_all_find_the_value() {
        let cache = std::sync::Arc::new(TypedCache::new(60_000, 10));
        cache.store("k".to_string(), 1);
        let readers: Vec<_> = (0..8)
            .map(|_| {
                let cache = cache.clone();
                std::thread::spawn(move || (0..50_000).filter(|_| cache.get("k").is_none()).count())
            })
            .collect();
        let misses: usize = readers
            .into_iter()
            .map(|reader| reader.join().expect("reader"))
            .sum();
        assert_eq!(misses, 0);
    }

    #[test]
    fn writers_at_the_same_moment_all_store() {
        let cache = std::sync::Arc::new(TypedCache::new(60_000, 10_000));
        let writers: Vec<_> = (0..8)
            .map(|writer| {
                let cache = cache.clone();
                std::thread::spawn(move || {
                    for i in 0..500 {
                        cache.store(format!("{writer}:{i}"), i);
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().expect("writer");
        }
        let stored = (0..8)
            .flat_map(|writer| (0..500).map(move |i| format!("{writer}:{i}")))
            .filter(|key| cache.get(key).is_some())
            .count();
        assert_eq!(stored, 8 * 500);
    }

    fn run<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(future)
    }

    #[test]
    fn a_loaded_value_is_kept_and_an_error_is_not() {
        let cache = TypedCache::new(60_000, 10);
        assert_eq!(
            run(cache.get_or_load("k", || async { Err::<i32, _>("down") })),
            Err("down")
        );
        assert_eq!(cache.get("k"), None);

        assert_eq!(
            run(cache.get_or_load("k", || async { Ok::<_, ()>(1) })),
            Ok(1)
        );
        assert_eq!(
            run(cache.get_or_load("k", || async { Ok::<_, ()>(2) })),
            Ok(1)
        );
    }

    #[test]
    fn a_value_loaded_across_an_invalidation_is_not_kept() {
        let cache = TypedCache::new(60_000, 10);
        let loaded = run(cache.get_or_load("k", || async {
            cache.remove("k");
            Ok::<_, ()>(1)
        }));
        assert_eq!(loaded, Ok(1));
        assert_eq!(cache.get("k"), None);

        let loaded = run(cache.get_or_load("k", || async {
            cache.clear();
            Ok::<_, ()>(2)
        }));
        assert_eq!(loaded, Ok(2));
        assert_eq!(cache.get("k"), None);
    }

    #[test]
    fn a_value_read_before_a_put_does_not_replace_it() {
        let cache = TypedCache::new(60_000, 10);
        let generation = cache.generation();
        cache.put("k".to_string(), 2);
        cache.store_unless_changed("k".to_string(), 1, generation);
        assert_eq!(cache.get("k"), Some(2));
    }
}

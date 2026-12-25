use super::mem_cache::{service_config_ttl_ms, TypedCache};
use crate::app::get_tenant_app_state;
use crate::logger;
use crate::redis::feature::RedisDataStruct;
use crate::types::service_configuration;
use crate::utils::StringExt;
use serde::Deserialize;

// Converted type synonyms
// Original Haskell type: KVDBName
pub type KVDBName = String;

/// Service-config values this process read, by prefixed key. An empty value marks a key with none.
static SERVICE_CONFIG_MEMORY: once_cell::sync::Lazy<TypedCache<String>> =
    once_cell::sync::Lazy::new(|| TypedCache::new(service_config_ttl_ms(), 50_000));

fn get_from_memory_cache(prefixed_key: &str) -> Option<String> {
    SERVICE_CONFIG_MEMORY.get(prefixed_key)
}

/// Keeps a value a read found, unless the cache changed after `generation` (read before the read
/// began): a write or invalidation since then may have replaced it. Skipped too when another request
/// holds the cache: the next read finds it in Redis.
fn set_to_memory_cache(prefixed_key: &str, value: &str, generation: u64) {
    SERVICE_CONFIG_MEMORY.store_unless_changed(
        prefixed_key.to_string(),
        value.to_string(),
        generation,
    );
}

/// Drops every service config this process holds.
pub(crate) fn clear_service_config_memory() {
    SERVICE_CONFIG_MEMORY.clear();
}

async fn get_from_redis_cache(prefixed_key: &str) -> Result<String, String> {
    let app_state = get_tenant_app_state().await;
    app_state
        .redis_conn
        .get_key_string(prefixed_key)
        .await
        .map_err(|e| format!("Redis cache get failed: {:?}", e))
}

async fn set_to_redis_cache(prefixed_key: &str, value: &str, ttl_seconds: i64) {
    let app_state = get_tenant_app_state().await;
    // A failed write is skipped; the next miss writes it again.
    if let Err(e) = app_state
        .redis_conn
        .setx(
            prefixed_key,
            value,
            ttl_seconds,
            None,
            RedisDataStruct::STRING,
        )
        .await
    {
        crate::logger::warn!(
            tag = "redis_cache_write_failed",
            action = "redis_cache_write_failed",
            "Failed to write Redis cache for key: {}, error: {:?}",
            prefixed_key,
            e
        );
    }
}

/// Writes a value a read found in the database (or its default) to Redis without holding the
/// caller, who already has it: a Redis that does not answer costs the read path one timeout per key,
/// not two. Config writes stay awaited, so their value is in Redis before the invalidation goes out.
fn fill_redis_cache(prefixed_key: String, value: String, ttl_seconds: i64) {
    tokio::spawn(async move { set_to_redis_cache(&prefixed_key, &value, ttl_seconds).await });
}

// Converted functions
// Original Haskell function: findByNameFromRedis
pub async fn findByNameFromRedis<A>(key: String) -> Option<A>
where
    A: for<'de> Deserialize<'de>,
{
    findByNameFromRedisHelper(key, Some(extractValue)).await
}

// Original Haskell function: findByNameFromRedisWithDecode
pub async fn findByNameFromRedisWithDecode<A>(
    key: String,
    decode_fn: impl Fn(String) -> Option<A>,
) -> Option<A>
where
    A: for<'de> Deserialize<'de>,
{
    findByNameFromRedisHelper(key, Some(decode_fn)).await
}

pub async fn findByNameFromRedisHelper<A>(
    key: String,
    decode_fn: Option<impl Fn(String) -> Option<A>>,
) -> Option<A>
where
    A: for<'de> Deserialize<'de>,
{
    let app_state = get_tenant_app_state().await;
    let prefixed_key = app_state.config.cache_config.add_prefix(&key);
    let ttl_seconds = app_state.config.cache_config.service_config_ttl;
    let generation = SERVICE_CONFIG_MEMORY.generation();

    match get_from_memory_cache(&prefixed_key) {
        Some(cache_value) => {
            logger::debug!(
                tag = "memory_cache",
                action = "hit",
                "Memory cache hit for key: {}",
                key
            );
            if cache_value.is_empty() {
                return None;
            }
            return match &decode_fn {
                Some(func) => func(cache_value),
                None => extractValue(cache_value),
            };
        }
        None => {
            logger::debug!(
                tag = "memory_cache",
                action = "miss",
                "Memory cache miss for key: {}, checking Redis",
                key
            );
        }
    }

    match get_from_redis_cache(&prefixed_key).await {
        Ok(redis_value) if !redis_value.is_empty() => {
            logger::debug!(
                tag = "redis_cache",
                action = "hit",
                "Redis cache hit for key: {}",
                key
            );
            set_to_memory_cache(&prefixed_key, &redis_value, generation);
            return match &decode_fn {
                Some(func) => func(redis_value),
                None => extractValue(redis_value),
            };
        }
        Ok(_) => {
            // Empty string is a negative-cache sentinel written by evict_service_config.
            // Propagate it to the memory cache so subsequent lookups in this process
            // short-circuit here instead of falling through to the DB again.
            logger::debug!(
                tag = "redis_cache",
                action = "negative_hit",
                "Redis negative cache hit for key: {}",
                key
            );
            set_to_memory_cache(&prefixed_key, "", generation);
            return None;
        }
        _ => {
            logger::debug!(
                tag = "redis_cache",
                action = "miss",
                "Redis cache miss for key: {}, falling back to database",
                key
            );
        }
    }

    let res = service_configuration::find_config_by_name(key.clone()).await;

    match res {
        Ok(Some(service_config)) => match service_config.value {
            Some(value) => {
                fill_redis_cache(prefixed_key.clone(), value.clone(), ttl_seconds);
                set_to_memory_cache(&prefixed_key, &value, generation);

                match decode_fn {
                    Some(func) => func(value),
                    None => extractValue(value),
                }
            }
            None => {
                // Only cache the negative result in memory, not Redis, so a subsequent
                // SET in Redis can be picked up after the memory TTL expires.
                set_to_memory_cache(&prefixed_key, "", generation);
                None
            }
        },
        Ok(None) => {
            set_to_memory_cache(&prefixed_key, "", generation);
            None
        }
        Err(_) => None,
    }
}

// Function to find value from memory cache/DB and return default if not present
pub async fn findByNameFromRedisWithDefault<A>(key: String, default_value: A) -> A
where
    A: for<'de> Deserialize<'de> + serde::Serialize + Clone,
{
    let generation = SERVICE_CONFIG_MEMORY.generation();
    // First try to get the value using the helper function
    let result = findByNameFromRedisHelper(key.clone(), Some(extractValue::<A>)).await;

    match result {
        Some(value) => value,
        None => {
            // Serialize the default value to JSON string
            match serde_json::to_string(&default_value) {
                Ok(default_json) => {
                    // Cache the default value for future use
                    let app_state = get_tenant_app_state().await;
                    let prefixed_key = app_state.config.cache_config.add_prefix(&key);
                    let ttl_seconds = app_state.config.cache_config.service_config_ttl;

                    fill_redis_cache(prefixed_key.clone(), default_json.clone(), ttl_seconds);
                    set_to_memory_cache(&prefixed_key, &default_json, generation);

                    logger::debug!(
                        tag = "cache",
                        action = "default_cached",
                        "Cached default value for key: {}",
                        key
                    );
                }
                Err(e) => {
                    logger::warn!(
                        tag = "cache",
                        action = "serialize_failed",
                        "Failed to serialize default value for key: {}, error: {:?}",
                        key,
                        e
                    );
                }
            }

            default_value
        }
    }
}

/// Write-through: update both Redis and memory cache after a successful DB write.
/// Call this after `update_config` or `insert_config` succeeds.
pub async fn write_through_service_config(key: String, value: &str) {
    let app_state = get_tenant_app_state().await;
    let prefixed_key = app_state.config.cache_config.add_prefix(&key);
    let ttl = app_state.config.cache_config.service_config_ttl;
    set_to_redis_cache(&prefixed_key, value, ttl).await;
    SERVICE_CONFIG_MEMORY.put(prefixed_key, value.to_string());
    super::invalidation::publish(super::invalidation::CacheKind::ServiceConfig(key)).await;
}

/// Evict a service_config key from both Redis and memory cache after a DB delete.
/// Caches an empty string (consistent with how `findByNameFromRedisHelper` signals "not found").
pub async fn evict_service_config(key: String) {
    let app_state = get_tenant_app_state().await;
    let prefixed_key = app_state.config.cache_config.add_prefix(&key);
    let ttl = app_state.config.cache_config.service_config_ttl;
    set_to_redis_cache(&prefixed_key, "", ttl).await;
    SERVICE_CONFIG_MEMORY.put(prefixed_key, String::new());
    super::invalidation::publish(super::invalidation::CacheKind::ServiceConfig(key)).await;
}

/// Drop this process's in-memory copy of a service_config key; the next read falls through to Redis.
pub(crate) fn evict_service_config_from_memory(
    cache_config: &crate::config::CacheConfig,
    key: &str,
) {
    SERVICE_CONFIG_MEMORY.remove(&cache_config.add_prefix(key));
}

pub fn extractValue<A>(value: String) -> Option<A>
where
    A: for<'de> Deserialize<'de>,
{
    value.parse_struct("generic type").ok()
}

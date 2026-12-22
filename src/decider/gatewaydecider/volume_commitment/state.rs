use super::plan::SteeringPlan;

const PLAN_CACHE_TTL_MS: u64 = 5_000;

const PLAN_CACHE_MAX: usize = 10_000;

static PLAN_CACHE: once_cell::sync::Lazy<
    crate::redis::mem_cache::TypedCache<Option<SteeringPlan>>,
> = once_cell::sync::Lazy::new(|| {
    crate::redis::mem_cache::TypedCache::new(PLAN_CACHE_TTL_MS, PLAN_CACHE_MAX)
});

const TEST_CYCLE_MARK_TTL_SECS: i64 = 24 * 3600;

static TEST_CYCLE_CACHE: once_cell::sync::Lazy<crate::redis::mem_cache::TypedCache<bool>> =
    once_cell::sync::Lazy::new(|| {
        crate::redis::mem_cache::TypedCache::new(PLAN_CACHE_TTL_MS, PLAN_CACHE_MAX)
    });

pub struct RedisStateStore;

impl RedisStateStore {
    pub async fn load_plan(&self, merchant_id: &str) -> Option<SteeringPlan> {
        let key = Self::plan_key(merchant_id);
        PLAN_CACHE
            .get_or_load(&key, || async {
                let state = crate::app::get_tenant_app_state().await;
                let raw = state
                    .redis_conn
                    .get_key_string(&key)
                    .await
                    .map_err(|_| ())?;

                let plan = if raw.is_empty() {
                    None
                } else {
                    match serde_json::from_str::<SteeringPlan>(&raw) {
                        Ok(plan) => Some(plan),
                        Err(error) => {
                            crate::logger::error!(
                                tag = "volume_commitment",
                                merchant_id = merchant_id,
                                "could not parse the stored plan: {error}"
                            );
                            None
                        }
                    }
                };
                Ok::<_, ()>(plan)
            })
            .await
            .ok()
            .flatten()
    }

    pub async fn store_plan(&self, merchant_id: &str, plan: &SteeringPlan) {
        let key = Self::plan_key(merchant_id);

        let ttl_secs = (plan.stale_after_epoch_secs - chrono::Utc::now().timestamp()).max(1);

        let state = crate::app::get_tenant_app_state().await;
        let stored = match serde_json::to_string(plan) {
            Ok(raw) => match state.redis_conn.set_key_with_ttl(&key, raw, ttl_secs).await {
                Ok(_) => true,
                Err(error) => {
                    crate::logger::error!(
                        tag = "volume_commitment",
                        merchant_id = merchant_id,
                        "could not store the plan in redis: {error:?}"
                    );
                    false
                }
            },
            Err(error) => {
                crate::logger::error!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    "could not serialize the plan: {error}"
                );
                false
            }
        };

        if stored {
            PLAN_CACHE.put(key, Some(plan.clone()));

            if plan.is_test_cycle() {
                self.mark_test_cycle(merchant_id).await;
            }
        }
    }

    pub async fn clear_plan(&self, merchant_id: &str) {
        let key = Self::plan_key(merchant_id);
        PLAN_CACHE.put(key.clone(), None);

        let state = crate::app::get_tenant_app_state().await;
        let mark = Self::test_cycle_key(merchant_id);
        TEST_CYCLE_CACHE.put(mark.clone(), false);
        let _ = state.redis_conn.delete_key(&mark).await;
        if let Err(error) = state.redis_conn.delete_key(&key).await {
            crate::logger::error!(
                tag = "volume_commitment",
                merchant_id = merchant_id,
                "could not delete the stored plan from redis: {error:?}"
            );
        }
    }

    pub async fn mark_test_cycle(&self, merchant_id: &str) {
        let key = Self::test_cycle_key(merchant_id);
        let state = crate::app::get_tenant_app_state().await;
        if let Err(error) = state
            .redis_conn
            .set_key_with_ttl(&key, "1".to_string(), TEST_CYCLE_MARK_TTL_SECS)
            .await
        {
            crate::logger::error!(
                tag = "volume_commitment",
                merchant_id = merchant_id,
                "could not mark the test cycle in redis: {error:?}"
            );
        } else {
            TEST_CYCLE_CACHE.put(key, true);
        }
    }

    pub async fn test_cycle_marked(&self, merchant_id: &str) -> bool {
        let key = Self::test_cycle_key(merchant_id);
        TEST_CYCLE_CACHE
            .get_or_load(&key, || async {
                let state = crate::app::get_tenant_app_state().await;
                state
                    .redis_conn
                    .get_key_string(&key)
                    .await
                    .map(|raw| !raw.is_empty())
                    .map_err(|_| ())
            })
            .await
            .unwrap_or(false)
    }

    pub async fn try_acquire_run_lease(&self, merchant_id: &str, ttl_secs: u64) -> bool {
        let state = crate::app::get_tenant_app_state().await;
        let started_at = chrono::Utc::now().timestamp().to_string();
        let ttl = i64::try_from(ttl_secs.max(1)).unwrap_or(i64::MAX);
        match state
            .redis_conn
            .set_key_if_not_exists(&Self::lease_key(merchant_id), &started_at, ttl)
            .await
        {
            Ok(acquired) => acquired,
            Err(error) => {
                crate::logger::error!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    "could not take the forecast lease in redis: {error:?}"
                );
                false
            }
        }
    }

    pub async fn release_run_lease(&self, merchant_id: &str) {
        let state = crate::app::get_tenant_app_state().await;
        if let Err(error) = state
            .redis_conn
            .delete_key(&Self::lease_key(merchant_id))
            .await
        {
            crate::logger::warn!(
                tag = "volume_commitment",
                merchant_id = merchant_id,
                "could not release the forecast lease; the merchant waits out the interval: {error:?}"
            );
        }
    }

    pub async fn last_run_started_at(&self, merchant_id: &str) -> Option<i64> {
        let state = crate::app::get_tenant_app_state().await;
        let raw = state
            .redis_conn
            .get_key_string(&Self::lease_key(merchant_id))
            .await
            .ok()?;
        raw.parse().ok()
    }

    fn plan_key(merchant_id: &str) -> String {
        format!("vc_plan_{merchant_id}")
    }

    fn test_cycle_key(merchant_id: &str) -> String {
        format!("vc_test_cycle_{merchant_id}")
    }

    fn lease_key(merchant_id: &str) -> String {
        format!("vc_run_lease_{merchant_id}")
    }
}

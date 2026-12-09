// Automatically converted from Haskell to Rust
// Generated on 2025-03-24 14:35:34

use josekit::Value;

use crate::{
    decider::{
        configs::env_vars::enable_merchant_config_entity_lookup,
        gatewaydecider::constants::MerchantConfigEntityLevelLookupCutover,
    },
    logger,
    redis::{
        cache::findByNameFromRedis,
        mem_cache::{mem_cache_config, service_config_ttl_ms, TypedCache},
        types::ServiceConfigKey,
    },
    types::{
        country::country_iso::CountryISO,
        merchant::id::MerchantPId,
        merchant_config::{
            merchant_config::{
                load_merchant_config_by_mpid_category_and_name,
                load_merchant_config_by_mpid_category_name_and_status, MerchantConfig,
            },
            types::{
                config_category_to_text, config_status_to_text, ConfigCategory, ConfigStatus,
                PfMcConfig,
            },
        },
        payment_flow::{payment_flows_to_text, PaymentFlow},
        tenant::tenant_config::{
            ConfigType, ModuleName, TenantConfigStatus, TenantConfigValueType,
        },
        tenant_config::{
            get_arr_active_tenant_config_by_tenant_id_module_name_module_key_and_arr_type,
            get_arr_active_tenant_config_by_tenant_id_module_name_module_key_and_arr_type_and_country,
            TenantConfig,
        },
    },
};

use once_cell::sync::Lazy;

// ── Payment-flow config cache ─────────────────────────────────────────────────
//
// 60-second TTL per (merchant, module, payment_flow, country) combination.
// Payment flow config changes only via the admin dashboard, so a 60-second
// stale window eliminates a per-request DB round-trip on the routing hot-path
// without meaningful operational impact.
//
// TTL is read from [mem_cache] payment_flow_ttl_ms in the TOML config (default 60 000ms = 60s).
// Uses TypedCache (Mutex + try_lock) — non-blocking, safe on single-core.
static PAYMENT_FLOW_CACHE: Lazy<TypedCache<bool>> =
    Lazy::new(|| TypedCache::new(mem_cache_config().payment_flow_ttl_ms, 10_000));

//     #[serde(rename = "CONFIG_DISABLED")]
//     ConfigDisabled,

//     #[serde(rename = "CONFIG_ENABLED")]
//     ConfigEnabled(A),

pub async fn getMerchantConfigEntityLevelLookupConfig() -> Option<PfMcConfig> {
    if enable_merchant_config_entity_lookup() {
        findByNameFromRedis(MerchantConfigEntityLevelLookupCutover.get_key()).await
    } else {
        None
    }
}

/// Whether a merchant has payment flows enabled, as this process last read it, by
/// `mc_pf_*` key.
static MERCHANT_PAYMENT_FLOW_MEMORY: Lazy<TypedCache<bool>> =
    Lazy::new(|| TypedCache::new(service_config_ttl_ms(), 50_000));

/// `key`'s cached answer, or `read`'s, kept for the service-config TTL.
async fn cached_answer<F>(key: &str, read: impl FnOnce() -> F) -> bool
where
    F: std::future::Future<Output = bool>,
{
    MERCHANT_PAYMENT_FLOW_MEMORY
        .get_or_load(key, || async {
            Ok::<_, std::convert::Infallible>(read().await)
        })
        .await
        .unwrap_or_else(|never| match never {})
}

/// Drops every payment-flow answer this process holds.
pub(crate) fn clear_cached_payment_flows() {
    MERCHANT_PAYMENT_FLOW_MEMORY.clear();
}

// Original Haskell function: isMerchantEnabledForPaymentFlows
pub async fn isMerchantEnabledForPaymentFlows(
    merchant_id: MerchantPId,
    payment_flows: Vec<PaymentFlow>,
) -> bool {
    let flow_texts: Vec<String> = payment_flows.iter().map(payment_flows_to_text).collect();
    let cache_key = format!("mc_pf_arr_{}_{}", merchant_id.0, flow_texts.join("_"));
    cached_answer(&cache_key, || async {
        let mc_arr = load_merchant_config_by_mpid_category_and_name(
            merchant_id,
            config_category_to_text(ConfigCategory::PaymentFlow),
            flow_texts.join(","),
        )
        .await;
        let is_valid_length = mc_arr.iter().count() == payment_flows.len();
        let are_all_pfs_enabled = mc_arr.iter().all(|mc| mc.status == ConfigStatus::ENABLED);
        if !is_valid_length {
            logMerConfigLengthMisMatchError(flow_texts, mc_arr.into_iter().collect());
        }
        is_valid_length && are_all_pfs_enabled
    })
    .await
}

// Original Haskell function: isPaymentFlowEnabledForMerchant
pub async fn isPaymentFlowEnabledForMerchant(
    merchant_p_id: MerchantPId,
    payment_flow: PaymentFlow,
) -> bool {
    let config_name = payment_flows_to_text(&payment_flow);
    let cache_key = format!("mc_pf_{}_{}", merchant_p_id.0, config_name);
    cached_answer(&cache_key, || async {
        load_merchant_config_by_mpid_category_name_and_status(
            merchant_p_id,
            config_category_to_text(ConfigCategory::PaymentFlow),
            config_name,
            config_status_to_text(ConfigStatus::ENABLED),
        )
        .await
        .is_some()
    })
    .await
}

// // Original Haskell function: logMerConfigLengthMisMatchError
pub fn logMerConfigLengthMisMatchError(pfs: Vec<String>, mc_arr: Vec<MerchantConfig>) {
    logger::warn!(
        "Merchant config length mismatch for payment flows: {:?} and merchant config: {:?}",
        pfs,
        mc_arr
    );
}

// // Original Haskell function: getMerchantConfigValueForPaymentFlow
pub async fn getMerchantConfigValueForPaymentFlow(
    merchant_p_id_val: MerchantPId,
    pf: PaymentFlow,
) -> Option<Value> {
    let m_mer_config = load_merchant_config_by_mpid_category_name_and_status(
        merchant_p_id_val,
        config_category_to_text(ConfigCategory::PaymentFlow),
        payment_flows_to_text(&pf),
        config_status_to_text(ConfigStatus::ENABLED),
    )
    .await;

    match m_mer_config {
        Some(mer_config) => decodeConfigValue(&mer_config),
        None => {
            logger::error!(
                "Merchant Config entry isn't present for Payment flow for merchant account id "
            );
            None
        }
    }
}

// // Original Haskell function: getMerchantConfigStatusAndvalueForPaymentFlow
pub async fn getMerchantConfigStatusAndvalueForPaymentFlow(
    merchant_p_id: MerchantPId,
    _merchant_id: MerchantPId,
    pf: PaymentFlow,
    _m_pf_mc_config: Option<MerchantConfig>,
) -> (ConfigStatus, Option<Value>) {
    let m_mer_config: Option<MerchantConfig> = load_merchant_config_by_mpid_category_and_name(
        merchant_p_id,
        config_category_to_text(ConfigCategory::PaymentFlow),
        payment_flows_to_text(&pf),
    )
    .await;
    match m_mer_config {
        Some(mer_config) => {
            //decode mer_config into jason using srde_json
            let decode_response = decodeConfigValue(&mer_config);
            match mer_config.status {
                ConfigStatus::ENABLED => (ConfigStatus::ENABLED, decode_response),
                ConfigStatus::DISABLED => (ConfigStatus::DISABLED, decode_response),
            }
        }
        None => {
            logger::error!(
                "Merchant Config entry isn't present for Payment flow for merchant account id "
            );
            (ConfigStatus::DISABLED, None)
        }
    }
}

fn decodeConfigValue(mer_config: &MerchantConfig) -> Option<Value> {
    match mer_config
        .config_value
        .as_ref()
        .map(|v| serde_json::from_str(v))
    {
        Some(Ok(v)) => Some(v),
        Some(Err(e)) => {
            logger::error!(
                action = "MERCHANT_CONFIG_LEVEL_LOOKUP_FLOW",
                tag = "MERCHANT_CONFIG_LEVEL_LOOKUP_FLOW",
                "Decoding merchant_config.config_value failed with an error: {}",
                e
            );
            None
        }
        None => {
            logger::error!(
                action = "MERCHANT_CONFIG_LEVEL_LOOKUP_FLOW",
                tag = "MERCHANT_CONFIG_LEVEL_LOOKUP_FLOW",
                "merchant_config.config_value is NULL for ID: {:?}",
                mer_config.id
            );
            None
        }
    }
}

// Original Haskell function: isPaymentFlowEnabledWithHierarchyCheck
pub async fn isPaymentFlowEnabledWithHierarchyCheck(
    merchant_p_id: MerchantPId,
    m_tenant_account_id: Option<String>,
    module_name: ModuleName,
    payment_flow: PaymentFlow,
    m_iso_country_code: Option<CountryISO>,
) -> bool {
    let tenant_configs = getPaymentFlowInfoFromTenantConfig(
        m_tenant_account_id,
        module_name,
        payment_flows_to_text(&payment_flow),
        m_iso_country_code,
    )
    .await;

    if tenant_configs.is_empty() {
        return isPaymentFlowEnabledForMerchant(merchant_p_id, payment_flow).await;
    }

    let (override_config_arr, fallback_config_arr): (Vec<_>, Vec<_>) = tenant_configs
        .into_iter()
        .partition(|config| config._type == ConfigType::OVERRIDE);

    if let Some(override_tenant_config) = override_config_arr.into_iter().next() {
        return checkIfEnabledByTenant(
            &override_tenant_config.configValue,
            "FETCH_TENANT_CONFIG_WITH_OVERRIDE_DECODE_ERR",
        );
    }

    let category = config_category_to_text(ConfigCategory::PaymentFlow);

    let m_mer_config = load_merchant_config_by_mpid_category_and_name(
        merchant_p_id,
        category,
        payment_flows_to_text(&payment_flow),
    )
    .await;

    match m_mer_config {
        Some(mer_config) => match mer_config.status {
            ConfigStatus::ENABLED => true,
            ConfigStatus::DISABLED => false,
        },
        None => fallback_config_arr
            .into_iter()
            .next()
            .is_some_and(|fallback_config| {
                checkIfEnabledByTenant(
                    &fallback_config.configValue,
                    "FETCH_TENANT_CONFIG_WITH_FALLBACK_DECODE_ERR",
                )
            }),
    }
}

/// Cached variant of [`isPaymentFlowEnabledWithHierarchyCheck`] for the routing hot-path.
///
/// TTL: 60 seconds keyed on all five parameters.  Callers that require
/// guaranteed-fresh data (e.g. validation endpoints) should call the uncached
/// version directly.
pub async fn isPaymentFlowEnabledWithHierarchyCheckCached(
    merchant_p_id: MerchantPId,
    m_tenant_account_id: Option<String>,
    module_name: ModuleName,
    payment_flow: PaymentFlow,
    m_iso_country_code: Option<CountryISO>,
) -> bool {
    let cache_key = format!(
        "pf:{}:{}:{:?}:{}:{:?}",
        merchant_p_id.0,
        m_tenant_account_id.as_deref().unwrap_or(""),
        module_name,
        payment_flows_to_text(&payment_flow),
        m_iso_country_code,
    );
    if let Some(cached) = PAYMENT_FLOW_CACHE.get(&cache_key) {
        return cached;
    }
    let result = isPaymentFlowEnabledWithHierarchyCheck(
        merchant_p_id,
        m_tenant_account_id,
        module_name,
        payment_flow,
        m_iso_country_code,
    )
    .await;
    PAYMENT_FLOW_CACHE.store(cache_key, result);
    result
}

fn checkIfEnabledByTenant(config_value: &str, error_tag: &str) -> bool {
    let result: Result<TenantConfigValueType<Value>, _> = serde_json::from_str(config_value);
    match result {
        Ok(config) => config.status == TenantConfigStatus::ENABLED,
        Err(e) => {
            logger::error!(action = error_tag, tag = error_tag, "Error: {}", e);
            false
        }
    }
}

// // Original Haskell function: getPaymentFlowInfoFromTenantConfig
pub async fn getPaymentFlowInfoFromTenantConfig(
    m_tenant_account_id: Option<String>,
    module_name: ModuleName,
    payment_flow: String,
    m_iso_country_code: Option<CountryISO>,
) -> Vec<TenantConfig> {
    match m_tenant_account_id {
        None => vec![],
        Some(tenant_account_id) => match m_iso_country_code {
            None => get_arr_active_tenant_config_by_tenant_id_module_name_module_key_and_arr_type(
                tenant_account_id,
                module_name,
                payment_flow,
                vec![ConfigType::FALLBACK, ConfigType::OVERRIDE],

            ).await,
            Some(iso_country_code) => get_arr_active_tenant_config_by_tenant_id_module_name_module_key_and_arr_type_and_country(
                tenant_account_id,
                module_name,
                payment_flow,
                vec![ConfigType::FALLBACK, ConfigType::OVERRIDE],
                iso_country_code,
            ).await,
        },
    }
}

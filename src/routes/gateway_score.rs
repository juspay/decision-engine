use crate::custom_extractors::{Json, ScopedJson};
#[cfg(not(feature = "mysql"))]
use crate::types::service_configuration::MerchantConfig;
use error_stack::ResultExt;
use serde::{Deserialize, Serialize};

use crate::custom_extractors::TenantStateResolver;
use crate::decider::gatewaydecider::constants as C;
use crate::error;
use crate::logger;

#[derive(Debug, Deserialize, Serialize, crate::auth::MerchantScoped)]
pub struct ResetGatewayScoresRequest {
    /// Merchant whose gateway (SR) scores should be flushed. Accepts both the
    /// snake_case and the camelCase the dashboard sends.
    #[merchant]
    #[serde(rename = "merchant_id", alias = "merchantId")]
    pub merchant_id: String,
}

#[derive(Debug, Serialize)]
pub struct ResetGatewayScoresResponse {
    pub merchant_id: String,
    pub deleted_keys: usize,
    pub removed_overrides: usize,
}

/// Flush all SR (gateway-selection) score/queue keys for a single merchant from Redis.
///
/// Scoped to the given merchant only — the SR v2/v3 keys embed the merchant id right
/// after their prefix (`<prefix>_<merchant_id>_...`), so a `<prefix>_<merchant_id>_*`
/// glob matches every cluster (payment method, card network, etc.) for that merchant
/// and nothing belonging to anyone else. Used by the simulator's "Hard refresh" so a
/// new run starts from fresh scores without touching other merchants' data.
pub async fn reset_gateway_scores(
    TenantStateResolver(state): TenantStateResolver,
    ScopedJson { merchant, .. }: ScopedJson<ResetGatewayScoresRequest>,
) -> Result<Json<ResetGatewayScoresResponse>, error::ContainerError<error::ApiError>> {
    let merchant_id = merchant.as_str().trim().to_string();
    if merchant_id.is_empty() {
        return Err(error::ApiError::MissingRequiredField("merchant_id").into());
    }

    // Both SR v2 and SR v3 (the multi-objective path) share the
    // `<prefix>_<merchant_id>_...` layout, with `_}score` / `_}queue` suffixes.
    // The id goes into the glob unescaped, which is safe only because every creation path
    // rejects glob metacharacters with `is_valid_merchant_id`
    let patterns = [
        format!(
            "{}_{}_*",
            C::GATEWAY_SELECTION_V3_ORDER_TYPE_KEY_PREFIX,
            merchant_id
        ),
        format!(
            "{}_{}_*",
            C::GATEWAY_SELECTION_ORDER_TYPE_KEY_PREFIX,
            merchant_id
        ),
    ];

    let mut deleted_keys = 0usize;
    for pattern in &patterns {
        deleted_keys += state
            .redis_conn
            .delete_keys_by_pattern(pattern)
            .await
            .change_context(error::ApiError::UnknownError)?;
    }

    // Also drop auto-calibrated sub-level overrides so the next run starts from a clean config;
    // human-authored overrides (no `source: autopilot` marker) are preserved.
    let removed_overrides = clear_autopilot_sublevel_overrides(&merchant_id).await;

    logger::info!(
        action = "RESET_GATEWAY_SCORES",
        tag = "RESET_GATEWAY_SCORES",
        "Flushed {} SR score keys and {} auto sub-level overrides for merchant {}",
        deleted_keys,
        removed_overrides,
        merchant_id
    );

    Ok(Json(ResetGatewayScoresResponse {
        merchant_id,
        deleted_keys,
        removed_overrides,
    }))
}

/// Remove auto-calibrated (`source: autopilot`) sub-level overrides from the merchant's SR config,
/// preserving human-authored entries. Best-effort: returns the count removed (0 on any miss/error).
async fn clear_autopilot_sublevel_overrides(merchant_id: &str) -> usize {
    fn is_autopilot(e: &serde_json::Value) -> bool {
        e.get("source").and_then(|v| v.as_str())
            == Some(crate::sr_auto_calibration::AUTOPILOT_SOURCE)
    }

    #[cfg(feature = "mysql")]
    {
        let routings =
            crate::types::routings_config::load_routings_config_by_merchant_id(merchant_id).await;
        let mut rj = match routings.and_then(|r| serde_json::to_value(&r).ok()) {
            Some(v) => v,
            None => return 0,
        };
        let mut total = 0usize;
        if let Some(pmts) = rj
            .pointer_mut("/strategies/srV3/paymentMethodTypes")
            .and_then(|v| v.as_object_mut())
        {
            for pmt_val in pmts.values_mut() {
                let arr = match pmt_val.get("subLevelInputConfig").and_then(|v| v.as_array()) {
                    Some(a) if a.iter().any(is_autopilot) => a.clone(),
                    _ => continue,
                };
                let before = arr.len();
                let kept: Vec<_> = arr.into_iter().filter(|e| !is_autopilot(e)).collect();
                total += before - kept.len();
                pmt_val["subLevelInputConfig"] = serde_json::Value::Array(kept);
            }
        }
        if total == 0 {
            return 0;
        }
        match crate::types::routings_config::update_routings_config_value(
            merchant_id,
            &rj.to_string(),
        )
        .await
        {
            Ok(()) => total,
            Err(_) => 0,
        }
    }
    #[cfg(not(feature = "mysql"))]
    {
        use crate::types::service_configuration::{find_config_by_name, update_config};

        let name = crate::types::service_configuration::SrV3Input::name(merchant_id);
        let value = match find_config_by_name(name.clone()).await {
            Ok(Some(cfg)) => cfg.value,
            _ => None,
        };
        let Some(value) = value else { return 0 };
        let Ok(mut cfg) = serde_json::from_str::<serde_json::Value>(&value) else {
            return 0;
        };
        let arr = match cfg.get("subLevelInputConfig").and_then(|v| v.as_array()) {
            Some(a) if a.iter().any(is_autopilot) => a.clone(),
            _ => return 0,
        };
        let before = arr.len();
        let kept: Vec<_> = arr.into_iter().filter(|e| !is_autopilot(e)).collect();
        let removed = before - kept.len();
        cfg["subLevelInputConfig"] = serde_json::Value::Array(kept);
        if update_config(name, Some(cfg.to_string())).await.is_err() {
            return 0;
        }
        removed
    }
}

// These requests name no payment.
crate::impl_api_event_payload!(ResetGatewayScoresRequest);

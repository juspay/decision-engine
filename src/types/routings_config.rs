use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Unified routings configuration, mirroring the Haskell `RoutingsConfig` from euler-db.
/// Stored in the `merchant_config` table under `config_category = "GENERAL_CONFIG"`,
/// `config_name = "ROUTINGS"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingsConfig {
    #[serde(default)]
    pub sr_based_routing_enabled: bool,
    pub strategies: Strategies,
    #[serde(default)]
    pub autopilot: Option<AutopilotRoutingsConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Strategies {
    #[serde(default)]
    pub priority_logic: StrategyBlock,
    pub sr_v3: SrV3StrategyBlock,
    #[serde(default)]
    pub cost_aware: CostAwareStrategyBlock,
    #[serde(default)]
    pub commitment_based: CommitmentBasedStrategyBlock,
}

// ── Priority Logic ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyBlock {
    #[serde(default)]
    pub payment_method_types: HashMap<String, PmtRollout>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmtRollout {
    pub rollout: i32,
}

// ── SR V3 ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SrV3StrategyBlock {
    pub volume_distribution_enabled: Option<bool>,
    pub producer_flow_cutover_enabled: Option<bool>,
    pub producer_isolation_enabled: Option<bool>,
    pub payment_method_types: HashMap<String, SrV3PmtConfig>,
    #[serde(default)]
    pub routing_dimensions: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SrV3PmtConfig {
    pub rollout: i32,
    pub enabled: bool,
    pub explore_and_exploit_enabled: Option<bool>,
    pub input_config: Option<SrV3InputConfigBlock>,
    #[serde(default)]
    pub sub_level_input_config: Option<Vec<SrV3SubLevelConfigEntry>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SrV3InputConfigBlock {
    pub latency_threshold: Option<i32>,
    pub bucket_size: Option<i32>,
    pub hedging_percent: Option<f64>,
    pub volume_threshold: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SrV3SubLevelConfigEntry {
    #[serde(default)]
    pub payment_method_type: Option<String>,
    #[serde(default)]
    pub card_network: Option<String>,
    #[serde(default)]
    pub card_is_in: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub auth_type: Option<String>,
    #[serde(default)]
    pub latency_threshold: Option<i32>,
    #[serde(default)]
    pub bucket_size: Option<i32>,
    #[serde(default)]
    pub hedging_percent: Option<f64>,
    #[serde(default)]
    pub source: Option<String>,
}

// ── Cost-Aware Routing ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostAwareStrategyBlock {
    #[serde(default)]
    pub payment_method_types: HashMap<String, CostAwarePmtConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostAwarePmtConfig {
    pub rollout: i32,
    pub enabled: bool,
}

// ── Commitment-Based Routing ────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentBasedStrategyBlock {
    #[serde(default)]
    pub exploit_explore_cutoff: Option<f64>,
    #[serde(default)]
    pub sr_tolerance_pp: Option<f64>,
    #[serde(default)]
    pub payment_method_types: HashMap<String, CommitmentBasedPmtConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentBasedPmtConfig {
    pub rollout: i32,
    pub enabled: bool,
}

// ── Autopilot ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutopilotRoutingsConfig {
    pub enabled: bool,
    #[serde(default)]
    pub min_bucket_size: Option<i32>,
    #[serde(default)]
    pub max_bucket_size: Option<i32>,
    #[serde(default)]
    pub max_hedging_percent: Option<f64>,
    #[serde(default)]
    pub reaction_horizon_secs: Option<u64>,
    #[serde(default)]
    pub lookback_secs: Option<u64>,
    #[serde(default)]
    pub min_volume: Option<i64>,
}

impl AutopilotRoutingsConfig {
    pub fn to_autopilot_config(&self) -> crate::types::service_configuration::AutopilotConfig {
        crate::types::service_configuration::AutopilotConfig {
            enabled: self.enabled,
            min_bucket_size: self.min_bucket_size,
            max_bucket_size: self.max_bucket_size,
            max_hedging_percent: self.max_hedging_percent,
            reaction_horizon_secs: self.reaction_horizon_secs,
            lookback_secs: self.lookback_secs,
            min_volume: self.min_volume,
        }
    }
}

// ── Reader ──────────────────────────────────────────────────────────────────

use crate::types::merchant::id::MerchantPId;
use crate::types::merchant_config::merchant_config::load_merchant_config_by_mpid_category_and_name;

const CONFIG_CATEGORY: &str = "GENERAL_CONFIG";
const CONFIG_NAME: &str = "ROUTINGS";

/// Load the merchant's unified routings config from the `merchant_config` table.
/// `merchant_account_id` is the numeric internal ID (the `merchant_config.merchant_account_id`
/// column), not the string merchant identifier.
/// Returns `None` when the row is absent or the JSON does not parse.
pub async fn load_routings_config(merchant_account_id: i64) -> Option<RoutingsConfig> {
    let mc = load_merchant_config_by_mpid_category_and_name(
        MerchantPId(merchant_account_id),
        CONFIG_CATEGORY.to_string(),
        CONFIG_NAME.to_string(),
    )
    .await?;
    let value = mc.config_value?;
    match serde_json::from_str::<RoutingsConfig>(&value) {
        Ok(cfg) => Some(cfg),
        Err(e) => {
            crate::logger::error!(
                tag = "routings_config",
                "Failed to parse ROUTINGS config for merchant {}: {}",
                merchant_account_id,
                e
            );
            None
        }
    }
}

/// Load all ROUTINGS rows from `merchant_config` and return those with autopilot enabled,
/// as `(merchant_id_string, AutopilotConfig)` pairs ready for the calibration loop.
pub async fn enrolled_autopilot_merchants(
) -> Vec<(String, crate::types::service_configuration::AutopilotConfig)> {
    use crate::generics::Repository;
    use crate::storage::backend::schema::merchant_config::dsl;
    use crate::storage::types::MerchantConfig as DBMerchantConfig;

    let app_state = crate::app::get_tenant_app_state().await;
    let rows = match DBMerchantConfig::find_all(
        &app_state.db,
        dsl::config_category
            .eq(CONFIG_CATEGORY)
            .and(dsl::config_name.eq(CONFIG_NAME)),
    )
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            crate::logger::warn!(
                tag = "routings_config",
                "Failed to load ROUTINGS rows for autopilot enrollment: {:?}",
                e
            );
            return Vec::new();
        }
    };

    use crate::storage::backend::schema::merchant_account::dsl as ma_dsl;
    use crate::storage::types::MerchantAccount as DBMerchantAccount;
    use diesel::{BoolExpressionMethods, ExpressionMethods};

    let mut result = Vec::new();
    for db_row in rows {
        let Some(cfg) = db_row
            .config_value
            .as_deref()
            .and_then(|v| serde_json::from_str::<RoutingsConfig>(v).ok())
        else {
            continue;
        };
        let Some(ap) = cfg.autopilot.filter(|a| a.enabled) else {
            continue;
        };
        let merchant_id = match DBMerchantAccount::find_optional(
            &app_state.db,
            ma_dsl::id.eq(db_row.merchant_account_id),
        )
        .await
        {
            Ok(Some(ma)) => match ma.merchant_id {
                Some(mid) => mid,
                None => continue,
            },
            _ => continue,
        };
        result.push((merchant_id, ap.to_autopilot_config()));
    }
    result
}

/// Extract the SR V3 input config for a specific payment method type from ROUTINGS.
/// Returns the flat (bucketSize, hedgingPercent, latencyThreshold) for use in
/// the scoring pipeline, matching the shape DE's existing resolution expects.
pub fn resolve_sr_config(
    routings: &RoutingsConfig,
    payment_method_type: &str,
) -> Option<SrV3InputConfigBlock> {
    let pmt_upper = payment_method_type.to_ascii_uppercase();
    let pmt_config = routings
        .strategies
        .sr_v3
        .payment_method_types
        .get(&pmt_upper)?;
    if !pmt_config.enabled {
        return None;
    }
    pmt_config.input_config.clone()
}

/// Check if explore-and-exploit is enabled for a PMT in ROUTINGS.
/// Returns false when the PMT itself is disabled, even if `exploreAndExploitEnabled` is true.
pub fn is_explore_exploit_enabled(routings: &RoutingsConfig, payment_method_type: &str) -> bool {
    if !routings.sr_based_routing_enabled {
        return false;
    }
    let pmt_upper = payment_method_type.to_ascii_uppercase();
    routings
        .strategies
        .sr_v3
        .payment_method_types
        .get(&pmt_upper)
        .filter(|c| c.enabled)
        .and_then(|c| c.explore_and_exploit_enabled)
        .unwrap_or(false)
}

/// Check if volume distribution is enabled globally in ROUTINGS.
pub fn is_volume_distribution_enabled(routings: &RoutingsConfig) -> bool {
    routings
        .strategies
        .sr_v3
        .volume_distribution_enabled
        .unwrap_or(false)
}

/// Check if producer isolation is enabled globally in ROUTINGS.
pub fn is_producer_isolation_enabled(routings: &RoutingsConfig) -> bool {
    routings
        .strategies
        .sr_v3
        .producer_isolation_enabled
        .unwrap_or(false)
}

/// SR routing dimensions configured in ROUTINGS for this merchant.
pub fn routing_dimensions(routings: &RoutingsConfig) -> Vec<String> {
    routings
        .strategies
        .sr_v3
        .routing_dimensions
        .clone()
        .unwrap_or_default()
}

/// Extract commitment-based routing config from ROUTINGS.
pub fn resolve_cbr_config(routings: &RoutingsConfig) -> (Option<f64>, Option<f64>) {
    let cb = &routings.strategies.commitment_based;
    (cb.exploit_explore_cutoff, cb.sr_tolerance_pp)
}

/// Load ROUTINGS config by string merchant ID (looks up the merchant account to resolve the
/// numeric `merchant_account_id`). Convenience wrapper for call sites that only have the
/// string merchant identifier (e.g. the feedback path).
pub async fn load_routings_config_by_merchant_id(merchant_id: &str) -> Option<RoutingsConfig> {
    let ma = crate::types::merchant::merchant_account::load_merchant_by_merchant_id(
        merchant_id.to_string(),
    )
    .await?;
    load_routings_config(ma.id.0).await
}

/// Update the ROUTINGS `config_value` JSON in `merchant_config` for a given merchant.
/// Looks up the merchant's numeric ID, then overwrites the existing row's `config_value`.
/// Returns `Err` when the merchant or the ROUTINGS row cannot be found.
pub async fn update_routings_config_value(
    merchant_id: &str,
    new_value: &str,
) -> Result<(), String> {
    use crate::generics::Repository;
    use crate::storage::backend::schema::merchant_config::dsl;
    use crate::storage::types::{MerchantConfig as DBMerchantConfig, MerchantConfigUpdate};
    use diesel::{BoolExpressionMethods, ExpressionMethods};

    let ma = crate::types::merchant::merchant_account::load_merchant_by_merchant_id(
        merchant_id.to_string(),
    )
    .await
    .ok_or_else(|| format!("merchant not found: {merchant_id}"))?;

    let app_state = crate::app::get_tenant_app_state().await;
    let now = time::OffsetDateTime::now_utc();
    let now_pdt = time::PrimitiveDateTime::new(now.date(), now.time());

    let updated = DBMerchantConfig::update_where(
        &app_state.db,
        dsl::merchant_account_id
            .eq(ma.id.0)
            .and(dsl::config_category.eq(CONFIG_CATEGORY))
            .and(dsl::config_name.eq(CONFIG_NAME)),
        MerchantConfigUpdate {
            config_value: Some(new_value.to_string()),
            last_updated: now_pdt,
        },
    )
    .await
    .map_err(|e| format!("merchant_config update failed: {e:?}"))?;

    if updated == 0 {
        return Err(format!(
            "no ROUTINGS row found for merchant {merchant_id} (ma_id={})",
            ma.id.0
        ));
    }
    Ok(())
}

/// Convert ROUTINGS config into the existing `SrV3InputConfig` type used by the scoring
/// pipeline. Each enabled PMT in ROUTINGS becomes a sub-level entry keyed by `paymentMethod`
/// (the category: CARD, UPI) with `paymentMethodType` left unset. Top-level defaults are
/// intentionally `None` so unconfigured methods fall through to `SR_V3_INPUT_CONFIG_DEFAULT`.
pub fn to_sr_v3_input_config(
    routings: &RoutingsConfig,
) -> crate::decider::gatewaydecider::types::SrV3InputConfig {
    use crate::decider::gatewaydecider::types::{SrV3InputConfig, SrV3SubLevelInputConfig};

    if !routings.sr_based_routing_enabled {
        return SrV3InputConfig {
            defaultLatencyThreshold: None,
            defaultBucketSize: None,
            defaultHedgingPercent: None,
            defaultLowerResetFactor: None,
            defaultUpperResetFactor: None,
            defaultGatewayExtraScore: None,
            subLevelInputConfig: None,
        };
    }

    let mut sub_levels = Vec::new();

    for (pmt, pmt_cfg) in &routings.strategies.sr_v3.payment_method_types {
        if !pmt_cfg.enabled {
            continue;
        }
        let pmt_upper = pmt.to_ascii_uppercase();
        if let Some(ref input) = pmt_cfg.input_config {
            sub_levels.push(SrV3SubLevelInputConfig {
                paymentMethod: Some(pmt_upper.clone()),
                paymentMethodType: None,
                cardNetwork: None,
                cardIsIn: None,
                currency: None,
                country: None,
                authType: None,
                latencyThreshold: input.latency_threshold.map(|v| v as f64),
                bucketSize: input.bucket_size,
                hedgingPercent: input.hedging_percent,
                lowerResetFactor: None,
                upperResetFactor: None,
                gatewayExtraScore: None,
                source: None,
            });
        }
        if let Some(ref entries) = pmt_cfg.sub_level_input_config {
            for entry in entries {
                sub_levels.push(SrV3SubLevelInputConfig {
                    paymentMethod: Some(pmt_upper.clone()),
                    paymentMethodType: entry.payment_method_type.clone(),
                    cardNetwork: entry.card_network.clone(),
                    cardIsIn: entry.card_is_in.clone(),
                    currency: entry.currency.clone(),
                    country: entry.country.clone(),
                    authType: entry.auth_type.clone(),
                    latencyThreshold: entry.latency_threshold.map(|v| v as f64),
                    bucketSize: entry.bucket_size,
                    hedgingPercent: entry.hedging_percent,
                    lowerResetFactor: None,
                    upperResetFactor: None,
                    gatewayExtraScore: None,
                    source: entry.source.clone(),
                });
            }
        }
    }

    SrV3InputConfig {
        defaultLatencyThreshold: None,
        defaultBucketSize: None,
        defaultHedgingPercent: None,
        defaultLowerResetFactor: None,
        defaultUpperResetFactor: None,
        defaultGatewayExtraScore: None,
        subLevelInputConfig: if sub_levels.is_empty() {
            None
        } else {
            Some(sub_levels)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config() -> RoutingsConfig {
        serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": {
                        "paymentMethodTypes": {
                            "CARD": { "rollout": 20 },
                            "UPI": { "rollout": 15 }
                        }
                    },
                    "srV3": {
                        "volumeDistributionEnabled": false,
                        "producerFlowCutoverEnabled": true,
                        "producerIsolationEnabled": false,
                        "paymentMethodTypes": {
                            "CARD": {
                                "rollout": 40,
                                "enabled": true,
                                "exploreAndExploitEnabled": true,
                                "inputConfig": {
                                    "latencyThreshold": 500,
                                    "bucketSize": 100,
                                    "hedgingPercent": 10.5,
                                    "volumeThreshold": 1000
                                }
                            },
                            "UPI": {
                                "rollout": 45,
                                "enabled": true,
                                "exploreAndExploitEnabled": false,
                                "inputConfig": {
                                    "latencyThreshold": 300,
                                    "bucketSize": 50,
                                    "hedgingPercent": 5.0,
                                    "volumeThreshold": 500
                                }
                            }
                        }
                    },
                    "costAware": {
                        "paymentMethodTypes": {
                            "CARD": { "rollout": 25, "enabled": true },
                            "UPI": { "rollout": 20, "enabled": true }
                        }
                    },
                    "commitmentBased": {
                        "exploitExploreCutoff": 0.7,
                        "srTolerancePp": 2.5,
                        "paymentMethodTypes": {
                            "CARD": { "rollout": 15, "enabled": true },
                            "UPI": { "rollout": 20, "enabled": true }
                        }
                    }
                },
                "autopilot": {
                    "enabled": true,
                    "minBucketSize": 100,
                    "maxBucketSize": 2000,
                    "maxHedgingPercent": 30.0,
                    "reactionHorizonSecs": 3600,
                    "lookbackSecs": 3600,
                    "minVolume": 100
                }
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn parses_canonical_config() {
        let cfg = sample_config();
        assert!(cfg.sr_based_routing_enabled);
        assert_eq!(
            cfg.strategies.priority_logic.payment_method_types["CARD"].rollout,
            20
        );
        assert_eq!(
            cfg.strategies.sr_v3.payment_method_types["CARD"].rollout,
            40
        );
        assert_eq!(
            cfg.strategies.cost_aware.payment_method_types["UPI"].rollout,
            20
        );
    }

    #[test]
    fn resolves_sr_config_for_pmt() {
        let cfg = sample_config();
        let card = resolve_sr_config(&cfg, "CARD").unwrap();
        assert_eq!(card.bucket_size, Some(100));
        assert_eq!(card.hedging_percent, Some(10.5));
        assert_eq!(card.latency_threshold, Some(500));
        assert_eq!(card.volume_threshold, Some(1000));

        let upi = resolve_sr_config(&cfg, "upi").unwrap();
        assert_eq!(upi.bucket_size, Some(50));
    }

    #[test]
    fn explore_exploit_flags() {
        let cfg = sample_config();
        assert!(is_explore_exploit_enabled(&cfg, "CARD"));
        assert!(!is_explore_exploit_enabled(&cfg, "UPI"));
    }

    #[test]
    fn cbr_config_extracted() {
        let cfg = sample_config();
        let (cutoff, tolerance) = resolve_cbr_config(&cfg);
        assert_eq!(cutoff, Some(0.7));
        assert_eq!(tolerance, Some(2.5));
    }

    #[test]
    fn to_sr_v3_input_config_converts_all_fields() {
        let cfg = sample_config();
        let sr_cfg = to_sr_v3_input_config(&cfg);

        // Defaults are intentionally None so unconfigured PMTs fall through
        assert!(sr_cfg.defaultBucketSize.is_none());
        assert!(sr_cfg.defaultHedgingPercent.is_none());
        assert!(sr_cfg.defaultLatencyThreshold.is_none());

        // Sub-levels: one per enabled PMT, keyed by paymentMethod (category)
        let subs = sr_cfg.subLevelInputConfig.as_ref().unwrap();
        assert_eq!(subs.len(), 2);

        // CARD: verify every field
        let card = subs
            .iter()
            .find(|s| s.paymentMethod.as_deref() == Some("CARD"))
            .unwrap();
        assert_eq!(card.bucketSize, Some(100));
        assert_eq!(card.hedgingPercent, Some(10.5));
        assert_eq!(card.latencyThreshold, Some(500.0));
        assert!(card.paymentMethodType.is_none());
        assert!(card.cardNetwork.is_none());
        assert!(card.currency.is_none());
        assert!(card.country.is_none());
        assert!(card.authType.is_none());
        assert!(card.lowerResetFactor.is_none());
        assert!(card.upperResetFactor.is_none());
        assert!(card.gatewayExtraScore.is_none());
        assert!(card.source.is_none());

        // UPI: verify every field
        let upi = subs
            .iter()
            .find(|s| s.paymentMethod.as_deref() == Some("UPI"))
            .unwrap();
        assert_eq!(upi.bucketSize, Some(50));
        assert_eq!(upi.hedgingPercent, Some(5.0));
        assert_eq!(upi.latencyThreshold, Some(300.0));

        // Fields that are NOT in ROUTINGS should be None on the top-level
        assert!(sr_cfg.defaultLowerResetFactor.is_none());
        assert!(sr_cfg.defaultUpperResetFactor.is_none());
        assert!(sr_cfg.defaultGatewayExtraScore.is_none());
    }

    #[test]
    fn to_sr_v3_input_config_works_with_get_sr_v3_bucket_size() {
        use crate::decider::gatewaydecider::types::SrRoutingDimensions;
        use crate::decider::gatewaydecider::utils::get_sr_v3_bucket_size;

        let cfg = sample_config();
        let sr_cfg = to_sr_v3_input_config(&cfg);

        let dims = SrRoutingDimensions {
            card_network: None,
            card_isin: None,
            currency: None,
            country: None,
            auth_type: None,
        };

        // CARD PMT → bucket_size 100
        let card_bucket = get_sr_v3_bucket_size(Some(sr_cfg.clone()), "CARD", "", &dims, true);
        assert_eq!(card_bucket, Some(100));

        // UPI PMT → bucket_size 50
        let upi_bucket = get_sr_v3_bucket_size(Some(sr_cfg.clone()), "UPI", "", &dims, true);
        assert_eq!(upi_bucket, Some(50));

        // Unknown PMT → None (no defaults; caller chain falls to SR_V3_DEFAULT_INPUT_CONFIG)
        let other_bucket = get_sr_v3_bucket_size(Some(sr_cfg), "WALLET", "", &dims, true);
        assert!(other_bucket.is_none());
    }

    #[test]
    fn to_sr_v3_input_config_works_with_get_sr_v3_hedging_percent() {
        use crate::decider::gatewaydecider::types::SrRoutingDimensions;
        use crate::decider::gatewaydecider::utils::get_sr_v3_hedging_percent;

        let cfg = sample_config();
        let sr_cfg = to_sr_v3_input_config(&cfg);

        let dims = SrRoutingDimensions {
            card_network: None,
            card_isin: None,
            currency: None,
            country: None,
            auth_type: None,
        };

        // CARD PMT → hedging 10.5
        let card_hedge = get_sr_v3_hedging_percent(Some(sr_cfg.clone()), "CARD", "", &dims, true);
        assert_eq!(card_hedge, Some(10.5));

        // UPI PMT → hedging 5.0
        let upi_hedge = get_sr_v3_hedging_percent(Some(sr_cfg.clone()), "UPI", "", &dims, true);
        assert_eq!(upi_hedge, Some(5.0));

        // Unknown PMT → None (no defaults; caller chain falls to SR_V3_DEFAULT_INPUT_CONFIG)
        let other_hedge = get_sr_v3_hedging_percent(Some(sr_cfg), "WALLET", "", &dims, true);
        assert!(other_hedge.is_none());
    }

    #[test]
    fn to_sr_v3_input_config_disabled_pmt_excluded() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": { "CARD": { "rollout": 50 } } },
                    "srV3": {
                        "paymentMethodTypes": {
                            "CARD": {
                                "rollout": 30,
                                "enabled": false,
                                "inputConfig": { "bucketSize": 100, "hedgingPercent": 10.0 }
                            },
                            "UPI": {
                                "rollout": 50,
                                "enabled": true,
                                "inputConfig": { "bucketSize": 200, "hedgingPercent": 15.0 }
                            }
                        }
                    },
                    "costAware": { "paymentMethodTypes": { "CARD": { "rollout": 10, "enabled": true } } },
                    "commitmentBased": { "paymentMethodTypes": { "CARD": { "rollout": 10, "enabled": true } } }
                }
            }"#,
        ).unwrap();

        let sr_cfg = to_sr_v3_input_config(&cfg);
        let subs = sr_cfg.subLevelInputConfig.unwrap();
        // Only UPI should be present (CARD is disabled)
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].paymentMethod.as_deref(), Some("UPI"));
        assert_eq!(subs[0].bucketSize, Some(200));
        assert!(sr_cfg.defaultBucketSize.is_none());
    }

    #[test]
    fn to_sr_v3_input_config_sr_routing_disabled_returns_empty() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": false,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": { "CARD": { "rollout": 50 } } },
                    "srV3": {
                        "paymentMethodTypes": {
                            "CARD": {
                                "rollout": 50,
                                "enabled": true,
                                "inputConfig": { "bucketSize": 100, "hedgingPercent": 10.0 }
                            }
                        }
                    },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                }
            }"#,
        )
        .unwrap();

        let sr_cfg = to_sr_v3_input_config(&cfg);
        assert!(sr_cfg.subLevelInputConfig.is_none());
        assert!(sr_cfg.defaultBucketSize.is_none());
        assert!(!is_explore_exploit_enabled(&cfg, "CARD"));
    }

    #[test]
    fn to_sr_v3_input_config_no_input_config() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": { "CARD": { "rollout": 50 } } },
                    "srV3": {
                        "paymentMethodTypes": {
                            "CARD": {
                                "rollout": 50,
                                "enabled": true
                            }
                        }
                    },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                }
            }"#,
        )
        .unwrap();

        let sr_cfg = to_sr_v3_input_config(&cfg);
        // PMT is enabled but has no input_config → no sub-levels
        assert!(sr_cfg.subLevelInputConfig.is_none());
        assert!(sr_cfg.defaultBucketSize.is_none());
        assert!(sr_cfg.defaultHedgingPercent.is_none());
    }

    #[test]
    fn to_sr_v3_input_config_partial_fields() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": {} },
                    "srV3": {
                        "paymentMethodTypes": {
                            "CARD": {
                                "rollout": 100,
                                "enabled": true,
                                "inputConfig": {
                                    "bucketSize": 150
                                }
                            }
                        }
                    },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                }
            }"#,
        )
        .unwrap();

        let sr_cfg = to_sr_v3_input_config(&cfg);
        let subs = sr_cfg.subLevelInputConfig.unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].bucketSize, Some(150));
        // hedgingPercent and latencyThreshold not in JSON → None
        assert!(subs[0].hedgingPercent.is_none());
        assert!(subs[0].latencyThreshold.is_none());
        assert!(sr_cfg.defaultBucketSize.is_none());
        assert!(sr_cfg.defaultHedgingPercent.is_none());
        assert!(sr_cfg.defaultLatencyThreshold.is_none());
    }

    #[test]
    fn resolve_sr_config_and_to_sr_v3_agree() {
        let cfg = sample_config();

        // resolve_sr_config returns the raw ROUTINGS block
        let card_raw = resolve_sr_config(&cfg, "CARD").unwrap();
        // to_sr_v3_input_config converts for the pipeline
        let sr_cfg = to_sr_v3_input_config(&cfg);
        let subs = sr_cfg.subLevelInputConfig.unwrap();
        let card_converted = subs
            .iter()
            .find(|s| s.paymentMethod.as_deref() == Some("CARD"))
            .unwrap();

        // Values must match
        assert_eq!(card_raw.bucket_size, card_converted.bucketSize);
        assert_eq!(card_raw.hedging_percent, card_converted.hedgingPercent);
        assert_eq!(
            card_raw.latency_threshold.map(|v| v as f64),
            card_converted.latencyThreshold
        );
    }

    #[test]
    fn to_sr_v3_input_config_includes_sub_level_entries() {
        use crate::decider::gatewaydecider::types::SrRoutingDimensions;
        use crate::decider::gatewaydecider::utils::{
            get_sr_v3_bucket_size, get_sr_v3_hedging_percent,
        };

        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": {} },
                    "srV3": {
                        "paymentMethodTypes": {
                            "CARD": {
                                "rollout": 100,
                                "enabled": true,
                                "inputConfig": { "bucketSize": 300, "hedgingPercent": 15.0 },
                                "subLevelInputConfig": [
                                    {
                                        "cardNetwork": "VISA",
                                        "currency": "INR",
                                        "bucketSize": 450,
                                        "hedgingPercent": 8.0,
                                        "source": "autopilot"
                                    },
                                    {
                                        "cardNetwork": "MASTERCARD",
                                        "currency": "INR",
                                        "bucketSize": 200,
                                        "hedgingPercent": 12.0,
                                        "source": "autopilot"
                                    }
                                ]
                            }
                        }
                    },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                }
            }"#,
        )
        .unwrap();

        let sr_cfg = to_sr_v3_input_config(&cfg);
        let subs = sr_cfg.subLevelInputConfig.as_ref().unwrap();
        // 1 PMT-level (CARD) + 2 sub-level (VISA/INR, MC/INR)
        assert_eq!(subs.len(), 3);

        // Sub-level entry has paymentMethod inherited from the PMT key
        let visa = subs
            .iter()
            .find(|s| s.cardNetwork.as_deref() == Some("VISA"))
            .unwrap();
        assert_eq!(visa.paymentMethod.as_deref(), Some("CARD"));
        assert_eq!(visa.currency.as_deref(), Some("INR"));
        assert_eq!(visa.bucketSize, Some(450));
        assert_eq!(visa.hedgingPercent, Some(8.0));
        assert_eq!(visa.source.as_deref(), Some("autopilot"));

        // Scoring picks the more specific match
        let dims_visa_inr = SrRoutingDimensions {
            card_network: Some("VISA".to_string()),
            card_isin: None,
            currency: Some("INR".to_string()),
            country: None,
            auth_type: None,
        };
        let bucket = get_sr_v3_bucket_size(Some(sr_cfg.clone()), "CARD", "", &dims_visa_inr, true);
        assert_eq!(bucket, Some(450));

        let hedge =
            get_sr_v3_hedging_percent(Some(sr_cfg.clone()), "CARD", "", &dims_visa_inr, true);
        assert_eq!(hedge, Some(8.0));

        // No matching sub-level → falls back to PMT-level entry
        let dims_empty = SrRoutingDimensions {
            card_network: None,
            card_isin: None,
            currency: None,
            country: None,
            auth_type: None,
        };
        let bucket_fallback =
            get_sr_v3_bucket_size(Some(sr_cfg.clone()), "CARD", "", &dims_empty, true);
        assert_eq!(bucket_fallback, Some(300));
    }

    #[test]
    fn sub_level_config_absent_parses_ok() {
        // Existing ROUTINGS JSON without subLevelInputConfig still parses fine
        let cfg = sample_config();
        let card = &cfg.strategies.sr_v3.payment_method_types["CARD"];
        assert!(card.sub_level_input_config.is_none());
    }

    #[test]
    fn explore_exploit_flags_from_routings() {
        let cfg = sample_config();
        // CARD has exploreAndExploitEnabled: true
        assert!(is_explore_exploit_enabled(&cfg, "CARD"));
        // UPI has exploreAndExploitEnabled: false
        assert!(!is_explore_exploit_enabled(&cfg, "UPI"));
        // Unknown PMT → false
        assert!(!is_explore_exploit_enabled(&cfg, "WALLET"));
        // Case insensitive
        assert!(is_explore_exploit_enabled(&cfg, "card"));
    }

    #[test]
    fn cbr_config_from_routings() {
        let cfg = sample_config();
        let (cutoff, tolerance) = resolve_cbr_config(&cfg);
        assert_eq!(cutoff, Some(0.7));
        assert_eq!(tolerance, Some(2.5));
    }

    #[test]
    fn volume_distribution_and_producer_isolation_flags() {
        let cfg = sample_config();
        assert!(!is_volume_distribution_enabled(&cfg));
        assert!(!is_producer_isolation_enabled(&cfg));
    }

    #[test]
    fn autopilot_config_parsed_and_converted() {
        let cfg = sample_config();
        let ap = cfg.autopilot.as_ref().unwrap();
        assert!(ap.enabled);
        assert_eq!(ap.min_bucket_size, Some(100));
        assert_eq!(ap.max_bucket_size, Some(2000));
        assert_eq!(ap.max_hedging_percent, Some(30.0));
        assert_eq!(ap.reaction_horizon_secs, Some(3600));
        assert_eq!(ap.lookback_secs, Some(3600));
        assert_eq!(ap.min_volume, Some(100));

        let de_ap = ap.to_autopilot_config();
        assert!(de_ap.enabled);
        assert_eq!(de_ap.min_bucket_size, Some(100));
        assert_eq!(de_ap.max_bucket_size, Some(2000));
        assert_eq!(de_ap.max_hedging_percent, Some(30.0));
        assert_eq!(de_ap.reaction_horizon_secs, Some(3600));
        assert_eq!(de_ap.lookback_secs, Some(3600));
        assert_eq!(de_ap.min_volume, Some(100));
    }

    #[test]
    fn autopilot_absent_is_none() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": {} },
                    "srV3": { "paymentMethodTypes": {} },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                }
            }"#,
        )
        .unwrap();
        assert!(cfg.autopilot.is_none());
    }

    #[test]
    fn autopilot_minimal_only_enabled() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": {} },
                    "srV3": { "paymentMethodTypes": {} },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                },
                "autopilot": { "enabled": true }
            }"#,
        )
        .unwrap();
        let ap = cfg.autopilot.unwrap();
        assert!(ap.enabled);
        assert!(ap.min_bucket_size.is_none());
        assert!(ap.max_bucket_size.is_none());
        assert!(ap.max_hedging_percent.is_none());

        let de_ap = ap.to_autopilot_config();
        assert!(de_ap.enabled);
        assert!(de_ap.min_bucket_size.is_none());
    }

    #[test]
    fn autopilot_converted_config_validates_ok() {
        let cfg = sample_config();
        let de_ap = cfg.autopilot.as_ref().unwrap().to_autopilot_config();
        assert!(de_ap.validate().is_ok());
    }

    #[test]
    fn autopilot_converted_config_validation_catches_bad_values() {
        let make = |json: &str| -> crate::types::service_configuration::AutopilotConfig {
            let routings: RoutingsConfig = serde_json::from_str(&format!(
                r#"{{
                    "srBasedRoutingEnabled": true,
                    "strategies": {{
                        "priorityLogic": {{ "paymentMethodTypes": {{}} }},
                        "srV3": {{ "paymentMethodTypes": {{}} }},
                        "costAware": {{ "paymentMethodTypes": {{}} }},
                        "commitmentBased": {{ "paymentMethodTypes": {{}} }}
                    }},
                    "autopilot": {json}
                }}"#
            ))
            .unwrap();
            routings.autopilot.unwrap().to_autopilot_config()
        };

        assert!(make(r#"{"enabled":true,"minVolume":0}"#)
            .validate()
            .is_err());
        assert!(make(r#"{"enabled":true,"minBucketSize":-5}"#)
            .validate()
            .is_err());
        assert!(
            make(r#"{"enabled":true,"minBucketSize":500,"maxBucketSize":200}"#)
                .validate()
                .is_err()
        );
        assert!(make(r#"{"enabled":true,"maxHedgingPercent":150}"#)
            .validate()
            .is_err());
        assert!(make(r#"{"enabled":true,"maxHedgingPercent":0}"#)
            .validate()
            .is_err());
    }

    #[test]
    fn autopilot_partial_overrides() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": {} },
                    "srV3": { "paymentMethodTypes": {} },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                },
                "autopilot": {
                    "enabled": true,
                    "maxBucketSize": 500,
                    "maxHedgingPercent": 12.5,
                    "lookbackSecs": 600
                }
            }"#,
        )
        .unwrap();
        let ap = cfg.autopilot.unwrap();
        assert!(ap.enabled);
        assert_eq!(ap.max_bucket_size, Some(500));
        assert_eq!(ap.max_hedging_percent, Some(12.5));
        assert_eq!(ap.lookback_secs, Some(600));
        assert!(ap.min_bucket_size.is_none());
        assert!(ap.reaction_horizon_secs.is_none());
        assert!(ap.min_volume.is_none());

        let de_ap = ap.to_autopilot_config();
        assert_eq!(de_ap.max_bucket_size, Some(500));
        assert_eq!(de_ap.max_hedging_percent, Some(12.5));
        assert_eq!(de_ap.lookback_secs, Some(600));
        assert!(de_ap.min_bucket_size.is_none());
        assert!(de_ap.validate().is_ok());
    }

    #[test]
    fn autopilot_round_trip_serialization() {
        let cfg = sample_config();
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: RoutingsConfig = serde_json::from_str(&json).unwrap();
        let orig = cfg.autopilot.as_ref().unwrap();
        let rt = parsed.autopilot.as_ref().unwrap();
        assert_eq!(orig.enabled, rt.enabled);
        assert_eq!(orig.min_bucket_size, rt.min_bucket_size);
        assert_eq!(orig.max_bucket_size, rt.max_bucket_size);
        assert_eq!(orig.max_hedging_percent, rt.max_hedging_percent);
        assert_eq!(orig.reaction_horizon_secs, rt.reaction_horizon_secs);
        assert_eq!(orig.lookback_secs, rt.lookback_secs);
        assert_eq!(orig.min_volume, rt.min_volume);
    }

    #[test]
    fn autopilot_disabled_converts_correctly() {
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": {} },
                    "srV3": { "paymentMethodTypes": {} },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                },
                "autopilot": { "enabled": false }
            }"#,
        )
        .unwrap();
        let de_ap = cfg.autopilot.unwrap().to_autopilot_config();
        assert!(!de_ap.enabled);
    }

    #[test]
    fn full_autopilot_routings_flow() {
        use crate::decider::gatewaydecider::types::SrRoutingDimensions;
        use crate::decider::gatewaydecider::utils::{
            get_sr_v3_bucket_size, get_sr_v3_hedging_percent,
        };

        // Simulates a merchant with:
        // - SR enabled for CARD, manual config: bucketSize 300, hedging 15%
        // - Autopilot enabled with tuning params
        // - routingDimensions: ["card_network", "currency"]
        // - Autopilot has written sub-level entries for VISA/INR and MASTERCARD/INR
        let cfg: RoutingsConfig = serde_json::from_str(
            r#"{
                "srBasedRoutingEnabled": true,
                "strategies": {
                    "priorityLogic": { "paymentMethodTypes": { "CARD": { "rollout": 20 } } },
                    "srV3": {
                        "routingDimensions": ["card_network", "currency"],
                        "paymentMethodTypes": {
                            "CARD": {
                                "rollout": 80,
                                "enabled": true,
                                "exploreAndExploitEnabled": true,
                                "inputConfig": {
                                    "bucketSize": 300,
                                    "hedgingPercent": 15.0,
                                    "latencyThreshold": 500
                                },
                                "subLevelInputConfig": [
                                    {
                                        "cardNetwork": "VISA",
                                        "currency": "INR",
                                        "bucketSize": 450,
                                        "hedgingPercent": 8.0,
                                        "source": "autopilot"
                                    },
                                    {
                                        "cardNetwork": "MASTERCARD",
                                        "currency": "INR",
                                        "bucketSize": 200,
                                        "hedgingPercent": 12.0,
                                        "source": "autopilot"
                                    }
                                ]
                            },
                            "UPI": {
                                "rollout": 80,
                                "enabled": true,
                                "inputConfig": { "bucketSize": 150, "hedgingPercent": 5.0 }
                            }
                        }
                    },
                    "costAware": { "paymentMethodTypes": {} },
                    "commitmentBased": { "paymentMethodTypes": {} }
                },
                "autopilot": {
                    "enabled": true,
                    "minBucketSize": 100,
                    "maxBucketSize": 2000,
                    "maxHedgingPercent": 30.0,
                    "reactionHorizonSecs": 3600,
                    "lookbackSecs": 3600,
                    "minVolume": 100
                }
            }"#,
        )
        .unwrap();

        // 1. Autopilot enrollment: reads from ROUTINGS autopilot block
        let ap = cfg.autopilot.as_ref().unwrap();
        assert!(ap.enabled);
        let de_ap = ap.to_autopilot_config();
        assert!(de_ap.validate().is_ok());
        assert_eq!(de_ap.min_bucket_size, Some(100));
        assert_eq!(de_ap.max_bucket_size, Some(2000));

        // 2. Routing dimensions: reads from ROUTINGS
        let dims = routing_dimensions(&cfg);
        assert_eq!(dims, vec!["card_network", "currency"]);

        // 3. Convert to SrV3InputConfig for the scoring pipeline
        let sr_cfg = to_sr_v3_input_config(&cfg);
        let subs = sr_cfg.subLevelInputConfig.as_ref().unwrap();
        // CARD PMT-level + 2 autopilot sub-levels + UPI PMT-level = 4
        assert_eq!(subs.len(), 4);

        // 4. Scoring: CARD/VISA/INR txn → picks autopilot-tuned sub-level (450, 8%)
        let dims_visa_inr = SrRoutingDimensions {
            card_network: Some("VISA".to_string()),
            card_isin: None,
            currency: Some("INR".to_string()),
            country: None,
            auth_type: None,
        };
        assert_eq!(
            get_sr_v3_bucket_size(Some(sr_cfg.clone()), "CARD", "", &dims_visa_inr, true),
            Some(450)
        );
        assert_eq!(
            get_sr_v3_hedging_percent(Some(sr_cfg.clone()), "CARD", "", &dims_visa_inr, true),
            Some(8.0)
        );

        // 5. Scoring: CARD/MASTERCARD/INR txn → picks other autopilot entry (200, 12%)
        let dims_mc_inr = SrRoutingDimensions {
            card_network: Some("MASTERCARD".to_string()),
            card_isin: None,
            currency: Some("INR".to_string()),
            country: None,
            auth_type: None,
        };
        assert_eq!(
            get_sr_v3_bucket_size(Some(sr_cfg.clone()), "CARD", "", &dims_mc_inr, true),
            Some(200)
        );
        assert_eq!(
            get_sr_v3_hedging_percent(Some(sr_cfg.clone()), "CARD", "", &dims_mc_inr, true),
            Some(12.0)
        );

        // 6. Scoring: CARD with unknown network → falls back to PMT-level (300, 15%)
        let dims_unknown = SrRoutingDimensions {
            card_network: Some("AMEX".to_string()),
            card_isin: None,
            currency: Some("USD".to_string()),
            country: None,
            auth_type: None,
        };
        assert_eq!(
            get_sr_v3_bucket_size(Some(sr_cfg.clone()), "CARD", "", &dims_unknown, true),
            Some(300)
        );
        assert_eq!(
            get_sr_v3_hedging_percent(Some(sr_cfg.clone()), "CARD", "", &dims_unknown, true),
            Some(15.0)
        );

        // 7. Scoring: UPI txn → uses UPI PMT-level config (150, 5%)
        let dims_empty = SrRoutingDimensions {
            card_network: None,
            card_isin: None,
            currency: None,
            country: None,
            auth_type: None,
        };
        assert_eq!(
            get_sr_v3_bucket_size(Some(sr_cfg.clone()), "UPI", "", &dims_empty, true),
            Some(150)
        );

        // 8. A/B manual arm: use_autopilot=false skips autopilot-sourced entries
        assert_eq!(
            get_sr_v3_bucket_size(Some(sr_cfg.clone()), "CARD", "", &dims_visa_inr, false),
            Some(300) // falls back to PMT-level (not autopilot)
        );

        // 9. Explore-exploit flag
        assert!(is_explore_exploit_enabled(&cfg, "CARD"));
        assert!(!is_explore_exploit_enabled(&cfg, "UPI"));
    }

    #[test]
    fn rollouts_sum_to_100() {
        let cfg = sample_config();
        for pmt in ["CARD", "UPI"] {
            let pl = cfg
                .strategies
                .priority_logic
                .payment_method_types
                .get(pmt)
                .map_or(0, |p| p.rollout);
            let sr = cfg
                .strategies
                .sr_v3
                .payment_method_types
                .get(pmt)
                .map_or(0, |p| p.rollout);
            let ca = cfg
                .strategies
                .cost_aware
                .payment_method_types
                .get(pmt)
                .map_or(0, |p| p.rollout);
            let cb = cfg
                .strategies
                .commitment_based
                .payment_method_types
                .get(pmt)
                .map_or(0, |p| p.rollout);
            assert_eq!(
                pl + sr + ca + cb,
                100,
                "PMT {pmt} rollouts don't sum to 100"
            );
        }
    }
}

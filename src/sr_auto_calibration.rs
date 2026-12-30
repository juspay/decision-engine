//! Runtime auto-calibration of the SRv3 bucket size and hedging %.
//!
//! A periodic background job (gated per-merchant by the `autopilot_enabled` feature
//! flag) derives both knobs purely from observed traffic — no merchant input. Volume and the
//! distinct-PSP count come from ClickHouse (off the decision hot path, zero new Redis keys);
//! the result is written back into the merchant's `SR_V3_INPUT_CONFIG_<merchant>` and applied
//! by the decider on the next decision. Bucket-size changes are non-destructive thanks to the
//! resize-in-place window (LPUSH + LTRIM), so re-tuning never wipes accumulated history.

#[cfg(not(feature = "mysql"))]
use crate::types::service_configuration::MerchantConfig;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;

use crate::analytics::events::DomainAnalyticsEvent;
use crate::analytics::flow::{AnalyticsFlowContext, AnalyticsRoute, ApiFlow, FlowType};
use crate::analytics::runtime::AnalyticsRuntime;
use crate::analytics::store::{AnalyticsReadStore, SegmentTraffic};
use crate::app::get_tenant_app_state;
use crate::config::SrAutoCalibrationConfig;
#[cfg(not(feature = "mysql"))]
use crate::euclid::types::SrDimensionConfig;
use crate::logger;
#[cfg(not(feature = "mysql"))]
use crate::types::merchant_config::types::FeatureConf;
#[cfg(not(feature = "mysql"))]
use crate::types::service_configuration::{find_config_by_name, upsert_config};
use crate::types::service_configuration::AutopilotConfig;
#[cfg(not(feature = "mysql"))]
use crate::types::service_configuration::{list_all, Autopilot};

#[cfg(not(feature = "mysql"))]
const AUTOPILOT_CONF_KEY: &str = "autopilot_enabled";
/// Default recalc cadence. 15 min tracks within-day traffic shifts while each tick still sees a
/// statistically meaningful volume delta and stays clear of analytics ingestion lag. Override
/// with `SR_AUTO_CALIBRATION_INTERVAL_SECS` (e.g. 60 for demos).
const DEFAULT_INTERVAL_SECS: u64 = 900;
/// Default trailing window the volume estimate is computed over (1 hour).
const DEFAULT_LOOKBACK_SECS: u64 = 3600;
/// Default minimum per-cluster volume before we trust the estimate (cold-start guard).
const DEFAULT_MIN_VOLUME: i64 = 100;
/// Only rewrite bucket size when it moves a full round-25 step (avoids churn).
const BUCKET_DEADBAND: i32 = 25;
/// Only rewrite hedging when it moves at least this many percentage points.
const HEDGE_DEADBAND_PCT: f64 = 1.0;
/// Provenance marker written on sub-level entries the calibrator creates/manages, so Hard
/// refresh can wipe only auto entries and the job can leave human-authored overrides alone.
pub const AUTOPILOT_SOURCE: &str = "autopilot";

// Tunable calibration bounds — defaults are production-safe; override per env in
// `[sr_auto_calibration]` (smaller bucket cap + short reaction horizon = fast demo reactions).
const DEFAULT_MIN_BUCKET: i32 = 100;
const DEFAULT_MAX_BUCKET: i32 = 2000;
const DEFAULT_MAX_HEDGING_PCT: f64 = 30.0;

/// Resolved calibration tuning, derived from config (with production defaults).
#[derive(Debug, Clone, Copy)]
struct CalibrationParams {
    min_bucket: i32,
    max_bucket: i32,
    max_hedging_pct: f64,
    /// Horizon hedging sizes window-refresh against. Shorter ⇒ more exploration ⇒ faster reaction.
    reaction_horizon_secs: f64,
    /// Trailing window (seconds) volume/dimensions are counted over in ClickHouse.
    lookback_secs: f64,
    /// Minimum per-cluster volume in the lookback before a cluster is calibrated.
    min_volume: i64,
}

/// The first positive value: the merchant's own, then `[sr_auto_calibration]`.
fn pick<T: PartialOrd + Default>(merchant: Option<T>, global: Option<T>) -> Option<T> {
    merchant
        .into_iter()
        .chain(global)
        .find(|v| *v > T::default())
}

impl CalibrationParams {
    fn resolve(global: &SrAutoCalibrationConfig, merchant: &AutopilotConfig) -> Self {
        let lookback_secs = pick(merchant.lookback_secs, global.lookback_secs)
            .unwrap_or(DEFAULT_LOOKBACK_SECS) as f64;
        let min_bucket =
            pick(merchant.min_bucket_size, global.min_bucket_size).unwrap_or(DEFAULT_MIN_BUCKET);
        Self {
            min_bucket,
            // Bounds mix merchant and global values; `clamp` panics if max ends up below min.
            max_bucket: pick(merchant.max_bucket_size, global.max_bucket_size)
                .unwrap_or(DEFAULT_MAX_BUCKET)
                .max(min_bucket),
            max_hedging_pct: pick(merchant.max_hedging_percent, global.max_hedging_percent)
                .unwrap_or(DEFAULT_MAX_HEDGING_PCT),
            reaction_horizon_secs: pick(
                merchant.reaction_horizon_secs,
                global.reaction_horizon_secs,
            )
            .map_or(lookback_secs, |v| v as f64),
            lookback_secs,
            min_volume: pick(merchant.min_volume, global.min_volume).unwrap_or(DEFAULT_MIN_VOLUME),
        }
    }
}

fn round25(x: f64) -> i32 {
    (((x / 25.0).round()) * 25.0) as i32
}

/// `B = round₂₅(5·√(V/(n−1)))`, clamped to `[min_bucket, max_bucket]`. A small `max_bucket`
/// gives a short, fast-reacting window. (Spread-reduction `1875/D²` refinement deferred.)
fn auto_bucket(volume: i64, gateways: i64, params: CalibrationParams) -> i32 {
    if gateways < 2 || volume <= 0 {
        return params.min_bucket;
    }
    let denom = (gateways - 1) as f64;
    round25(5.0 * (volume as f64 / denom).sqrt()).clamp(params.min_bucket, params.max_bucket)
}

/// Total hedging %: per-PSP share = `clamp(1%, min(refresh_share, cap))`, capped at
/// `max_hedging_pct`. `refresh_share` is what each non-top PSP needs to refresh a window of `B`
/// within the *reaction horizon* — a short horizon raises hedging so laggards recover fast.
fn auto_hedge_pct(bucket: i32, volume: i64, gateways: i64, params: CalibrationParams) -> f64 {
    if gateways < 2 || volume <= 0 {
        return 5.0;
    }
    let n_minus_1 = (gateways - 1) as f64;
    let per_pg_cap = (params.max_hedging_pct / 100.0) / n_minus_1;
    // Volume one PSP would see over the reaction horizon at its current share, scaled from the
    // lookback window. To refresh B within the horizon: share ≥ B / volume_in_horizon.
    let volume_in_horizon = (volume as f64) * (params.reaction_horizon_secs / params.lookback_secs);
    let refresh_share = if volume_in_horizon > 0.0 {
        bucket as f64 / volume_in_horizon
    } else {
        per_pg_cap
    };
    let per_pg = refresh_share.min(per_pg_cap).max(0.01);
    let total_pct = (per_pg * n_minus_1 * 100.0).min(params.max_hedging_pct);
    (total_pct * 100.0).round() / 100.0 // round to 2 dp
}

/// Spawn the recurring calibration loop. Call once at startup, after `APP_STATE` is set.
///
/// Cadence comes from `[sr_auto_calibration]` for all merchants; bounds are resolved per merchant.
pub fn spawn(runtime: Arc<AnalyticsRuntime>, config: SrAutoCalibrationConfig) {
    let interval_secs = config
        .interval_secs
        .filter(|&v| v > 0)
        .unwrap_or(DEFAULT_INTERVAL_SECS);
    let params = CalibrationParams::resolve(&config, &AutopilotConfig::default());

    tokio::spawn(async move {
        logger::info!(
            tag = "sr_auto_calibration",
            action = "start",
            "SR auto-calibration job started; interval {}s, default bucket [{}, {}], max_hedge {}%, reaction_horizon {}s",
            interval_secs,
            params.min_bucket,
            params.max_bucket,
            params.max_hedging_pct,
            params.reaction_horizon_secs
        );
        let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
        loop {
            ticker.tick().await;
            // Isolate each cycle: a panic inside `run_once` is caught here so the supervisor
            // loop keeps ticking instead of the whole job dying. Per-merchant errors are already
            // handled inside `run_once` (logged, loop continues).
            let outcome = std::panic::AssertUnwindSafe(run_once(&runtime, &config, interval_secs))
                .catch_unwind()
                .await;
            if let Err(panic) = outcome {
                let msg = panic
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_string());
                logger::error!(
                    tag = "sr_auto_calibration",
                    action = "panic",
                    "auto-calibration cycle panicked, continuing next cycle: {}",
                    msg
                );
            }
        }
    });
}

async fn run_once(
    runtime: &AnalyticsRuntime,
    global: &SrAutoCalibrationConfig,
    interval_secs: u64,
) {
    let merchants = enrolled_merchants().await;
    if merchants.is_empty() {
        return;
    }
    let store = runtime.read_store();
    // Interval bucket for the per-merchant lock key. Keying by bucket (rather than relying on
    // TTL expiry timing) means each new interval always gets a fresh key, so the lock dedupes
    // concurrent replicas *within* an interval without ever throttling the per-cycle cadence.
    let interval_bucket = crate::analytics::now_ms() / 1000 / (interval_secs.max(1) as i64);
    for (merchant_id, merchant_conf) in merchants {
        // Multi-replica safety: acquire a per-merchant, per-interval Redis SET-NX lock so only
        // one replica calibrates a given merchant per interval — avoids concurrent rewrites of
        // the same SR_V3_INPUT_CONFIG_* and duplicate `calibration_applied` events. The lock is
        // best-effort (advisory): we let it expire rather than release it, and we fail *open* on
        // a Redis error so a single replica keeps calibrating even if Redis is unavailable.
        let lock_key = format!(
            "sr_auto_calibration_lock_{}_{}",
            merchant_id, interval_bucket
        );
        let app_state = get_tenant_app_state().await;
        match app_state
            .redis_conn
            .set_key_if_not_exists(&lock_key, "1", interval_secs.saturating_mul(2) as i64)
            .await
        {
            Ok(true) => {} // acquired — this replica owns the merchant this interval.
            Ok(false) => {
                logger::debug!(
                    tag = "sr_auto_calibration",
                    action = "skip_locked",
                    "another replica is calibrating {} this interval; skipping",
                    merchant_id
                );
                continue;
            }
            Err(err) => {
                logger::warn!(
                    tag = "sr_auto_calibration",
                    action = "lock_error",
                    "lock acquisition for {} failed ({:?}); proceeding without lock",
                    merchant_id,
                    err
                );
            }
        }
        let params = CalibrationParams::resolve(global, &merchant_conf);
        let since_ms = crate::analytics::now_ms() - (params.lookback_secs as i64) * 1000;
        if let Err(reason) =
            calibrate_merchant(store.as_ref(), &merchant_id, since_ms, params).await
        {
            logger::warn!(
                tag = "sr_auto_calibration",
                action = "skip",
                "auto-calibration for {} skipped: {}",
                merchant_id,
                reason
            );
        }
    }
}

async fn enrolled_merchants() -> Vec<(String, AutopilotConfig)> {
    #[cfg(feature = "mysql")]
    {
        crate::types::routings_config::enrolled_autopilot_merchants().await
    }
    #[cfg(not(feature = "mysql"))]
    {
        match list_all::<Autopilot>().await {
            Ok(rows) => merge_enrollment(rows, merchants_for_flag(AUTOPILOT_CONF_KEY).await),
            Err(err) => {
                logger::warn!(
                    tag = "sr_auto_calibration",
                    action = "list_error",
                    "reading autopilot configs failed, skipping this cycle: {:?}",
                    err
                );
                Vec::new()
            }
        }
    }
}

#[cfg(not(feature = "mysql"))]
fn merge_enrollment(
    rows: Vec<(String, AutopilotConfig)>,
    legacy: Vec<String>,
) -> Vec<(String, AutopilotConfig)> {
    let legacy_only: Vec<_> = legacy
        .into_iter()
        .filter(|m| rows.iter().all(|(id, _)| id != m))
        .map(|m| {
            (
                m,
                AutopilotConfig {
                    enabled: true,
                    ..Default::default()
                },
            )
        })
        .collect();
    rows.into_iter()
        .filter(|(_, conf)| conf.enabled)
        .chain(legacy_only)
        .collect()
}

#[cfg(not(feature = "mysql"))]
async fn merchants_for_flag(key: &str) -> Vec<String> {
    let value = match find_config_by_name(key.to_string()).await {
        Ok(Some(cfg)) => cfg.value,
        _ => None,
    };
    let Some(value) = value else {
        return Vec::new();
    };
    match serde_json::from_str::<FeatureConf>(&value) {
        Ok(conf) => conf
            .merchants
            .unwrap_or_default()
            .into_iter()
            .map(|m| m.merchantId)
            .collect(),
        Err(_) => Vec::new(),
    }
}

async fn calibrate_merchant(
    store: &dyn AnalyticsReadStore,
    merchant_id: &str,
    since_ms: i64,
    params: CalibrationParams,
) -> Result<(), String> {
    // Group at the merchant's real cluster grain: (pmt, pm) plus whatever low-cardinality
    // dimensions it clusters on (card scheme / currency / country / auth type — BIN excluded).
    let dims = active_low_card_dims(merchant_id).await;
    let dim_refs: Vec<&str> = dims.iter().map(|s| s.as_str()).collect();
    let segments = store
        .merchant_segment_traffic(merchant_id, since_ms, &dim_refs)
        .await
        .map_err(|e| format!("clickhouse query failed: {e:?}"))?;

    // v3: calibrate every cluster with enough traffic and write each as a dimension-scoped
    // sub-level override, so the values surface under "Sub-level overrides" in Manual config and
    // the decider applies them at that granularity (defaults stay as the manual fallback).
    let qualifying: Vec<_> = segments
        .into_iter()
        .filter(|s| s.volume >= params.min_volume && s.gateway_count >= 2)
        .collect();
    if qualifying.is_empty() {
        return Err("no segment with enough volume / PSPs".into());
    }

    // ── Read existing sub-level entries ──────────────────────────────────────
    // mysql: from ROUTINGS in merchant_config (per-PMT nested arrays, flattened here).
    // postgres: from SR_V3_INPUT_CONFIG_<merchant> in service_configuration (flat array).
    #[cfg(feature = "mysql")]
    let (mut routings_json, mut entries) = {
        let rj = match crate::types::routings_config::load_routings_config_by_merchant_id(
            merchant_id,
        )
        .await
        {
            Some(r) => serde_json::to_value(&r).unwrap_or_else(|_| serde_json::json!({})),
            None => return Err("ROUTINGS config not found".into()),
        };
        let mut flat: Vec<serde_json::Value> = Vec::new();
        if let Some(pmts) = rj
            .pointer("/strategies/srV3/paymentMethodTypes")
            .and_then(|v| v.as_object())
        {
            for (pmt_key, pmt_val) in pmts {
                if let Some(arr) = pmt_val.get("subLevelInputConfig").and_then(|v| v.as_array()) {
                    for entry in arr {
                        let mut e = entry.clone();
                        e["paymentMethod"] = serde_json::json!(pmt_key.to_ascii_uppercase());
                        flat.push(e);
                    }
                }
            }
        }
        (rj, flat)
    };
    #[cfg(not(feature = "mysql"))]
    let (name, mut cfg, mut entries) = {
        let n = crate::types::service_configuration::SrV3Input::name(merchant_id);
        let existing = find_config_by_name(n.clone()).await.ok().flatten();
        let c: serde_json::Value = existing
            .and_then(|c| c.value)
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let e = c
            .get("subLevelInputConfig")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        (n, c, e)
    };

    let mut changed = 0usize;
    for seg in &qualifying {
        let new_bucket = auto_bucket(seg.volume, seg.gateway_count, params);
        let new_hedge = auto_hedge_pct(new_bucket, seg.volume, seg.gateway_count, params);

        if let Some(i) = entries.iter().position(|e| segment_entry_matches(e, seg)) {
            // Respect human-authored overrides — the calibrator only manages its own entries.
            if entries[i].get("source").and_then(|v| v.as_str()) != Some(AUTOPILOT_SOURCE) {
                continue;
            }
            let cur_bucket = entries[i].get("bucketSize").and_then(|v| v.as_i64());
            let cur_hedge = entries[i].get("hedgingPercent").and_then(|v| v.as_f64());
            let bucket_changed =
                cur_bucket.is_none_or(|c| (c as i32 - new_bucket).abs() >= BUCKET_DEADBAND);
            let hedge_changed =
                cur_hedge.is_none_or(|c| (c - new_hedge).abs() >= HEDGE_DEADBAND_PCT);
            if bucket_changed || hedge_changed {
                entries[i]["bucketSize"] = serde_json::json!(new_bucket);
                entries[i]["hedgingPercent"] = serde_json::json!(new_hedge);
                entries[i]["source"] = serde_json::json!(AUTOPILOT_SOURCE);
                changed += 1;
                let prev_bucket = cur_bucket.map(|c| c as i32);
                log_segment(
                    merchant_id,
                    seg,
                    prev_bucket,
                    new_bucket,
                    cur_hedge,
                    new_hedge,
                );
                emit_calibration_event(
                    merchant_id,
                    seg,
                    prev_bucket,
                    new_bucket,
                    cur_hedge,
                    new_hedge,
                );
            }
        } else {
            entries.push(new_segment_entry(seg, new_bucket, new_hedge));
            changed += 1;
            log_segment(merchant_id, seg, None, new_bucket, None, new_hedge);
            emit_calibration_event(merchant_id, seg, None, new_bucket, None, new_hedge);
        }
    }

    if changed == 0 {
        return Ok(()); // every segment within deadband — skip the write to avoid churn
    }

    // ── Write updated sub-level entries back ────────────────────────────────
    #[cfg(feature = "mysql")]
    {
        // Redistribute flat entries back into per-PMT arrays in ROUTINGS JSON.
        let mut per_pmt: std::collections::HashMap<String, Vec<serde_json::Value>> =
            std::collections::HashMap::new();
        for mut entry in entries {
            let pmt = entry
                .get("paymentMethod")
                .and_then(|v| v.as_str())
                .unwrap_or("UNKNOWN")
                .to_ascii_uppercase();
            // Strip paymentMethod — it's implicit from the PMT key in ROUTINGS.
            if let Some(obj) = entry.as_object_mut() {
                obj.remove("paymentMethod");
            }
            per_pmt.entry(pmt).or_default().push(entry);
        }
        if let Some(pmts) = routings_json
            .pointer_mut("/strategies/srV3/paymentMethodTypes")
            .and_then(|v| v.as_object_mut())
        {
            for (pmt_key, pmt_val) in pmts.iter_mut() {
                let key = pmt_key.to_ascii_uppercase();
                if let Some(arr) = per_pmt.remove(&key) {
                    pmt_val["subLevelInputConfig"] = serde_json::Value::Array(arr);
                }
            }
        }
        let serialized = routings_json.to_string();
        crate::types::routings_config::update_routings_config_value(merchant_id, &serialized)
            .await?;
    }
    #[cfg(not(feature = "mysql"))]
    {
        cfg["subLevelInputConfig"] = serde_json::Value::Array(entries);
        let serialized = cfg.to_string();
        upsert_config(name, Some(serialized))
            .await
            .map_err(|e| format!("config write failed: {e:?}"))?;
    }

    Ok(())
}

/// Low-cardinality dimensions the calibrator will cluster on (BIN/`card_is_in` excluded — it
/// would explode into thousands of mostly sub-threshold clusters).
#[cfg(not(feature = "mysql"))]
const LOW_CARD_DIMS: [&str; 4] = ["card_network", "currency", "country", "auth_type"];

/// The merchant's active SR dimensions used for calibration clustering.
/// Under mysql: reads `routingDimensions` from ROUTINGS (all configured dimensions).
/// Under postgres: reads from SC `SrDimensions`, filtered to the low-cardinality set.
/// Empty when the merchant has no dimension config (then clustering is just (pmt, pm)).
async fn active_low_card_dims(merchant_id: &str) -> Vec<String> {
    #[cfg(feature = "mysql")]
    {
        match crate::types::routings_config::load_routings_config_by_merchant_id(merchant_id).await
        {
            Some(routings) => crate::types::routings_config::routing_dimensions(&routings),
            None => Vec::new(),
        }
    }
    #[cfg(not(feature = "mysql"))]
    {
        let fields =
            match find_config_by_name(crate::types::service_configuration::SrDimensions::name(
                merchant_id,
            ))
            .await
            {
                Ok(Some(cfg)) => cfg
                    .value
                    .and_then(|v| serde_json::from_str::<SrDimensionConfig>(&v).ok())
                    .and_then(|c| c.paymentInfo.fields)
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
        fields
            .into_iter()
            .filter(|f| LOW_CARD_DIMS.contains(&f.as_str()))
            .collect()
    }
}

/// Build a dimension-scoped sub-level entry for a cluster, setting only the dimensions present.
fn new_segment_entry(seg: &SegmentTraffic, bucket: i32, hedge: f64) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "paymentMethodType": seg.payment_method_type,
        "paymentMethod": seg.payment_method,
        "bucketSize": bucket,
        "hedgingPercent": hedge,
        "source": AUTOPILOT_SOURCE,
    });
    if let Some(v) = &seg.card_network {
        entry["cardNetwork"] = serde_json::json!(v);
    }
    if let Some(v) = &seg.currency {
        entry["currency"] = serde_json::json!(v);
    }
    if let Some(v) = &seg.country {
        entry["country"] = serde_json::json!(v);
    }
    if let Some(v) = &seg.auth_type {
        entry["authType"] = serde_json::json!(v);
    }
    entry
}

/// True when `entry` is exactly this cluster: same (pmt, pm) and every dimension matches
/// (case-insensitive), with absent/empty == "not set". `cardIsIn` must be unset since the
/// calibrator never manages BIN-scoped entries — so it never clobbers them.
fn segment_entry_matches(entry: &serde_json::Value, seg: &SegmentTraffic) -> bool {
    dim_matches(entry, "paymentMethodType", Some(&seg.payment_method_type))
        && dim_matches(entry, "paymentMethod", Some(&seg.payment_method))
        && dim_matches(entry, "cardNetwork", seg.card_network.as_deref())
        && dim_matches(entry, "cardIsIn", None)
        && dim_matches(entry, "currency", seg.currency.as_deref())
        && dim_matches(entry, "country", seg.country.as_deref())
        && dim_matches(entry, "authType", seg.auth_type.as_deref())
}

fn dim_matches(entry: &serde_json::Value, key: &str, expected: Option<&str>) -> bool {
    let stored = entry
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    match (stored, expected) {
        (Some(s), Some(e)) => s.eq_ignore_ascii_case(e),
        (None, None) => true,
        _ => false,
    }
}

/// Surface a calibration retune in the routing-events feed (as a `calibration_applied`
/// event) so it shows up in the multi-objective simulation UI's Autopilot Actions panel.
/// Fire-and-forget: a no-op when the analytics write path is disabled, and it never blocks
/// or fails the calibration write.
fn emit_calibration_event(
    merchant_id: &str,
    seg: &SegmentTraffic,
    prev_bucket: Option<i32>,
    new_bucket: i32,
    prev_hedge: Option<f64>,
    new_hedge: f64,
) {
    DomainAnalyticsEvent {
        merchant_id: Some(merchant_id.to_string()),
        payment_method_type: Some(seg.payment_method_type.clone()),
        payment_method: Some(seg.payment_method.clone()),
        card_network: seg.card_network.clone(),
        currency: seg.currency.clone(),
        country: seg.country.clone(),
        auth_type: seg.auth_type.clone(),
        ..DomainAnalyticsEvent::autopilot_calibration(
            AnalyticsFlowContext::new(ApiFlow::DynamicRouting, FlowType::AutopilotCalibration),
            AnalyticsRoute::UpdateGatewayScore,
            new_bucket,
            prev_bucket,
            new_hedge,
            prev_hedge,
        )
    }
    .emit();
}

fn log_segment(
    merchant_id: &str,
    seg: &crate::analytics::store::SegmentTraffic,
    cur_bucket: Option<i32>,
    new_bucket: i32,
    cur_hedge: Option<f64>,
    new_hedge: f64,
) {
    logger::info!(
        tag = "sr_auto_calibration",
        action = "applied",
        "auto-calibrated {} [{}/{}] V={} n={}: bucket {:?}->{}, hedging {:?}->{:.2}%",
        merchant_id,
        seg.payment_method_type,
        seg.payment_method,
        seg.volume,
        seg.gateway_count,
        cur_bucket,
        new_bucket,
        cur_hedge,
        new_hedge
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merchant_value_beats_global_which_beats_default() {
        let global = SrAutoCalibrationConfig {
            max_bucket_size: Some(300),
            min_volume: Some(20),
            ..Default::default()
        };
        let merchant = AutopilotConfig {
            enabled: true,
            max_bucket_size: Some(500),
            lookback_secs: Some(600),
            ..Default::default()
        };
        let p = CalibrationParams::resolve(&global, &merchant);
        assert_eq!(p.max_bucket, 500);
        assert_eq!(p.min_volume, 20);
        assert_eq!(p.min_bucket, DEFAULT_MIN_BUCKET);
        assert_eq!(p.lookback_secs, 600.0);
        assert_eq!(p.reaction_horizon_secs, 600.0);

        let other = CalibrationParams::resolve(&global, &AutopilotConfig::default());
        assert_eq!(other.max_bucket, 300);
        assert_eq!(other.lookback_secs, DEFAULT_LOOKBACK_SECS as f64);

        let high_min = AutopilotConfig {
            enabled: true,
            min_bucket_size: Some(500),
            ..Default::default()
        };
        let p = CalibrationParams::resolve(&global, &high_min);
        assert_eq!((p.min_bucket, p.max_bucket), (500, 500));
        assert_eq!(auto_bucket(2500, 2, p), 500);
    }

    #[cfg(not(feature = "mysql"))]
    #[test]
    fn a_row_decides_and_legacy_flag_covers_merchants_without_one() {
        let on = AutopilotConfig {
            enabled: true,
            min_volume: Some(5),
            ..Default::default()
        };
        let off = AutopilotConfig::default();
        let rows = vec![("m_on".to_string(), on.clone()), ("m_off".to_string(), off)];
        let legacy = vec!["m_off".to_string(), "m_legacy".to_string()];
        let got = merge_enrollment(rows, legacy);
        let ids: Vec<_> = got.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(ids, ["m_on", "m_legacy"]);
        assert_eq!(got[0].1, on);
    }
}

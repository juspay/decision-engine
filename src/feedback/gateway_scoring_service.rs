// Automatically converted from Haskell to Rust
// Generated on 2025-03-23 10:24:42

use crate::redis::cache::findByNameFromRedis;
use crate::redis::feature::{is_feature_enabled, RedisCompressionConfigCombined};
use masking::PeekInterface;
// Converted imports
// use gateway_decider::constants as c::{enable_elimination_v2, gateway_scoring_data, EnableExploreAndExploitOnSrv3, SrV3InputConfig, GatewayScoreFirstDimensionSoftTtl};
// use feedback::constants as c;
// use data::text::encoding as de::encode_utf8;
// use db::storage::types::merchant_account as merchant_account;
// use types::gateway_routing_input as etgri;
// use gateway_decider::utils::decode_and_log_error;
use crate::decider::gatewaydecider::gw_scoring::get_metric_entry_data;
// use feedback::utils as euler_transforms;
// use feedback::types::*;
// use feedback::types::txn_card_info;
// use eulerhs::prelude::*;
// use eulerhs::language::get_current_date_in_millis;
// use data::text as t;
// use feedback::utils::*;
// use feedback::gateway_selection_scoring_v3::flow;
// use feedback::gateway_elimination_scoring::flow;
// use eulerhs::language as el;
// use eulerhs::types as et;
// use eulerhs::tenant_redis_layer as rc;
use crate::app::get_tenant_app_state;
use crate::decider::gatewaydecider::constants::{self as DC, SR_V3_DEFAULT_INPUT_CONFIG};
use crate::decider::gatewaydecider::types as T;
use crate::decider::gatewaydecider::types::{GatewayScoringData, StoredGatewayScoringData};
use crate::decider::gatewaydecider::types::{RoutingFlowType as RF, SrRoutingDimensions};
use crate::decider::gatewaydecider::utils::{
    self as GU, get_m_id, get_payment_method, get_sr_v3_latency_threshold,
};
use crate::feedback::gateway_selection_scoring_v3 as GSSV3;
use crate::feedback::types as FT;
use crate::feedback::utils as Fbu;
use crate::feedback::utils::GatewayScoringType as GST;
use crate::gsm::{GatewayIdentifier, Gsm};
use crate::merchant_config_util as MerchantConfig;
use crate::redis::{feature as Cutover, types::ServiceConfigKey};
use crate::types::card::txn_card_info::TxnCardInfo;
use crate::types::gateway_routing_input::GatewaySuccessRateBasedRoutingInput;
use crate::types::merchant::id as MID;
use crate::types::merchant::merchant_account as MA;
use crate::types::merchant::merchant_account::MerchantAccount;
use std::collections::HashMap;
// use utils::redis::feature as cutover::is_feature_enabled;
// use prelude::{from_integral, foldable::length, map_m, error};
// use data::foldable::{for_, foldl};
// use data::text::is_infix_of;
// use data::byte_string::lazy as bsl;
// use data::text::encoding as te;
// use control::monad::extra::maybe_m;
// use control::category;
use crate::types::merchant as ETM;
// use utils::redis as redis;
// use db::common::types::payment_flows as pf;
// use utils::config::merchant_config as merchant_config;
// use gateway_decider::utils as gu::{get_sr_v3_latency_threshold, get_payment_method};
// use gateway_decider::types::{routing_flow_type, gateway_scoring_data};
// use gateway_decider::types as update_status;
// use types::tenant_config as tenant_config;
// use prelude::float;
// use utils::config::service_configuration as sc;
// use feedback::utils::*;
// use eulerhs::language as l;
// use data::aeson as a;
// use types::merchant as etm;

use crate::redis::feature::RedisDataStruct;
use crate::{
    feedback::{
        constants as C,
        gateway_elimination_scoring::flow as GEF,
        utils::{isPennyMandateRegTxn, isRecurringTxn, GatewayScoringType},
    },
    types::txn_details::types::{TransactionLatency, TxnDetail, TxnStatus, TxnStatus as TS},
};
use fred::types::SetOptions;
use serde::{Deserialize, Serialize};

use super::constants::{
    default_sr_v3_latency_threshold_in_secs, GsmBasedScoringFilterEnabledMerchant, SrV3InputConfig,
};
use super::utils::get_time_from_txn_created_in_mills;
use crate::logger;
use crate::types::payment_instrument::PaymentMethod;
// Converted data types
// Original Haskell data type: GatewayLatencyForScoring
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct GatewayLatencyForScoring {
    #[serde(rename = "default_latency_threshold")]
    pub default_latency_threshold: f64,

    #[serde(rename = "merchant_latency_gateway_wise_input")]
    pub merchant_latency_gateway_wise_input: Option<Vec<GatewayWiseLatencyInput>>,
}

// Original Haskell data type: GatewayWiseLatencyInput
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct GatewayWiseLatencyInput {
    #[serde(rename = "gateway")]
    pub gateway: String,

    #[serde(rename = "paymentMethodType")]
    pub paymentMethodType: Option<String>,

    #[serde(rename = "paymentMethod")]
    pub paymentMethod: Option<String>,

    #[serde(rename = "latencyThreshold")]
    pub latencyThreshold: f64,
}

// Original Haskell data type: UpdateGatewayScoreRequest
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct UpdateGatewayScoreRequest {
    #[serde(rename = "command")]
    pub command: GatewayScoringType,

    #[serde(rename = "txn_detail_id")]
    pub txn_detail_id: Option<String>,

    #[serde(rename = "txn_id")]
    pub txn_id: Option<String>,

    #[serde(rename = "merchant_id")]
    pub merchant_id: Option<String>,

    #[serde(rename = "order_id")]
    pub order_id: Option<String>,

    #[serde(rename = "txn_status")]
    pub txn_status: TxnStatus,
}

// Original Haskell data type: MetricEntry
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MetricEntry {
    #[serde(rename = "n_value")]
    pub n_value: f32,

    #[serde(rename = "success_rate")]
    pub success_rate: f32,

    #[serde(rename = "sigma_factor")]
    pub sigma_factor: f32,

    #[serde(rename = "average_latency")]
    pub average_latency: f32,

    #[serde(rename = "tp99_latency")]
    pub tp99_latency: f32,

    #[serde(rename = "default_success_threshold")]
    pub default_success_threshold: f32,
}

// Original Haskell data type: SrMetrics
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct SrMetrics {
    #[serde(rename = "dimension")]
    pub dimension: String,

    #[serde(rename = "value")]
    pub value: MetricEntry,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct MerchantSrMetrics {
    #[serde(rename = "merchant_id")]
    pub merchant_id: String,

    #[serde(rename = "sr_metrics")]
    pub sr_metrics: Vec<SrMetrics>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ResetGatewayScoreRequest {
    #[serde(rename = "gateway")]
    pub gateway: String,

    #[serde(rename = "eliminationThreshold")]
    pub eliminationThreshold: f64,

    #[serde(rename = "gatewayEliminationThreshold")]
    pub gatewayEliminationThreshold: Option<f64>,

    #[serde(rename = "eliminationMaxCount")]
    pub eliminationMaxCount: i32,

    #[serde(rename = "gatewayReferenceId")]
    pub gatewayReferenceId: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ResetGatewayScoreBulkRequest {
    #[serde(rename = "txn_detail_id")]
    pub txn_detail_id: Option<String>,

    #[serde(rename = "txn_id")]
    pub txn_id: Option<String>,

    #[serde(rename = "merchant_id")]
    pub merchant_id: Option<String>,

    #[serde(rename = "order_id")]
    pub order_id: Option<String>,

    #[serde(rename = "resetGatewayScoreReqArr")]
    pub reset_gateway_score_req_arr: Vec<ResetGatewayScoreRequest>,
}

#[derive(Debug, Serialize)]
struct GatewayScoreAnalyticsDetails<'a> {
    routing_approach: String,
    gateway_scoring_type: String,
    message: &'a str,
}

fn serialize_gateway_score_analytics_details(
    routing_approach: &impl std::fmt::Debug,
    gateway_scoring_type: &impl std::fmt::Debug,
    message: &'static str,
) -> Option<String> {
    crate::analytics::serialize_details(&GatewayScoreAnalyticsDetails {
        routing_approach: format!("{routing_approach:?}"),
        gateway_scoring_type: format!("{gateway_scoring_type:?}"),
        message,
    })
}

pub fn default_gw_latency_check_in_mins() -> GatewayLatencyForScoring {
    GatewayLatencyForScoring {
        default_latency_threshold: 10.0,
        merchant_latency_gateway_wise_input: None,
    }
}

pub fn txn_success_states() -> Vec<TxnStatus> {
    vec![
        TS::Charged,
        TS::Authorized,
        TS::CODInitiated,
        TS::Voided,
        TS::VoidInitiated,
        TS::CaptureInitiated,
        TS::CaptureFailed,
        TS::VoidFailed,
        TS::AutoRefunded,
        TS::PartialCharged,
        TS::ToBeCharged,
    ]
}

/// A success after which no later outcome of the payment can be scored: authorization succeeded,
/// so the payment is not retried, and every later state (capture, void, refund) is itself a
/// success the lock drops. COD and to-be-charged are left out: they succeed before the payment
/// has been authorised.
pub fn is_final_success(txn_status: &TxnStatus) -> bool {
    is_transaction_success(txn_status.clone())
        && !matches!(txn_status, TS::CODInitiated | TS::ToBeCharged)
}

pub fn txn_failure_states() -> Vec<TxnStatus> {
    vec![
        TxnStatus::AuthenticationFailed,
        TxnStatus::AuthorizationFailed,
        TxnStatus::JuspayDeclined,
        TxnStatus::Failure,
    ]
}

pub async fn check_and_send_should_update_gateway_score(
    lock_key: String,
    lock_key_ttl: i64,
    redis_comp_config: Option<RedisCompressionConfigCombined>,
) -> bool {
    let app_state = get_tenant_app_state().await;
    let is_set_either = app_state
        .redis_conn
        .setXWithOption(
            lock_key.as_str(),
            "true",
            lock_key_ttl,
            SetOptions::NX,
            redis_comp_config,
            RedisDataStruct::STRING,
        )
        .await;

    is_set_either.unwrap_or(false)
}

pub fn is_transaction_success(txn_status: TxnStatus) -> bool {
    txn_success_states().contains(&txn_status)
}

pub fn is_transaction_failure(txn_status: TxnStatus) -> bool {
    txn_failure_states().contains(&txn_status)
}

pub fn isGwLatencyWithinConfiguredThreshold(
    txn_latency: Option<f64>,
    merchant_latency_threshold: Option<f64>,
) -> bool {
    logger::debug!(
        action = "txn_latency_within_threshold",
        tag = "txn_latency_within_threshold",
        "Latency & Threshold: {:?} {:?}",
        txn_latency,
        merchant_latency_threshold
    );
    if let Some((latency, threshold)) = txn_latency.zip(merchant_latency_threshold) {
        latency <= threshold
    } else {
        true
    }
}

pub async fn get_gateway_scoring_type(
    txn_detail: TxnDetail,
    txn_card_info: TxnCardInfo,
    flag: bool,
) -> GatewayScoringType {
    if flag {
        return GatewayScoringType::PenaliseSrv3;
    }

    let txn_status = txn_detail.status.clone();
    let merchant_id = get_m_id(txn_detail.merchantId.clone());
    if is_transaction_success(txn_status.clone()) {
        return GatewayScoringType::Reward;
    }
    if is_transaction_failure(txn_status) {
        return GatewayScoringType::PenaliseSrv3;
    }
    // A pending update changes no SR score unless the latency threshold is on and has passed.
    if !is_latency_threshold_enabled(merchant_id.clone()).await {
        return GatewayScoringType::Penalise;
    }
    let time_difference = get_time_from_txn_created_in_mills(txn_detail.clone());
    let merchant_sr_v3_input_config =
        findByNameFromRedis(SrV3InputConfig(merchant_id).get_key()).await;
    let pmt = txn_card_info.instrument.method_code();
    let pm = get_payment_method(
        pmt.to_string(),
        txn_card_info.instrument.method_type_code().into_owned(),
        txn_detail.sourceObject.unwrap_or_default(),
    );
    // Extract the new parameters from txn_card_info

    let sr_routing_dimensions = SrRoutingDimensions {
        card_network: txn_card_info.cardSwitchProvider.clone(),
        card_isin: txn_card_info.card_isin.clone(),
        currency: Some(txn_detail.currency.to_string()),
        country: txn_detail.country.as_ref().map(|c| c.to_string()),
        auth_type: txn_card_info.authType.as_ref().map(|a| a.to_string()),
    };

    let maybe_latency_threshold = get_sr_v3_latency_threshold(
        merchant_sr_v3_input_config.clone(),
        &pmt,
        &pm,
        &sr_routing_dimensions,
    );

    let time_difference_threshold = match maybe_latency_threshold {
        None => {
            let default_sr_v3_input_config =
                findByNameFromRedis(SR_V3_DEFAULT_INPUT_CONFIG.get_key()).await;
            let maybe_default_latency_threshold = get_sr_v3_latency_threshold(
                default_sr_v3_input_config,
                &pmt,
                &pm,
                &sr_routing_dimensions,
            );
            maybe_default_latency_threshold.unwrap_or(default_sr_v3_latency_threshold_in_secs())
        }
        Some(latency_threshold) => latency_threshold,
    };

    logger::debug!(
        action = "sr_v3_latency_threshold",
        tag = "sr_v3_latency_threshold",
        "Latency Threshold: {} Time Difference: {}",
        time_difference_threshold,
        time_difference
    );

    if time_difference < ((time_difference_threshold * 1000.0) as u128) {
        GatewayScoringType::Penalise
    } else {
        GatewayScoringType::PenaliseSrv3
    }
}

/// Whether the merchant's `latency-threshold` feature is on, letting latency affect its scores.
async fn is_latency_threshold_enabled(merchant_id: String) -> bool {
    is_feature_enabled(
        C::LATENCY_THRESHOLD_SCORING_FEATURE_FLAG.to_string(),
        merchant_id,
        C::kvRedis(),
    )
    .await
}

/// The score lock for one kind of update to a merchant's payment on a gateway.
pub fn update_gateway_score_lock(
    gateway_scoring_type: GatewayScoringType,
    merchant_id: &str,
    txn_uuid: &str,
    gateway: &str,
) -> String {
    let kind = match gateway_scoring_type {
        GatewayScoringType::Penalise => "PENALISE",
        GatewayScoringType::PenaliseSrv3 => "PENALISE_SRV3",
        GatewayScoringType::Reward => "REWARD",
    };
    format!("gateway_scores_lock_{kind}_{merchant_id}_{txn_uuid}_{gateway}")
}

/// Returns true when the GSM rule indicates the failure is user/issuer-originated
/// and the gateway itself is healthy, meaning the gateway should not be penalized.
///
/// Matching is done on `unified_message` (the UE-code family):
///
///   "Issue with Payment Method details" (UE_1000) – card/user error: expired card,
///     wrong CVV, insufficient funds, blocked card, FRM decline on card data.
///     The gateway processed the request correctly — penalising it would be wrong.
///
///   All other unified_messages (UE_2000 Issue with Configurations, UE_3000 Technical
///   issue with PSP, UE_4000 Issue with Integration, "Something went wrong") indicate
///   a gateway, config, or integration fault and receive full penalty.
///
/// step_up_possible == true overrides everything: the gateway is functional but the
/// transaction needs a 3-D Secure step-up.
fn is_gateway_healthy_failure(gsm_info: &crate::gsm::GsmInfo) -> bool {
    if gsm_info.step_up_possible {
        return true;
    }
    matches!(
        gsm_info.unified_message.as_deref(),
        Some("Issue with Payment Method details")
    )
}

pub fn invalid_request_error(detail: &str, e: &impl std::fmt::Display) -> T::ErrorResponse {
    T::ErrorResponse {
        status: "400".to_string(),
        error_code: "INVALID_REQUEST".to_string(),
        error_message: format!("Failed to extract {}: {}", detail, e),
        priority_logic_tag: None,
        routing_approach: None,
        filter_wise_gateways: None,
        error_info: T::UnifiedError {
            code: "INVALID_REQUEST".to_string(),
            user_message: "Invalid request data provided".to_string(),
            developer_message: format!("Error extracting {}: {}", detail, e),
        },
        priority_logic_output: None,
        is_dynamic_mga_enabled: false,
    }
}

/// What `check_and_update_gateway_score_` did with a reported outcome.
pub enum ScoreUpdate {
    /// Scored (or only locked) against the payment's scoring context.
    Scored(Box<ScoredOutcome>),
    /// The payment has no scoring context (it was never routed by the decider, or the context
    /// expired), so no score was updated.
    Skipped,
}

/// A scored outcome: the context it was scored against, and how its analytics row counts.
pub struct ScoredOutcome {
    pub context: GatewayScoringData,
    pub stamp: OutcomeStamp,
}

/// Ties an outcome's analytics row to its decision, so the transaction story counts payments
/// without joining rows per payment. Sent top-level in the row's `details`, where ClickHouse's
/// materialized view copies it into columns.
#[derive(Debug, Serialize)]
pub struct OutcomeStamp {
    /// When `/decide` ran: the bucket the payment is counted in.
    pub decided_at_ms: i64,
    /// The connector `/decide` chose; a smart retry's outcome is credited to it.
    pub decided_gateway: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sr_dimension: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    /// `success` or `failure` when this is the payment's counted outcome on this connector, else
    /// empty: the first success, or the first failure unless it already succeeded.
    pub counted_as: &'static str,
    /// A counted success after a counted failure on the same connector: the failure is undone.
    pub reverses_failure: bool,
}

/// How an outcome counts, from the score lock it took: its kind, whether it took it, and whether
/// the opposite kind's lock (same payment and connector) already existed. Counted by the lock and
/// not the status, because a forced failure and a pending update past the latency threshold take
/// the failure lock too, and a later outcome must see them as the failure they were scored as.
fn outcome_counts(
    kind: &GatewayScoringType,
    taken: bool,
    opposite_seen: bool,
) -> (&'static str, bool) {
    match kind {
        GatewayScoringType::Reward if taken => ("success", opposite_seen),
        GatewayScoringType::PenaliseSrv3 if taken && !opposite_seen => ("failure", false),
        _ => ("", false),
    }
}

/// The analytics stamp of an outcome scored against `context`, from the score lock it took.
async fn outcome_stamp(
    payload_gateway: &str,
    context: &GatewayScoringData,
    txn_detail: &TxnDetail,
    (kind, taken): (GatewayScoringType, bool),
) -> OutcomeStamp {
    let opposite = match kind {
        GatewayScoringType::Reward => Some(GatewayScoringType::PenaliseSrv3),
        GatewayScoringType::PenaliseSrv3 => Some(GatewayScoringType::Reward),
        GatewayScoringType::Penalise => None,
    };
    let opposite_seen = match opposite {
        Some(opposite) if taken => {
            let redis = &get_tenant_app_state().await.redis_conn;
            let key = score_lock_key(opposite, txn_detail);
            matches!(redis.key_exists(&key).await, Ok(true))
        }
        _ => false,
    };
    let (counted_as, reverses_failure) = outcome_counts(&kind, taken, opposite_seen);
    OutcomeStamp {
        decided_at_ms: i64::try_from(context.dateCreated.unix_timestamp_nanos() / 1_000_000)
            .unwrap_or_default(),
        decided_gateway: context
            .decidedGateway
            .clone()
            .unwrap_or_else(|| payload_gateway.to_string()),
        sr_dimension: crate::decider::gatewaydecider::utils::sr_dimension_of(context).await,
        amount: context.amount,
        counted_as,
        reverses_failure,
    }
}

/// Stops the variant or completes the experiment the guardrail named. A failure is logged and
/// retried on the experiment's next payment outcome.
async fn apply_guardrail_action(
    merchant_id: &str,
    action: crate::decider::gatewaydecider::ab_test::guardrail::GuardrailAction,
) {
    use crate::decider::gatewaydecider::ab_test::guardrail::GuardrailAction;
    use crate::euclid::handlers::routing_rules::{
        complete_payment_experiment, stop_breached_payment_experiment,
    };

    let (experiment_id, result) = match &action {
        GuardrailAction::StopVariant {
            experiment_id,
            variant_id,
        } => (
            experiment_id,
            stop_breached_payment_experiment(merchant_id, experiment_id, variant_id).await,
        ),
        GuardrailAction::Complete { experiment_id } => (
            experiment_id,
            complete_payment_experiment(merchant_id, experiment_id).await,
        ),
    };
    if let Err(error) = result {
        logger::error!(merchant_id = %merchant_id, experiment_id = %experiment_id,
            action = ?action, error = %error,
            "Failed to apply the A/B guardrail's action; the next payment outcome retries it");
    }
}

/// Scores the outcome `api_payload` reports. `context` is the payment's scoring context when the
/// caller has already read it; otherwise it is read here.
pub async fn check_and_update_gateway_score_(
    api_payload: FT::UpdateScorePayload,
    context: Option<ScoringContextRead>,
) -> Result<ScoreUpdate, T::ErrorResponse> {
    // Before any early return, because the guardrail needs only the payment's outcome and must
    // not be gated on the GSM scoring filter or on GatewayScoringData still being cached.
    let is_success = is_transaction_success(api_payload.status.clone());
    if is_success || is_transaction_failure(api_payload.status.clone()) {
        if let Some(tracked) = crate::decider::gatewaydecider::ab_test::guardrail::track(
            &api_payload.merchant_id,
            &api_payload.payment_id,
        )
        .await
        {
            for action in tracked.record_outcome(is_success).await {
                apply_guardrail_action(&api_payload.merchant_id, action).await;
            }
        }
    }

    // GSM-based scoring filter: skip penalization for failures where the gateway
    // is healthy (user/issuer-originated errors). Gated per merchant so it can be
    // rolled back instantly without a deploy.
    let mut gateway_not_at_fault = false;
    if let Some(error_info) = api_payload.error_info.as_ref() {
        let gsm_filter_enabled = is_feature_enabled(
            GsmBasedScoringFilterEnabledMerchant.get_key(),
            api_payload.merchant_id.clone(),
            C::kvRedis(),
        )
        .await;
        logger::debug!(
            action = "GSM_SCORING_FILTER_CHECK",
            tag = "GSM_SCORING_FILTER_CHECK",
            "GSM scoring filter: enabled={} merchant={} gateway={} flow={} sub_flow={} \
             error_code={:?} error_message={:?}",
            gsm_filter_enabled,
            api_payload.merchant_id,
            api_payload.gateway,
            error_info.flow,
            error_info.sub_flow,
            error_info.error_code,
            error_info.error_message,
        );
        if gsm_filter_enabled {
            // Connector must be the gateway that processed the payment.
            let gsm_lookup_result = Gsm::source()
                .find_rule(api_payload.gateway.connector_name(), error_info)
                .await;
            logger::debug!(
                action = "GSM_SCORING_FILTER_LOOKUP",
                tag = "GSM_SCORING_FILTER_LOOKUP",
                "GSM lookup: connector={} -> {:?}",
                api_payload.gateway,
                gsm_lookup_result
                    .as_ref()
                    .map(|g| (&g.unified_message, &g.decision)),
            );
            if let Some(gsm_info) = gsm_lookup_result {
                if is_gateway_healthy_failure(&gsm_info) {
                    logger::info!(
                        action = "GSM_SCORING_FILTER_SKIP",
                        tag = "GSM_SCORING_FILTER_SKIP",
                        "Skipping gateway penalization for merchant={} gateway={} \
                         unified_message={:?} step_up_possible={}: user-originated failure",
                        api_payload.merchant_id,
                        api_payload.gateway,
                        gsm_info.unified_message,
                        gsm_info.step_up_possible,
                    );
                    gateway_not_at_fault = true;
                }
            }
        }
    } else {
        logger::debug!(
            action = "GSM_SCORING_FILTER_NO_ERROR_INFO",
            tag = "GSM_SCORING_FILTER_NO_ERROR_INFO",
            "GSM scoring filter skipped: no error_info in payload for merchant={} gateway={}",
            api_payload.merchant_id,
            api_payload.gateway,
        );
    }

    let ScoringContextRead { redis_key, context } = match context {
        Some(read) => read,
        None => load_scoring_context(&api_payload.merchant_id, &api_payload.payment_id).await,
    };

    match context {
        // The key is by payment id alone, so another merchant's payment is rejected untouched.
        ScoringContext::OtherMerchant => Err(invalid_request_error(
            "payment_id",
            &"Payment does not belong to the requested merchant",
        )),
        ScoringContext::Found(gateway_scoring_data) => {
            let gateway_scoring_data = *gateway_scoring_data;
            // Extract transaction details and card info from the API payload
            let txn_detail: TxnDetail = match Fbu::get_txn_detail_from_api_payload(
                api_payload.clone(),
                gateway_scoring_data.clone(),
            ) {
                Ok(detail) => detail,
                Err(e) => {
                    return Err(invalid_request_error("transaction details", &e));
                }
            };
            let txn_card_info: TxnCardInfo = Fbu::get_txn_card_info_from_api_payload(
                api_payload.clone(),
                gateway_scoring_data.clone(),
            );

            let log_message = "update_gateway_score";
            let enforce_failure = api_payload.enforce_dynamic_routing_failure.unwrap_or(false);

            // A failed or pending payment's context stays until its TTL, so a retry on another
            // connector is still scored. A succeeded one's is cut to after_success_ttl_secs: an
            // update after that finds no context and is skipped. Scoring uses the context already
            // read, so cutting it first is safe. The score lock keeps a repeat from counting twice.
            let lock_ttl_after_success = if !enforce_failure && is_final_success(&txn_detail.status)
            {
                expire_context_after_success(
                    &redis_key,
                    &api_payload.merchant_id,
                    &api_payload.payment_id,
                )
                .await
            } else {
                None
            };
            let lock = if gateway_not_at_fault {
                // Not scored, but locked like a scored update so a smart retry treats the gateway as tried.
                take_score_lock(
                    &txn_detail,
                    &txn_card_info,
                    enforce_failure,
                    None,
                    lock_ttl_after_success,
                )
                .await
            } else {
                check_and_update_gateway_score(
                    txn_detail.clone(),
                    txn_card_info,
                    log_message,
                    enforce_failure,
                    api_payload.gateway_reference_id.clone(),
                    api_payload.txn_latency.clone(),
                    crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                    crate::analytics::AnalyticsFlowContext::new(
                        crate::analytics::ApiFlow::DynamicRouting,
                        crate::analytics::FlowType::UpdateGatewayScoreScoreSnapshot,
                    ),
                    None,
                    Some(gateway_scoring_data.clone()),
                    lock_ttl_after_success,
                )
                .await
            };

            let stamp = outcome_stamp(
                &api_payload.gateway,
                &gateway_scoring_data,
                &txn_detail,
                lock,
            )
            .await;
            Ok(ScoreUpdate::Scored(Box::new(ScoredOutcome {
                context: gateway_scoring_data,
                stamp,
            })))
        }
        ScoringContext::Absent => {
            logger::info!(
                action = "GATEWAY_SCORING_DATA_NOT_FOUND_SKIP",
                tag = "GATEWAY_SCORING_DATA_NOT_FOUND_SKIP",
                "No GatewayScoringData in redis for merchant={} gateway={} payment_id={}; \
                 skipping score update",
                api_payload.merchant_id,
                api_payload.gateway,
                api_payload.payment_id,
            );
            Ok(ScoreUpdate::Skipped)
        }
        ScoringContext::Unreadable(e) => Err(T::ErrorResponse {
            status: "400".to_string(),
            error_code: "GATEWAY_SCORING_DATA_NOT_FOUND".to_string(),
            error_message: "GatewayScoringData is not found in redis".to_string(),
            priority_logic_tag: None,
            routing_approach: None,
            filter_wise_gateways: None,
            error_info: T::UnifiedError {
                code: "GATEWAY_SCORING_DATA_NOT_FOUND".to_string(),
                user_message: "GatewayScoringData is not in redis. Please create the transaction."
                    .to_string(),
                developer_message: e,
            },
            priority_logic_output: None,
            is_dynamic_mga_enabled: false,
        }),
    }
}

/// The key to read a payment's scoring context from: the merchant-keyed one, or the payment-id-only
/// key older code stored it under, while that one has not expired.
pub(crate) async fn scoring_data_redis_key(merchant_id: &str, payment_id: &str) -> String {
    let key = DC::scoring_data_key(merchant_id, payment_id);
    let legacy_key = format!("{}{}", C::GATEWAY_SCORING_DATA, payment_id);
    let redis = &get_tenant_app_state().await.redis_conn;
    if matches!(redis.key_exists(&key).await, Ok(false))
        && matches!(redis.key_exists(&legacy_key).await, Ok(true))
    {
        legacy_key
    } else {
        key
    }
}

/// What a read of a payment's scoring context found.
pub enum ScoringContext {
    Found(Box<GatewayScoringData>),
    /// The context is another merchant's: older code keyed it by payment id alone.
    OtherMerchant,
    /// No context is stored for the payment, or it has expired.
    Absent,
    /// A context may exist but could not be read.
    Unreadable(String),
}

/// One read of a payment's scoring context, and the key it was read from.
pub struct ScoringContextRead {
    pub redis_key: String,
    pub context: ScoringContext,
}

impl ScoringContextRead {
    /// The context, when one of this merchant's was found.
    pub fn found(&self) -> Option<&GatewayScoringData> {
        match &self.context {
            ScoringContext::Found(data) => Some(data),
            ScoringContext::OtherMerchant
            | ScoringContext::Absent
            | ScoringContext::Unreadable(_) => None,
        }
    }
}

/// Reads the payment's scoring context. One read serves the whole update: the attempted-connector
/// check, smart retry and the score update.
pub async fn load_scoring_context(merchant_id: &str, payment_id: &str) -> ScoringContextRead {
    let redis_key = scoring_data_redis_key(merchant_id, payment_id).await;
    let redis = &get_tenant_app_state().await.redis_conn;
    let context = match redis
        .get_key::<StoredGatewayScoringData>(&redis_key, "GatewayScoringData")
        .await
        .map(GatewayScoringData::from)
    {
        Ok(data) if data.merchantId == merchant_id => ScoringContext::Found(Box::new(data)),
        Ok(_) => ScoringContext::OtherMerchant,
        Err(e) => {
            // With compression on, a missing key also reads as `GetFailed`, which is otherwise a
            // read or decode failure. Only a key confirmed absent counts as absent.
            let absent = match e.current_context() {
                redis_interface::errors::RedisError::NotFound => true,
                redis_interface::errors::RedisError::GetFailed => {
                    matches!(redis.key_exists(&redis_key).await, Ok(false))
                }
                _ => false,
            };
            if absent {
                ScoringContext::Absent
            } else {
                ScoringContext::Unreadable(e.to_string())
            }
        }
    };
    ScoringContextRead { redis_key, context }
}

/// Scores the outcome unless an earlier update of its kind already did; returns the score lock's
/// kind and whether this update took it.
pub async fn check_and_update_gateway_score(
    txn_detail: TxnDetail,
    txn_card_info: TxnCardInfo,
    log_message: &str,
    enforce_failure: bool,
    gateway_reference_id: Option<String>,
    txn_latency: Option<TransactionLatency>,
    analytics_route: crate::analytics::AnalyticsRoute,
    score_snapshot_flow: crate::analytics::AnalyticsFlowContext,
    redis_comp_config: Option<RedisCompressionConfigCombined>,
    gateway_scoring_data: Option<GatewayScoringData>,
    lock_ttl_after_success: Option<i64>,
) -> (GatewayScoringType, bool) {
    let gateway_in_string = txn_detail.gateway.clone().unwrap_or_default();
    let (gateway_scoring_type, should_compute_gw_score) = take_score_lock(
        &txn_detail,
        &txn_card_info,
        enforce_failure,
        redis_comp_config.clone(),
        lock_ttl_after_success,
    )
    .await;

    // Every merchant is locked: only the first update of a kind, per payment and gateway, scores.
    if should_compute_gw_score {
        logger::debug!(
            action = "UPDATE_GATEWAY_SCORE_LOCK",
            tag = "UPDATE_GATEWAY_SCORE_LOCK",
            "Updating Gateway Score in {} flow with status as {:?} and scoring type as {:?}",
            log_message,
            txn_detail.status,
            gateway_scoring_type
        );
        update_gateway_score(
            gateway_scoring_type.clone(),
            txn_detail,
            txn_card_info,
            gateway_reference_id,
            txn_latency,
            analytics_route,
            score_snapshot_flow,
            redis_comp_config,
            gateway_scoring_data,
        )
        .await;
    } else {
        logger::info!(
            action = "UPDATE_GATEWAY_SCORE_DUPLICATE_SKIP",
            tag = "UPDATE_GATEWAY_SCORE_DUPLICATE_SKIP",
            "Skipping a repeated {:?} update in {} flow for payment_id={} gateway={}",
            gateway_scoring_type,
            log_message,
            txn_detail.txnUuid,
            gateway_in_string,
        );
    }
    (gateway_scoring_type, should_compute_gw_score)
}

/// The score lock of `kind` for this update's payment and gateway.
fn score_lock_key(kind: GatewayScoringType, txn_detail: &TxnDetail) -> String {
    update_gateway_score_lock(
        kind,
        &get_m_id(txn_detail.merchantId.clone()),
        &txn_detail.txnUuid,
        &txn_detail.gateway.clone().unwrap_or_default(),
    )
}

/// Takes the score lock for this update's kind, payment and gateway; `false` when an earlier update took it.
async fn take_score_lock(
    txn_detail: &TxnDetail,
    txn_card_info: &TxnCardInfo,
    enforce_failure: bool,
    redis_comp_config: Option<RedisCompressionConfigCombined>,
    lock_ttl_after_success: Option<i64>,
) -> (GatewayScoringType, bool) {
    let gateway_scoring_type =
        get_gateway_scoring_type(txn_detail.clone(), txn_card_info.clone(), enforce_failure).await;
    let merchant_id = get_m_id(txn_detail.merchantId.clone());
    let update_score_lock_key = score_lock_key(gateway_scoring_type.clone(), txn_detail);
    // The lock lasts as long as the context, so a repeat is dropped for as long as it could score:
    // the full TTL, or the shorter one the caller has already cut a succeeded payment's context to.
    let full_ttl =
        crate::decider::gatewaydecider::flow_new::scoring_data_ttl_secs(&merchant_id).await;
    let lock_key_ttl = lock_ttl_after_success.map_or(full_ttl, |ttl| ttl.min(full_ttl));
    let taken = check_and_send_should_update_gateway_score(
        update_score_lock_key,
        lock_key_ttl,
        redis_comp_config,
    )
    .await;
    (gateway_scoring_type, taken)
}

/// Cuts a succeeded payment's context to `scoring_data.after_success_ttl_secs`, keeping a TTL
/// already shorter, and returns the TTL its success lock should take. None, so the lock keeps the
/// full TTL, when the setting is off or the context could not be cut: the lock must not lapse
/// while the context can still score a repeat.
async fn expire_context_after_success(
    context_key: &str,
    merchant_id: &str,
    payment_id: &str,
) -> Option<i64> {
    let app_state = get_tenant_app_state().await;
    let ttl = app_state.config.scoring_data.after_success_ttl_secs()?;
    match app_state.redis_conn.shorten_expiry(context_key, ttl).await {
        Ok(_) => Some(ttl),
        Err(error) => {
            // The context keeps its full TTL, so this costs memory, not correctness.
            logger::warn!(
                action = "SCORING_DATA_EXPIRE_AFTER_SUCCESS_FAILED",
                tag = "SCORING_DATA_EXPIRE_AFTER_SUCCESS_FAILED",
                merchant_id = %merchant_id,
                payment_id = %payment_id,
                error = ?error,
                "Could not shorten a succeeded payment's scoring context {}",
                context_key,
            );
            None
        }
    }
}

// Original Haskell function: updateGatewayScore
pub async fn update_gateway_score(
    gateway_scoring_type: GatewayScoringType,
    txn_detail: TxnDetail,
    txn_card_info: TxnCardInfo,
    gateway_reference_id: Option<String>,
    txn_latency: Option<TransactionLatency>,
    analytics_route: crate::analytics::AnalyticsRoute,
    score_snapshot_flow: crate::analytics::AnalyticsFlowContext,
    redis_compression_config: Option<RedisCompressionConfigCombined>,
    gateway_scoring_data: Option<GatewayScoringData>,
) -> () {
    let merchant_id = MID::merchant_id_to_text(txn_detail.clone().merchantId);
    let Some(mer_acc) = MA::load_merchant_by_merchant_id(merchant_id.clone()).await else {
        // Unknown merchant, or the lookup failed: there is no score to update.
        logger::error!(
            action = "update_gateway_score",
            merchant_id = %merchant_id,
            "Skipping gateway score update: merchant account not found"
        );
        return;
    };
    let routing_approach = get_routing_approach(txn_detail.clone());
    logger::debug!(
        action = "routing_approach_value",
        tag = "routing_approach_value",
        "{:?}",
        routing_approach
    );

    let m_source_object = if txn_card_info.instrument.is(PaymentMethod::Upi) {
        txn_detail.sourceObject.clone()
    } else {
        Some(txn_card_info.instrument.method_type_code().into_owned())
    };

    let should_update_gateway_score = if gateway_scoring_type.clone() == GST::PenaliseSrv3 {
        false
    } else if gateway_scoring_type.clone() == GST::Penalise {
        is_transaction_pending(txn_detail.clone().status)
    } else {
        true
    };

    //let is_pm_and_pmt_present = Fbu::isTrueString(txn_card_info.paymentMethod) && txn_card_info.paymentMethodType.is_some();
    let should_update_srv3_gateway_score = gateway_scoring_type.clone() != GST::Penalise;

    let should_isolate_srv3_producer = if Cutover::is_feature_enabled(
        C::SrV3ProducerIsolation.get_key(),
        MID::merchant_id_to_text(txn_detail.clone().merchantId),
        C::kvRedis(),
    )
    .await
    {
        is_routing_approach_in_srv3(routing_approach.clone())
    } else {
        true
    };

    let should_update_explore_txn = if Cutover::is_feature_enabled(
        DC::EnableExploreAndExploitOnSrv3(txn_card_info.instrument.method_code().to_string())
            .get_key(),
        MID::merchant_id_to_text(txn_detail.clone().merchantId),
        C::kvRedis(),
    )
    .await
    {
        is_routing_approach_in_explore(routing_approach.clone())
    } else {
        true
    };

    // The context the caller read; the legacy `/update-score` passes none, so it is read here.
    let gateway_scoring_data = match gateway_scoring_data {
        Some(data) => Some(data),
        None => {
            let redis_key = scoring_data_redis_key(&merchant_id, &txn_detail.txnUuid).await;
            get_tenant_app_state()
                .await
                .redis_conn
                .get_key::<StoredGatewayScoringData>(&redis_key, "GatewayScoringData")
                .await
                .ok()
                .map(GatewayScoringData::from)
        }
    };

    let redis_gateway_score_data_initial: Option<GatewayScoringData> =
        if should_update_srv3_gateway_score
            && should_isolate_srv3_producer
            && should_update_explore_txn
        {
            gateway_scoring_data.clone()
        } else {
            None
        };

    let mb_gateway_scoring_data: Option<GatewayScoringData> = if should_update_gateway_score {
        redis_gateway_score_data_initial.or_else(|| gateway_scoring_data.clone())
    } else {
        None
    };

    let m_metric_entry: Option<MetricEntry> = match mb_gateway_scoring_data.clone() {
        None => {
            let merchant_id_str = MID::merchant_id_to_text(txn_detail.clone().merchantId);
            let pmt_str = txn_card_info.instrument.method_code().to_string();
            let txn_obj_type_str = txn_detail
                .txnObjectType
                .clone()
                .map(|t| t.to_string())
                .unwrap_or_default();
            let card_type_str = txn_card_info.card_type.clone().map(|t| t.to_string());
            get_metric_entry_data(
                merchant_id_str,
                pmt_str,
                m_source_object.clone(),
                txn_obj_type_str,
                card_type_str,
                false,
                None,
                txn_card_info.instrument.is(PaymentMethod::Card),
            )
            .await
        }
        Some(gateway_scoring_data) => {
            let merchant_id_str = MID::merchant_id_to_text(txn_detail.clone().merchantId);
            let pmt_str = txn_card_info.instrument.method_code().to_string();
            let txn_obj_type_str = txn_detail
                .txnObjectType
                .clone()
                .map(|t| t.to_string())
                .unwrap_or_default();
            let card_type_str = txn_card_info.card_type.clone().map(|t| t.to_string());
            get_metric_entry_data(
                merchant_id_str,
                pmt_str,
                m_source_object.clone(),
                txn_obj_type_str,
                card_type_str,
                gateway_scoring_data.isGriEnabledForElimination,
                gateway_scoring_data.gatewayReferenceId,
                txn_card_info.instrument.is(PaymentMethod::Card),
            )
            .await
        }
    };

    // Only the legacy `/update-score` checks the payment's age; the context's TTL bounds the rest.
    let is_update_within_window = is_update_within_latency_window(
        txn_detail.clone(),
        txn_card_info.clone(),
        gateway_scoring_type.clone(),
        mer_acc.clone(),
        txn_latency.clone(),
        m_metric_entry.clone(),
        analytics_route != crate::analytics::AnalyticsRoute::UpdateGatewayScore,
    )
    .await;

    let should_record_srv3_post_update = should_update_srv3_gateway_score
        && should_isolate_srv3_producer
        && should_update_explore_txn
        && is_update_within_window;
    if !should_record_srv3_post_update {
        if let Some(metric_entry) = m_metric_entry.clone() {
            crate::analytics::DomainAnalyticsEvent {
                merchant_id: Some(MID::merchant_id_to_text(txn_detail.clone().merchantId)),
                payment_method_type: Some(txn_card_info.instrument.method_type_code().into_owned()),
                payment_method: Some(txn_card_info.instrument.method_code().to_string()),
                card_network: txn_card_info.cardSwitchProvider.clone(),
                card_is_in: txn_card_info.card_isin.clone(),
                currency: Some(txn_detail.currency.to_string()),
                country: txn_detail
                    .country
                    .as_ref()
                    .map(|country| country.to_string()),
                auth_type: txn_card_info
                    .authType
                    .as_ref()
                    .map(|auth_type| auth_type.to_string()),
                gateway: txn_detail.gateway.clone().or(gateway_reference_id.clone()),
                score_value: Some(metric_entry.success_rate.into()),
                sigma_factor: Some(metric_entry.sigma_factor.into()),
                average_latency: Some(metric_entry.average_latency.into()),
                tp99_latency: Some(metric_entry.tp99_latency.into()),
                transaction_count: Some(metric_entry.n_value as i64),
                details: serialize_gateway_score_analytics_details(
                    &routing_approach,
                    &gateway_scoring_type,
                    "Gateway score updated successfully",
                ),
                payment_id: Some(txn_detail.txnUuid.clone()),
                event_stage: Some("score_updated".to_string()),
                ..crate::analytics::DomainAnalyticsEvent::score_snapshot(
                    score_snapshot_flow,
                    analytics_route,
                )
            }
            .emit();
        }
    }

    if should_record_srv3_post_update {
        logger::debug!(
            action = "updateGatewayScore",
            tag = "updateGatewayScore",
            "Updating sr v3 score for the txn with scoring type as {:?} and status as {:?}",
            gateway_scoring_type,
            txn_detail.status
        );
        let mb_gateway_scoring_data: Option<GatewayScoringData> = gateway_scoring_data.clone();
        GSSV3::flow::update_sr_v3_score(
            gateway_scoring_type.clone(),
            txn_detail.clone(),
            txn_card_info.clone(),
            mer_acc.clone(),
            mb_gateway_scoring_data.clone(),
            gateway_reference_id.clone(),
        )
        .await;

        if let Some(gateway_scoring_data) = mb_gateway_scoring_data {
            let gateway_name = txn_detail.gateway.clone().unwrap_or_default();
            if !gateway_name.is_empty() {
                let merchant_id = MID::merchant_id_to_text(txn_detail.clone().merchantId);
                let pmt_str = txn_card_info.instrument.method_code().to_string();
                let pm_str = m_source_object.clone().unwrap_or_default();
                let sr_routing_dimensions = SrRoutingDimensions {
                    card_network: txn_card_info.cardSwitchProvider.clone(),
                    card_isin: txn_card_info.card_isin.clone(),
                    currency: Some(txn_detail.currency.to_string()),
                    country: txn_detail.country.as_ref().map(|c| c.to_string()),
                    auth_type: txn_card_info.authType.as_ref().map(|a| a.to_string()),
                };
                let merchant_sr_v3_input_config =
                    findByNameFromRedis(SrV3InputConfig(merchant_id.clone()).get_key()).await;
                let default_sr_v3_input_config =
                    findByNameFromRedis(SR_V3_DEFAULT_INPUT_CONFIG.get_key()).await;
                let bucket_size = GU::get_sr_v3_bucket_size(
                    merchant_sr_v3_input_config,
                    &pmt_str,
                    &pm_str,
                    &sr_routing_dimensions,
                    true,
                )
                .or_else(|| {
                    GU::get_sr_v3_bucket_size(
                        default_sr_v3_input_config,
                        &pmt_str,
                        &pm_str,
                        &sr_routing_dimensions,
                        true,
                    )
                })
                .unwrap_or(DC::DEFAULT_SR_V3_BASED_BUCKET_SIZE);

                let gateway_ref_id_map =
                    HashMap::from([(gateway_name.clone(), gateway_reference_id.clone())]);
                let redis_key_map = GU::get_unified_key(
                    gateway_scoring_data,
                    None,
                    T::ScoreKeyType::SrV3Key,
                    false,
                    gateway_ref_id_map,
                )
                .await;

                if let Some(redis_key) = redis_key_map.get(&gateway_name) {
                    let score_value =
                        crate::decider::gatewaydecider::gw_scoring::get_score_from_redis(
                            bucket_size,
                            redis_key,
                        )
                        .await;
                    crate::analytics::DomainAnalyticsEvent {
                        merchant_id: Some(merchant_id),
                        // Analytics columns in Hyperswitch's meaning: type, then category.
                        payment_method_type: Some(pm_str),
                        payment_method: Some(pmt_str),
                        card_network: sr_routing_dimensions.card_network.clone(),
                        card_is_in: sr_routing_dimensions.card_isin.clone(),
                        currency: sr_routing_dimensions.currency.clone(),
                        country: sr_routing_dimensions.country.clone(),
                        auth_type: sr_routing_dimensions.auth_type.clone(),
                        gateway: Some(gateway_name),
                        score_value: Some(score_value),
                        transaction_count: Some(bucket_size as i64),
                        details: serialize_gateway_score_analytics_details(
                            &routing_approach,
                            &gateway_scoring_type,
                            "Gateway score snapshot derived from sr_v3 redis score",
                        ),
                        payment_id: Some(txn_detail.txnUuid.clone()),
                        event_stage: Some("score_updated".to_string()),
                        ..crate::analytics::DomainAnalyticsEvent::score_snapshot(
                            score_snapshot_flow,
                            analytics_route,
                        )
                    }
                    .emit();
                }
            }
        }
    }

    if should_update_gateway_score && is_update_within_window {
        let mer_acc_p_id: ETM::id::MerchantPId = mer_acc.id;
        let m_pf_mc_config = MerchantConfig::getMerchantConfigEntityLevelLookupConfig().await;
        let mb_gateway_scoring_data = mb_gateway_scoring_data.or(gateway_scoring_data);
        logger::debug!(tag = "GatewayScoringData", "{:?}", mb_gateway_scoring_data);
        match mb_gateway_scoring_data {
            None => {
                logger::error!(
                    action = "GATEWAY_SCORING_DATA_NOT_FOUND_FOR_ELIMINATION",
                    tag = "GATEWAY_SCORING_DATA_NOT_FOUND_FOR_ELIMINATION",
                    "Gateway scoring data is not found in redis"
                );
            }
            Some(gateway_scoring_data) => {
                logger::debug!(
                    action = "Downtime-EmailNotification",
                    tag = "Downtime-EmailNotification",
                    "Proceed to updateKeyScoreForKeysFromConsumer"
                );
                let key_array = GEF::getAllUnifiedKeys(
                    txn_detail.clone(),
                    txn_card_info.clone(),
                    mer_acc_p_id,
                    m_pf_mc_config.clone(),
                    mer_acc.clone(),
                    gateway_scoring_data.clone(),
                    gateway_reference_id.clone(),
                )
                .await;
                logger::debug!(
                    action = "Downtime-EmailNotification",
                    tag = "Downtime-EmailNotification",
                    "{:?}",
                    key_array
                );
                for key in key_array {
                    tokio::spawn(GEF::updateKeyScoreForKeysFromConsumer(
                        txn_detail.clone(),
                        txn_card_info.clone(),
                        gateway_scoring_type.clone(),
                        gateway_scoring_data.clone(),
                        mer_acc_p_id,
                        mer_acc.clone(),
                        key,
                        redis_compression_config.clone(),
                    ));
                }
            }
        }
        Fbu::log_gateway_score_type(
            gateway_scoring_type,
            RF::EliminationFlow,
            txn_detail.clone(),
        );
    } else {
        if !should_update_gateway_score {
            logger::debug!(
                tag = "updateGatewayScore",
                action = "updateGatewayScore",
                "Gateway Scoring Type {:?} does not match with txn status {:?}",
                gateway_scoring_type,
                txn_detail.status
            );
        }
        // if !is_pm_and_pmt_present {
        // logger::debug!(
        //     tag = "updateGatewayScore",
        //     "Payment Method or Payment Method Type is null for txn_detail.id {}",
        //     txn_detail._id.as_deref().unwrap_or("")
        // );
        // }
        if !is_update_within_window {
            logger::debug!(
                tag = "updateGatewayScore",
                action = "updateGatewayScore",
                "Update GW Score call received outside Update Window"
            );
        }
    }
}

// Original Haskell function: getRoutingApproach
pub fn get_routing_approach(txn_detail: TxnDetail) -> Option<String> {
    let internal_meta: Option<FT::InternalMetadata> = get_value_from_meta_data(&txn_detail);
    match internal_meta {
        Some(meta) => Some(meta.internal_tracking_info.routing_approach),
        None => None,
    }
}

// Original Haskell function: getValueFromMetaData
pub fn get_value_from_meta_data<T: serde::de::DeserializeOwned>(
    txn_detail: &TxnDetail,
) -> Option<T> {
    let metadata = txn_detail.internalMetadata.clone()?;
    serde_json::from_str(metadata.peek()).ok()
}

// Original Haskell function: isRoutingApproachInSRV2
pub fn isRoutingApproachInSRV2(maybe_text: Option<String>) -> bool {
    match maybe_text {
        Some(text) => text.contains("V2"),
        None => false,
    }
}

// Original Haskell function: isRoutingApproachInSRV3
//
// Multi-objective (cost) routing is layered *on top of* SRv3: it only re-picks
// among PSPs the SRv3 scorer already deemed SR-equivalent, so a cost-won decision
// is still an SRv3 decision and must feed the SRv3 producer. Its approach string
// (`SR_SELECTION_MULTI_OBJECTIVE`) carries no "V3" token, so match it explicitly —
// otherwise producer isolation silently drops every cost-routed outcome and the
// chosen gateway's score never moves on success or failure.
pub fn is_routing_approach_in_srv3(maybe_text: Option<String>) -> bool {
    match maybe_text {
        Some(text) => {
            text.contains("V3")
                || text.contains("MULTI_OBJECTIVE")
                || text.contains("PREFERRED_CONNECTOR")
        }
        None => false,
    }
}

// Original Haskell function: isRoutingApproachInExplore
//
// Under explore/exploit, only off-policy ("explore") samples update SRv3 scores so
// the estimates stay unbiased. Hedging is the usual explore path, but multi-objective
// (cost) routing is also off-policy: it deliberately picks a *non-top*, SR-equivalent
// (cheaper) PSP, which is exploration of that PSP. Treat it as explore too, otherwise
// cost-routed outcomes are excluded from scoring whenever explore/exploit is enabled.
pub fn is_routing_approach_in_explore(maybe_text: Option<String>) -> bool {
    match maybe_text {
        Some(text) => {
            text.contains("HEDGING")
                || text.contains("MULTI_OBJECTIVE")
                || text.contains("PREFERRED_CONNECTOR")
        }
        None => false,
    }
}

// Original Haskell function: isUpdateWithinLatencyWindow
/// Whether an update may change scores: connector latency (if on) and, optionally, payment age.
pub async fn is_update_within_latency_window(
    txn_detail: TxnDetail,
    txn_card_info: TxnCardInfo,
    gateway_scoring_type: GatewayScoringType,
    mer_acc: MerchantAccount,
    txn_latency: Option<TransactionLatency>,
    m_metric_entry: Option<MetricEntry>,
    check_update_age: bool,
) -> bool {
    match gateway_scoring_type {
        GatewayScoringType::Penalise => true,
        _ => {
            let exempt_for_mandate_txn = checkExemptIfMandateTxn(&txn_detail, &txn_card_info).await;
            if exempt_for_mandate_txn
            // || txn_detail
            //     .gateway
            //     .as_ref()
            //     .map_or(true, |gw| exempt_gws.contains(gw))
            {
                true
            } else {
                // let m_auto_refund_conflict_threshold_in_mins: Option<i32> = None; // Placeholder for actual implementation
                let gw_latency_check_threshold =
                    findByNameFromRedis(C::GatewayScoreLatencyCheckInMins.get_key())
                        .await
                        .unwrap_or(C::defaultGatewayScoreLatencyCheckInMins());
                let gw_wise_latency_threshold = get_gateway_wise_latency(
                    &default_gw_latency_check_in_mins(),
                    &txn_card_info.instrument.method_code(),
                    &GU::get_payment_method(
                        txn_card_info.instrument.method_code().to_string(),
                        txn_card_info.instrument.method_type_code().into_owned(),
                        txn_detail.sourceObject.clone().unwrap_or_default(),
                    ),
                    &txn_detail.gateway.clone().unwrap_or_default(), // Convert Option to String
                );
                logger::info!(
                    action = "gw_wise_latency_threshold",
                    tag = "gw_wise_latency_threshold",
                    "gw_wise_latency_threshold: {}",
                    gw_wise_latency_threshold
                );

                // Connector latency counts against the merchant's limit only when the flag is on.
                let is_gw_latency_within_threshold =
                    !is_latency_threshold_enabled(get_m_id(txn_detail.merchantId.clone())).await
                        || isGwLatencyWithinConfiguredThreshold(
                            txn_latency.and_then(|m| m.gateway_latency),
                            GatewaySuccessRateBasedRoutingInput::from_str(
                                &mer_acc.gatewaySuccessRateBasedDeciderInput,
                            )
                            .ok()
                            .and_then(|m| m.txnLatency.and_then(|l| l.gatewayLatency)),
                        );
                // Without the age check, the scoring context's TTL is the only time limit.
                if !check_update_age {
                    return is_gw_latency_within_threshold;
                }
                // Cutover::findByNameFromRedis(C.gatewayScoreLatencyCheckInMins)
                //     .await
                //     .unwrap_or(C.defaultGatewayScoreLatencyCheckInMins);
                let _merchant_id = MID::merchant_id_to_text(txn_detail.merchantId.clone());
                let pmt = txn_card_info.instrument.method_code().to_string();
                let _pm = GU::get_payment_method(
                    pmt,
                    txn_card_info.instrument.method_type_code().into_owned(),
                    txn_detail.sourceObject.clone().unwrap_or_default(),
                );

                let gw_score_update_latency =
                    Fbu::get_time_from_txn_created_in_mills(txn_detail.clone());
                let gw_latency_check_threshold_ =
                    gw_wise_latency_threshold.min(gw_latency_check_threshold as f64);
                let gw_latency_check_threshold = match m_metric_entry {
                    Some(metric_entry) => {
                        gw_latency_check_threshold_.min(metric_entry.tp99_latency.into())
                    }
                    None => gw_latency_check_threshold_,
                };
                logger::debug!(
                    action = "gwLatencyCheckThreshold",
                    tag = "gwLatencyCheckThreshold",
                    "gwLatencyCheckThreshold: {}",
                    gw_latency_check_threshold
                );
                (gw_score_update_latency < (gw_latency_check_threshold * 60000.0) as u128)
                    && is_gw_latency_within_threshold
            }
        }
    }
}

async fn checkExemptIfMandateTxn(txn_detail: &TxnDetail, txn_card_info: &TxnCardInfo) -> bool {
    let is_recurring = isRecurringTxn(txn_detail.txnObjectType.clone());
    let is_nb_pmt = txn_card_info.instrument.is(PaymentMethod::NetBanking);
    let is_penny_reg_txn = isPennyMandateRegTxn(txn_detail.clone());
    is_recurring || (is_nb_pmt && is_penny_reg_txn)
}

// Original Haskell function: isTransactionPending
pub fn is_transaction_pending(txn_status: TxnStatus) -> bool {
    txn_status == TS::PendingVBV || txn_status == TS::Started
}

// Helper function to filter by gateway only
fn filter_upto_gw<'a>(
    latency_input: &'a [GatewayWiseLatencyInput],
    gw: &'a str,
) -> Option<&'a GatewayWiseLatencyInput> {
    latency_input
        .iter()
        .find(|x| x.gateway == gw && x.paymentMethodType.is_none() && x.paymentMethod.is_none())
}

// Helper function to filter by gateway and payment method type
fn filter_upto_pmt<'a>(
    latency_input: &'a [GatewayWiseLatencyInput],
    gw: &'a str,
    pmt: &'a str,
) -> Option<&'a GatewayWiseLatencyInput> {
    latency_input.iter().find(|x| {
        x.gateway == gw
            && x.paymentMethodType
                .as_ref()
                .map_or("".to_string(), |s| s.clone())
                == pmt
            && x.paymentMethod.is_none()
    })
}

// Helper function to filter by gateway, payment method type, and payment method
fn filter_upto_pm<'a>(
    latency_input: &'a [GatewayWiseLatencyInput],
    gw: &'a str,
    pmt: &'a str,
    pm: &'a str,
) -> Option<&'a GatewayWiseLatencyInput> {
    latency_input.iter().find(|x| {
        x.gateway == gw
            && x.paymentMethodType
                .as_ref()
                .map_or("".to_string(), |s| s.clone())
                == pmt
            && x.paymentMethod
                .as_ref()
                .map_or("".to_string(), |s| s.clone())
                == pm
    })
}

// Helper function to get gateway latency threshold
fn get_gw_latency_threshold(
    merchant_latency_gateway_wise_input: &Option<Vec<GatewayWiseLatencyInput>>,
) -> Option<&GatewayWiseLatencyInput> {
    match merchant_latency_gateway_wise_input {
        None => None,
        Some(_latency_input) => {
            // This will be called with specific parameters in the main function
            // For now, return None as the actual filtering happens in the main function
            None
        }
    }
}

// Main function to get gateway-wise latency
pub fn get_gateway_wise_latency(
    gateway_latency_threshold: &GatewayLatencyForScoring,
    pmt: &str,
    pm: &str,
    gw: &str,
) -> f64 {
    let _m_gateway_wise_input =
        get_gw_latency_threshold(&gateway_latency_threshold.merchant_latency_gateway_wise_input);

    // Log the input (similar to EL.logDebugV in Haskell)
    logger::debug!(
        action = "get_gateway_wise_latency",
        tag = "get_gateway_wise_latency",
        "mGatewayWiseInput: {:?}",
        gateway_latency_threshold.merchant_latency_gateway_wise_input
    );

    match &gateway_latency_threshold.merchant_latency_gateway_wise_input {
        Some(gw_wise_input) => {
            // Try to find the most specific match first, then fall back to less specific
            if let Some(result) = filter_upto_pm(gw_wise_input, gw, pmt, pm) {
                result.latencyThreshold
            } else if let Some(result) = filter_upto_pmt(gw_wise_input, gw, pmt) {
                result.latencyThreshold
            } else if let Some(result) = filter_upto_gw(gw_wise_input, gw) {
                result.latencyThreshold
            } else {
                gateway_latency_threshold.default_latency_threshold
            }
        }
        None => gateway_latency_threshold.default_latency_threshold,
    }
}

#[cfg(test)]
mod tests {
    use super::is_gateway_healthy_failure;
    use crate::gsm::GsmInfo;

    fn gsm_info(unified_message: Option<&str>, step_up_possible: bool) -> GsmInfo {
        GsmInfo {
            decision: "do_default".to_string(),
            step_up_possible,
            clear_pan_possible: false,
            alternate_network_possible: false,
            unified_code: None,
            unified_message: unified_message.map(str::to_string),
            error_category: None,
            standardised_code: None,
            description: None,
            user_guidance_message: None,
        }
    }

    // ── Skip-penalty cases (UE_1000 — Issue with Payment Method details) ─────

    #[test]
    fn payment_method_details_expired_card_skips_penalty() {
        // e.g. adyen code 6: Expired Card
        assert!(is_gateway_healthy_failure(&gsm_info(
            Some("Issue with Payment Method details"),
            false
        )));
    }

    #[test]
    fn payment_method_details_wrong_cvv_skips_penalty() {
        // e.g. adyen code 24: CVC Declined
        assert!(is_gateway_healthy_failure(&gsm_info(
            Some("Issue with Payment Method details"),
            false
        )));
    }

    #[test]
    fn payment_method_details_frm_skips_penalty() {
        // e.g. adyen code 5: Blocked Card (frm_decline + do_default → UE_1000)
        assert!(is_gateway_healthy_failure(&gsm_info(
            Some("Issue with Payment Method details"),
            false
        )));
    }

    #[test]
    fn step_up_possible_skips_penalty_regardless_of_message() {
        // e.g. paypal DECLINED_SCA_REQUIRED — gateway functional, needs 3DS
        assert!(is_gateway_healthy_failure(&gsm_info(None, true)));
    }

    #[test]
    fn step_up_possible_overrides_technical_psp_message() {
        // step_up_possible takes priority even when unified_message signals a PSP issue
        assert!(is_gateway_healthy_failure(&gsm_info(
            Some("Technical issue with PSP"),
            true
        )));
    }

    // ── Full-penalty cases ────────────────────────────────────────────────────

    #[test]
    fn issue_with_configurations_applies_full_penalty() {
        // UE_2000: acquirer not configured, API key expired, missing merchant key
        assert!(!is_gateway_healthy_failure(&gsm_info(
            Some("Issue with Configurations"),
            false
        )));
    }

    #[test]
    fn technical_issue_with_psp_applies_full_penalty() {
        // UE_3000: gateway/PSP down, refused, transaction not permitted
        assert!(!is_gateway_healthy_failure(&gsm_info(
            Some("Technical issue with PSP"),
            false
        )));
    }

    #[test]
    fn issue_with_integration_applies_full_penalty() {
        // UE_4000: missing required fields, integration misconfiguration
        assert!(!is_gateway_healthy_failure(&gsm_info(
            Some("Issue with Integration"),
            false
        )));
    }

    #[test]
    fn something_went_wrong_applies_full_penalty() {
        // e.g. HTTP 401 response — unknown/unclassified gateway fault
        assert!(!is_gateway_healthy_failure(&gsm_info(
            Some("Something went wrong"),
            false
        )));
    }

    #[test]
    fn no_unified_message_applies_full_penalty() {
        // GSM rule matched but unified_message field is absent — safe default
        assert!(!is_gateway_healthy_failure(&gsm_info(None, false)));
    }

    #[test]
    fn unknown_message_applies_full_penalty() {
        // Forward-compatibility: unrecognised future messages default to full penalty
        assert!(!is_gateway_healthy_failure(&gsm_info(
            Some("some_future_message"),
            false
        )));
    }

    // ── Routing-approach producer/explore gates ─────────────────────────────
    use super::{is_routing_approach_in_explore, is_routing_approach_in_srv3};

    #[test]
    fn srv3_gate_admits_v3_and_multi_objective() {
        // Plain SRv3 and its hedging/downtime variants.
        assert!(is_routing_approach_in_srv3(Some(
            "SR_SELECTION_V3_ROUTING".into()
        )));
        assert!(is_routing_approach_in_srv3(Some("SR_V3_HEDGING".into())));
        // Cost-routed decisions are SRv3-layered and must reach the SRv3 producer.
        assert!(is_routing_approach_in_srv3(Some(
            "SR_SELECTION_MULTI_OBJECTIVE".into()
        )));
    }

    #[test]
    fn srv3_gate_rejects_non_srv3() {
        assert!(!is_routing_approach_in_srv3(Some(
            "SR_SELECTION_V2_ROUTING".into()
        )));
        assert!(!is_routing_approach_in_srv3(Some(
            "MERCHANT_PREFERENCE".into()
        )));
        assert!(!is_routing_approach_in_srv3(None));
    }

    #[test]
    fn explore_gate_admits_hedging_and_multi_objective() {
        assert!(is_routing_approach_in_explore(Some("SR_V3_HEDGING".into())));
        // Cost estimation picks a non-top, SR-equivalent PSP — off-policy exploration.
        assert!(is_routing_approach_in_explore(Some(
            "SR_SELECTION_MULTI_OBJECTIVE".into()
        )));
    }

    #[test]
    fn explore_gate_rejects_plain_exploit() {
        // Pure exploit V3 routing is still excluded under explore/exploit gating.
        assert!(!is_routing_approach_in_explore(Some(
            "SR_SELECTION_V3_ROUTING".into()
        )));
        assert!(!is_routing_approach_in_explore(None));
    }
}

// Helper function to filter by gateway only

#[cfg(test)]
mod preferred_connector_feedback_tests {
    use super::{is_routing_approach_in_explore, is_routing_approach_in_srv3};

    #[test]
    fn preferred_connector_pins_keep_training_scores_during_downtime() {
        for suffix in [
            "ROUTING",
            "ALL_DOWNTIME_ROUTING",
            "DOWNTIME_ROUTING",
            "GLOBAL_DOWNTIME_ROUTING",
        ] {
            let label = format!("PREFERRED_CONNECTOR_{suffix}");
            assert!(is_routing_approach_in_srv3(Some(label.clone())));
            assert!(is_routing_approach_in_explore(Some(label)));
        }
    }
}

#[cfg(test)]
mod final_success_tests {
    use super::{is_final_success, txn_failure_states, txn_success_states, TS};

    // Every authorised success ends the payment; COD and to-be-charged come before authorisation.
    #[test]
    fn only_authorised_successes_end_the_payment() {
        for status in txn_success_states() {
            let expected = !matches!(status, TS::CODInitiated | TS::ToBeCharged);
            assert_eq!(is_final_success(&status), expected, "{status:?}");
        }
    }

    // A failure or a pending payment can still be retried or resolved, so it keeps its context.
    #[test]
    fn failures_and_pending_payments_do_not_end_it() {
        for status in txn_failure_states()
            .into_iter()
            .chain([TS::PendingVBV, TS::Started])
        {
            assert!(!is_final_success(&status), "{status:?}");
        }
    }
}

#[cfg(test)]
mod outcome_count_tests {
    use super::outcome_counts;
    use crate::feedback::utils::GatewayScoringType;

    /// The score lock an update takes, as `get_gateway_scoring_type` picks it. A forced failure and
    /// a pending update past the latency threshold take the failure lock whatever their status.
    fn lock_kind(update: &str) -> GatewayScoringType {
        match update {
            "success" => GatewayScoringType::Reward,
            "failure" | "forced" | "late_pending" => GatewayScoringType::PenaliseSrv3,
            _ => GatewayScoringType::Penalise,
        }
    }

    /// (counted_as, reverses_failure) for a payment's updates on one connector, in arrival order.
    /// Each lock is taken only the first time; the opposite lock is the other outcome's.
    fn replay(updates: &[&str]) -> Vec<(&'static str, bool)> {
        let (mut success_lock, mut failure_lock) = (false, false);
        updates
            .iter()
            .map(|update| {
                let kind = lock_kind(update);
                let (own, opposite) = match kind {
                    GatewayScoringType::Reward => (Some(&mut success_lock), failure_lock),
                    GatewayScoringType::PenaliseSrv3 => (Some(&mut failure_lock), success_lock),
                    GatewayScoringType::Penalise => (None, false),
                };
                let taken = own.is_some_and(|own| !std::mem::replace(own, true));
                outcome_counts(&kind, taken, opposite)
            })
            .collect()
    }

    /// Successes and failures the rows add up to, as the transaction story sums them.
    fn totals(updates: &[&str]) -> (i32, i32) {
        replay(updates)
            .iter()
            .fold((0, 0), |(s, f), (counted_as, reverses)| {
                (
                    s + i32::from(*counted_as == "success"),
                    f + i32::from(*counted_as == "failure") - i32::from(*reverses),
                )
            })
    }

    #[test]
    fn a_payment_counts_once_whatever_its_outcomes() {
        assert_eq!(totals(&["failure"]), (0, 1));
        assert_eq!(totals(&["failure", "failure"]), (0, 1));
        assert_eq!(totals(&["failure", "success"]), (1, 0));
        assert_eq!(totals(&["success", "failure"]), (1, 0));
        assert_eq!(totals(&["failure", "success", "failure"]), (1, 0));
        assert_eq!(totals(&["success", "success"]), (1, 0));
        assert_eq!(totals(&["pending"]), (0, 0));
        assert_eq!(totals(&["pending", "success"]), (1, 0));
    }

    #[test]
    fn a_forced_or_late_pending_update_counts_as_the_failure_it_was_scored_as() {
        for update in ["forced", "late_pending"] {
            assert_eq!(totals(&[update]), (0, 1));
            assert_eq!(totals(&[update, "success"]), (1, 0));
            assert_eq!(totals(&[update, "failure"]), (0, 1));
        }
    }

    #[test]
    fn only_a_success_after_a_counted_failure_reverses_it() {
        assert_eq!(
            replay(&["failure", "success"]),
            [("failure", false), ("success", true)]
        );
        assert_eq!(
            replay(&["success", "failure"]),
            [("success", false), ("", false)]
        );
    }
}

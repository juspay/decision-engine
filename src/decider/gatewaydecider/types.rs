use crate::app::{get_tenant_app_state, TenantAppState};
use crate::decider::network_decider;
use crate::euclid::{ast::ValueType, types::RoutingRequest};
use crate::redis::feature::RedisCompressionConfigCombined;
use crate::types::country::country_iso::CountryISO2;
use crate::types::currency::Currency;
use crate::types::money::internal as ETMo;
use crate::types::order::udfs::UDFs;
use crate::types::payment_instrument::{InstrumentError, PaymentInstrument};
use crate::types::transaction::id as ETId;
use crate::types::txn_details::types::TxnObjectType;
use masking::{PeekInterface, Secret};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value as AValue;
use std::collections::HashMap as HMap;
use std::collections::HashMap;
use std::option::Option;
use std::string::String;
use std::vec::Vec;
use time::{OffsetDateTime, PrimitiveDateTime};
// use eulerhs::prelude::*;
// use eulerhs::language::MonadFlow;
// use juspay::extra::secret::SecretContext;
// use data::reflection::Given;
// use data::time::{UTCTime, LocalTime};
// use unsafe_coerce::unsafeCoerce;
use crate::decider::gatewaydecider::utils::mask_secret_option;
use crate::types::card as ETCa;
use crate::types::merchant as ETM;
use crate::types::merchant::id::MerchantId;
use crate::types::order as ETO;
use crate::types::order_metadata_v2 as ETOMV2;
use crate::types::txn_details::types as ETTD;
use crate::types::txn_offer_detail as ETTOD;
use crate::types::txn_offer_info as ETTOI;
// use utils::framework::capture as Capture;
use crate::types::gateway_routing_input as ETGRI;
// use eulerhs::language as L;
// use juspay::extra::parsing as Parsing;
use crate::types::customer as ETCu;
use diesel::sql_types;
use std::fmt;

// use utils::errors as Errors;
// use eulerhs::tenantredislayer as RC;

#[derive(Debug, Serialize, Deserialize)]
pub enum DeciderFilterName {
    GetFunctionalGateways,
    FilterFunctionalGatewaysForCurrency,
    FilterBySurcharge,
    FilterFunctionalGatewaysForBrand,
    FilterFunctionalGatewaysForAuthType,
    FilterFunctionalGatewaysForValidationType,
    FilterFunctionalGatewaysForEmi,
    FilterFunctionalGatewaysForTxnOfferDetails,
    FilterFunctionalGatewaysForPaymentMethod,
    FilterFunctionalGatewaysForTokenProvider,
    FilterFunctionalGatewaysForTxnOfferInfo,
    FilterFunctionalGatewaysForWallet,
    FilterFunctionalGatewaysForNbOnly,
    FilterFunctionalGatewaysForConsumerFinance,
    FilterFunctionalGatewaysForUpi,
    FilterFunctionalGatewaysForTxnType,
    FilterFunctionalGatewaysForTxnDetailType,
    FilterFunctionalGatewaysForReward,
    FilterFunctionalGatewaysForCash,
    FilterFunctionalGatewaysForSplitSettlement,
    FilterFunctionalGateways,
    FinalFunctionalGateways,
    FilterByPriorityLogic,
    PreferredGateway,
    FilterEnforcement,
    GatewayPriorityList,
    FilterFunctionalGatewaysForMerchantRequiredFlow,
    FilterGatewaysForMGASelectionIntegrity,
    FilterGatewaysForEMITenureSpecificGatewayCreds,
    FilterFunctionalGatewaysForReversePennyDrop,
    FilterFunctionalGatewaysForOTM,
    FilterFunctionalGatewaysForPixFlows,
}

impl fmt::Display for DeciderFilterName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GetFunctionalGateways => write!(f, "GetFunctionalGateways"),
            Self::FilterFunctionalGatewaysForCurrency => {
                write!(f, "FilterFunctionalGatewaysForCurrency")
            }
            Self::FilterBySurcharge => write!(f, "FilterBySurcharge"),
            Self::FilterFunctionalGatewaysForBrand => {
                write!(f, "FilterFunctionalGatewaysForBrand")
            }
            Self::FilterFunctionalGatewaysForAuthType => {
                write!(f, "FilterFunctionalGatewaysForAuthType")
            }
            Self::FilterFunctionalGatewaysForValidationType => {
                write!(f, "FilterFunctionalGatewaysForValidationType")
            }
            Self::FilterFunctionalGatewaysForEmi => {
                write!(f, "FilterFunctionalGatewaysForEmi")
            }
            Self::FilterFunctionalGatewaysForTxnOfferDetails => {
                write!(f, "FilterFunctionalGatewaysForTxnOfferDetails")
            }
            Self::FilterFunctionalGatewaysForPaymentMethod => {
                write!(f, "FilterFunctionalGatewaysForPaymentMethod")
            }
            Self::FilterFunctionalGatewaysForTokenProvider => {
                write!(f, "FilterFunctionalGatewaysForTokenProvider")
            }
            Self::FilterFunctionalGatewaysForTxnOfferInfo => {
                write!(f, "FilterFunctionalGatewaysForTxnOfferInfo")
            }
            Self::FilterFunctionalGatewaysForWallet => {
                write!(f, "FilterFunctionalGatewaysForWallet")
            }
            Self::FilterFunctionalGatewaysForNbOnly => {
                write!(f, "FilterFunctionalGatewaysForNbOnly")
            }
            Self::FilterFunctionalGatewaysForConsumerFinance => {
                write!(f, "FilterFunctionalGatewaysForConsumerFinance")
            }
            Self::FilterFunctionalGatewaysForUpi => {
                write!(f, "FilterFunctionalGatewaysForUpi")
            }
            Self::FilterFunctionalGatewaysForTxnType => {
                write!(f, "FilterFunctionalGatewaysForTxnType")
            }
            Self::FilterFunctionalGatewaysForTxnDetailType => {
                write!(f, "FilterFunctionalGatewaysForTxnDetailType")
            }
            Self::FilterFunctionalGatewaysForReward => {
                write!(f, "FilterFunctionalGatewaysForReward")
            }
            Self::FilterFunctionalGatewaysForCash => {
                write!(f, "FilterFunctionalGatewaysForCash")
            }
            Self::FilterFunctionalGatewaysForSplitSettlement => {
                write!(f, "FilterFunctionalGatewaysForSplitSettlement")
            }
            Self::FilterFunctionalGateways => write!(f, "FilterFunctionalGateways"),
            Self::FinalFunctionalGateways => write!(f, "FinalFunctionalGateways"),
            Self::FilterByPriorityLogic => write!(f, "FilterByPriorityLogic"),
            Self::PreferredGateway => write!(f, "PreferredGateway"),
            Self::FilterEnforcement => write!(f, "FilterEnforcement"),
            Self::GatewayPriorityList => write!(f, "GatewayPriorityList"),
            Self::FilterFunctionalGatewaysForMerchantRequiredFlow => {
                write!(f, "FilterFunctionalGatewaysForMerchantRequiredFlow")
            }
            Self::FilterGatewaysForMGASelectionIntegrity => {
                write!(f, "FilterGatewaysForMGASelectionIntegrity")
            }
            Self::FilterGatewaysForEMITenureSpecificGatewayCreds => {
                write!(f, "FilterGatewaysForEMITenureSpecificGatewayCreds")
            }
            Self::FilterFunctionalGatewaysForReversePennyDrop => {
                write!(f, "FilterFunctionalGatewaysForReversePennyDrop")
            }
            Self::FilterFunctionalGatewaysForOTM => {
                write!(f, "FilterFunctionalGatewaysForOTM")
            }
            Self::FilterFunctionalGatewaysForPixFlows => {
                write!(f, "FilterFunctionalGatewaysForPixFlows")
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum DeciderScoringName {
    UpdateScoreForIssuer,
    UpdateScoreForIsin,
    UpdateScoreForCardBrand,
    UpdateScoreWithHealth,
    UpdateScoreIfLastTxnFailure,
    UpdateScoreForOutage,
    ScoringByGatewayScoreBasedOnGlobalSuccessRate,
    UpdateGatewayScoreBasedOnSuccessRate,
    FinalScoring,
    GetScoreWithPriority,
    GetCachedScoresBasedOnSuccessRate,
    GetCachedScoresBasedOnSrV3,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DetailedGatewayScoringType {
    EliminationPenalise,
    EliminationReward,
    Srv2Penalise,
    Srv2Reward,
    Srv3Penalise,
    Srv3Reward,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RoutingFlowType {
    EliminationFlow,
    Srv2Flow,
    Srv3Flow,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScoreUpdateStatus {
    Penalised,
    Rewarded,
    NotInitiated,
}

pub type GatewayScoreMap = HMap<String, f64>;
pub type GatewayList = Vec<String>;
pub type GatewayReferenceIdMap = HMap<Gateway, Option<String>>;
pub type GatewayRedisKeyMap = HMap<Gateway, RedisKey>;
pub type Gateway = String;
pub type RedisKey = String;

#[derive(Debug, Serialize, Deserialize)]
pub struct GBESV2Metadata {
    pub supported_networks: Option<Vec<NETWORK>>,
}

/// Enum representing different network types.
#[derive(
    Debug,
    Clone,
    Serialize,
    Deserialize,
    Eq,
    Hash,
    PartialEq,
    diesel::AsExpression,
    diesel::FromSqlRow,
    strum::EnumString,
    strum::Display,
)]
#[diesel(sql_type = sql_types::Text)]
pub enum NETWORK {
    #[serde(alias = "visa", alias = "Visa")]
    VISA,
    #[serde(alias = "amex", alias = "Amex")]
    AMEX,
    #[serde(alias = "dinersclub", alias = "DinersClub")]
    DINERS,
    #[serde(alias = "rupay", alias = "RuPay")]
    RUPAY,
    #[serde(alias = "mastercard", alias = "Mastercard")]
    MASTERCARD,
    #[serde(alias = "star", alias = "Star")]
    STAR,
    #[serde(alias = "pulse", alias = "Pulse")]
    PULSE,
    #[serde(alias = "accel", alias = "Accel")]
    ACCEL,
    #[serde(alias = "nyce", alias = "Nyce")]
    NYCE,
}

#[cfg(feature = "mysql")]
crate::impl_to_sql_from_sql_text_mysql!(NETWORK);
#[cfg(feature = "postgres")]
crate::impl_to_sql_from_sql_text_pg!(NETWORK);

#[derive(Debug, Serialize, Deserialize)]
pub struct GatewayScoringTypeLogData {
    pub dateCreated: String,
    pub score_type: DetailedGatewayScoringType,
}

#[derive(Debug)]
pub struct GatewayScoringTypeLog {
    pub data: AValue,
}

impl Serialize for GatewayScoringTypeLog {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut state = serializer.serialize_struct("GatewayScoringTypeLog", 1)?;
        state.serialize_field("data", &self.data)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for GatewayScoringTypeLog {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let data = deserializer.deserialize_struct(
            "GatewayScoringTypeLog",
            &["data"],
            GatewayScoringTypeLogVisitor,
        )?;
        Ok(Self { data })
    }
}

struct GatewayScoringTypeLogVisitor;

impl<'de> serde::de::Visitor<'de> for GatewayScoringTypeLogVisitor {
    type Value = AValue;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("struct GatewayScoringTypeLog")
    }

    fn visit_map<V>(self, mut map: V) -> Result<AValue, V::Error>
    where
        V: serde::de::MapAccess<'de>,
    {
        let mut data = None;
        while let Some(key) = map.next_key()? {
            match key {
                "data" => {
                    if data.is_some() {
                        return Err(serde::de::Error::duplicate_field("data"));
                    }
                    data = Some(map.next_value()?);
                }
                _ => {
                    let _: serde::de::IgnoredAny = map.next_value()?;
                }
            }
        }
        let data = data.ok_or_else(|| serde::de::Error::missing_field("data"))?;
        Ok(data)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SRMetricLogData {
    #[serde(rename = "gateway_after_evaluation")]
    pub gatewayAfterEvaluation: Option<String>,
    #[serde(rename = "gateway_before_evaluation")]
    pub gatewayBeforeEvaluation: Option<String>,
    #[serde(rename = "merchant_gateway_score")]
    pub merchantGatewayScore: Option<AValue>,
    #[serde(rename = "downtime_status")]
    pub downtimeStatus: Vec<String>,
    #[serde(rename = "date_created")]
    pub dateCreated: String,
    #[serde(rename = "gateway_before_downtime_evaluation")]
    pub gatewayBeforeDowntimeEvaluation: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DeciderGatewayWiseSuccessRateBasedRoutingInput {
    pub gateway: String,
    #[serde(rename = "elimination_threshold")]
    pub eliminationThreshold: Option<f64>,
    #[serde(rename = "elimination_max_count_threshold")]
    pub eliminationMaxCountThreshold: Option<i64>,
    #[serde(rename = "selection_max_count_threshold")]
    pub selectionMaxCountThreshold: Option<i64>,
    #[serde(rename = "soft_txn_reset_count")]
    pub softTxnResetCount: Option<i64>,
    #[serde(rename = "gateway_level_elimination_threshold")]
    pub gatewayLevelEliminationThreshold: Option<f64>,
    #[serde(rename = "elimination_level")]
    pub eliminationLevel: Option<ETGRI::EliminationLevel>,
    #[serde(rename = "current_score")]
    pub currentScore: Option<f64>,
    #[serde(rename = "last_reset_time_stamp")]
    pub lastResetTimeStamp: Option<i64>,
}

pub fn transform_gateway_wise_success_rate_based_routing(
    gateway_wise_success_rate_input: &ETGRI::GatewayWiseSuccessRateBasedRoutingInput,
) -> DeciderGatewayWiseSuccessRateBasedRoutingInput {
    DeciderGatewayWiseSuccessRateBasedRoutingInput {
        gateway: gateway_wise_success_rate_input.gateway.clone(),
        eliminationThreshold: gateway_wise_success_rate_input.eliminationThreshold,
        eliminationMaxCountThreshold: gateway_wise_success_rate_input.eliminationMaxCountThreshold,
        selectionMaxCountThreshold: gateway_wise_success_rate_input.selectionMaxCountThreshold,
        softTxnResetCount: gateway_wise_success_rate_input.softTxnResetCount,
        gatewayLevelEliminationThreshold: gateway_wise_success_rate_input
            .gatewayLevelEliminationThreshold,
        eliminationLevel: gateway_wise_success_rate_input.eliminationLevel.clone(),
        currentScore: gateway_wise_success_rate_input.currentScore,
        lastResetTimeStamp: gateway_wise_success_rate_input.lastResetTimeStamp,
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DeciderApproachLogData {
    pub decided_gateway: Option<String>,
    pub routing_approach: GatewayDeciderApproach,
    pub gateway_before_downtime_evaluation: Option<String>,
    pub elimination_level_info: String,
    pub isPrimary_approach: Option<bool>,
    pub functional_gateways_before_scoring_flow: Vec<String>,
    pub experimentTag: Option<String>,
    pub dateCreated: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MessageFormat {
    pub model: String,
    pub log_type: String,
    pub payment_method: String,
    pub payment_method_type: String,
    #[serde(serialize_with = "mask_secret_option")]
    pub payment_source: Option<Secret<String>>,
    pub source_object: Option<String>,
    pub txn_detail_id: ETTD::TxnDetailId,
    pub stage: String,
    pub merchant_id: String,
    pub txn_uuid: String,
    pub order_id: String,
    pub card_type: String,
    pub auth_type: Option<String>,
    pub bank_code: Option<String>,
    pub x_request_id: Option<String>,
    #[serde(rename = "data")]
    pub log_data: AValue,
    pub udf_consumed: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectionScoreInfo {
    pub gateway: String,
    #[serde(rename = "current_score")]
    pub currentScore: f64,
    #[serde(rename = "score_scope")]
    pub scoreScope: String,
    #[serde(rename = "selection_merchant_txn_count_threshold")]
    pub selectionMerchantTxnCountThreshold: i64,
    #[serde(rename = "selection_max_count_threshold")]
    pub selectionMaxCountThreshold: Option<i64>,
    #[serde(rename = "transaction_count")]
    pub transactionCount: Option<i64>,
    #[serde(rename = "elimination_level")]
    pub eliminationLevel: Option<ETGRI::EliminationLevel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeciderState {
    pub functionalGateways: Vec<String>,
    pub metadata: Option<HMap<String, String>>,
    pub mgas: Option<Vec<ETM::merchant_gateway_account::MerchantGatewayAccount>>,
    pub cardBrand: Option<String>,
    pub gwScoreMap: GatewayScoreMap,
    pub debugFilterList: DebugFilterList,
    pub debugScoringList: DebugScoringList,
    pub selectionScoreMetricInfo: Vec<SelectionScoreInfo>,
    pub merchantSRScores: Vec<ETGRI::GatewayWiseSuccessRateBasedRoutingInput>,
    pub resetGatewayList: Vec<String>,
    pub srMetricLogData: SRMetricLogData,
    pub gwDeciderApproach: GatewayDeciderApproach,
    pub srElminiationApproachInfo: Vec<String>,
    pub allMgas: Option<Vec<ETM::merchant_gateway_account::MerchantGatewayAccount>>,
    pub paymentFlowList: Vec<String>,
    pub internalMetaData: Option<InternalMetadata>,
    pub topGatewayBeforeSRDowntimeEvaluation: Option<String>,
    pub isOptimizedBasedOnSRMetricEnabled: bool,
    pub isSrV3MetricEnabled: bool,
    pub isPrimaryGateway: Option<bool>,
    pub experiment_tag: Option<String>,
    pub reset_approach: ResetApproach,
    pub routing_dimension: Option<String>,
    pub routing_dimension_level: Option<String>,
    pub isScheduledOutage: bool,
    pub is_dynamic_mga_enabled: bool,
    pub outage_dimension: Option<String>,
    pub elimination_dimension: Option<String>,
    pub sr_gateway_scores: Option<Vec<GatewayScore>>,
    pub elimination_scores: Option<Vec<GatewayScore>>,
    pub srv3_bucket_size: Option<i32>,
    pub sr_v3_hedging_percent: Option<f64>,
    pub gateway_reference_id: Option<String>,
    pub gateway_scoring_data: GatewayScoringData,
    /// SR config overrides injected by an active SR Config Tuning A/B test for the variant arm.
    /// Applied at routing time: hedging_percent overrides explore-exploit, elimination_threshold
    /// overrides the merchant's elimination rule. Absent for control arm and non-tuning experiments.
    pub ab_test_sr_override: Option<crate::euclid::types::SrConfigOverride>,
    pub multi_objective_info: Option<super::multi_objective::MultiObjectiveInfo>,
    /// Why the volume-commitment nudge did or did not move this payment.
    pub volume_steer_info: Option<super::volume_commitment::VolumeSteerInfo>,
}

pub fn initial_decider_state(date_created: String) -> DeciderState {
    DeciderState {
        functionalGateways: vec![],
        metadata: None,
        mgas: None,
        cardBrand: None,
        gwScoreMap: HMap::new(),
        debugFilterList: vec![],
        debugScoringList: vec![],
        selectionScoreMetricInfo: vec![],
        merchantSRScores: vec![],
        resetGatewayList: vec![],
        srMetricLogData: SRMetricLogData {
            gatewayAfterEvaluation: None,
            gatewayBeforeEvaluation: None,
            merchantGatewayScore: None,
            downtimeStatus: vec![],
            dateCreated: date_created,
            gatewayBeforeDowntimeEvaluation: None,
        },
        gwDeciderApproach: GatewayDeciderApproach::None,
        srElminiationApproachInfo: vec![],
        allMgas: None,
        paymentFlowList: vec![],
        internalMetaData: None,
        topGatewayBeforeSRDowntimeEvaluation: None,
        isOptimizedBasedOnSRMetricEnabled: false,
        isSrV3MetricEnabled: false,
        isPrimaryGateway: Some(true),
        experiment_tag: None,
        reset_approach: ResetApproach::NoReset,
        routing_dimension: None,
        routing_dimension_level: None,
        isScheduledOutage: false,
        is_dynamic_mga_enabled: false,
        outage_dimension: None,
        elimination_dimension: None,
        sr_gateway_scores: None,
        elimination_scores: None,
        srv3_bucket_size: None,
        sr_v3_hedging_percent: None,
        gateway_reference_id: None,
        multi_objective_info: None,
        volume_steer_info: None,
        gateway_scoring_data: GatewayScoringData {
            merchantId: String::new(),
            instrument: PaymentInstrument::default(),
            orderType: String::new(),
            cardType: None,
            bankCode: None,
            authType: None,
            paymentSource: None,
            isPaymentSourceEnabledForSrRouting: false,
            isAuthLevelEnabledForSrRouting: false,
            isBankLevelEnabledForSrRouting: false,
            isGriEnabledForElimination: false,
            isGriEnabledForSrRouting: false,
            routingApproach: None,
            dateCreated: OffsetDateTime::now_utc(),
            eliminationEnabled: false,
            cardIsIn: None,
            cardSwitchProvider: None,
            currency: None,
            country: None,
            is_legacy_decider_flow: true,
            udfs: None,
            udfs_consumed_for_routing: None,
            gatewayReferenceId: None,
            eligibleConnectors: None,
        },
        ab_test_sr_override: None,
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct GatewayScoringData {
    pub merchantId: String,
    /// Stored as `paymentMethod` and `paymentMethodType`, in the standard meaning.
    #[serde(flatten)]
    pub instrument: crate::types::payment_instrument::PaymentInstrument,
    pub orderType: String,
    pub cardType: Option<String>,
    pub bankCode: Option<String>,
    pub authType: Option<String>,
    #[serde(serialize_with = "mask_secret_option")]
    pub paymentSource: Option<Secret<String>>,
    pub isPaymentSourceEnabledForSrRouting: bool,
    pub isAuthLevelEnabledForSrRouting: bool,
    pub isBankLevelEnabledForSrRouting: bool,
    pub isGriEnabledForElimination: bool,
    pub isGriEnabledForSrRouting: bool,
    pub routingApproach: Option<String>,
    pub dateCreated: OffsetDateTime,
    pub eliminationEnabled: bool,
    pub cardIsIn: Option<String>,
    pub cardSwitchProvider: Option<String>,
    pub currency: Option<Currency>,
    pub country: Option<CountryISO2>,
    pub is_legacy_decider_flow: bool,
    pub gatewayReferenceId: Option<String>,
    pub udfs: Option<UDFs>,
    pub udfs_consumed_for_routing: Option<String>,
    /// Connectors `/decide` found eligible (`connector:mca`), the smart-retry candidates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eligibleConnectors: Option<Vec<String>>,
}

impl GatewayScoringData {
    pub fn get_payment_source(&self) -> String {
        self.paymentSource
            .as_ref()
            .map(|s| s.peek().to_string())
            .unwrap_or_default()
    }
}

/// Lets V2 leave `false` flags out of the stored JSON.
fn is_false(value: &bool) -> bool {
    !*value
}

/// Lets V2 leave out UDFs that are missing or empty.
fn is_empty_udfs(udfs: &Option<UDFs>) -> bool {
    udfs.as_ref().is_none_or(|udfs| udfs.0.is_empty())
}

/// Stores `dateCreated` as i64 Unix millis, readable by the untagged [`StoredGatewayScoringData`].
mod unix_millis {
    use serde::{Deserialize, Deserializer, Serializer};
    use time::OffsetDateTime;

    // Writes the time as whole milliseconds.
    pub fn serialize<S: Serializer>(
        value: &OffsetDateTime,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let millis = value.unix_timestamp_nanos() / 1_000_000;
        serializer.serialize_i64(i64::try_from(millis).map_err(serde::ser::Error::custom)?)
    }

    // Reads whole milliseconds back into a time.
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<OffsetDateTime, D::Error> {
        let millis = i64::deserialize(deserializer)?;
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * 1_000_000)
            .map_err(serde::de::Error::custom)
    }
}

/// Compact [`GatewayScoringData`] for Redis: no empty or unread fields, millis `dateCreated`.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct GatewayScoringDataV2 {
    pub merchantId: String,
    /// Stored as `paymentMethod` and `paymentMethodType`, in the standard meaning.
    #[serde(flatten)]
    pub instrument: crate::types::payment_instrument::PaymentInstrument,
    pub orderType: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cardType: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bankCode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authType: Option<String>,
    #[serde(
        default,
        serialize_with = "mask_secret_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub paymentSource: Option<Secret<String>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub isPaymentSourceEnabledForSrRouting: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub isAuthLevelEnabledForSrRouting: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub isBankLevelEnabledForSrRouting: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub isGriEnabledForElimination: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub isGriEnabledForSrRouting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routingApproach: Option<String>,
    #[serde(with = "unix_millis")]
    pub dateCreated: OffsetDateTime,
    #[serde(default, skip_serializing_if = "is_false")]
    pub eliminationEnabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cardIsIn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cardSwitchProvider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<CountryISO2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gatewayReferenceId: Option<String>,
    #[serde(default, skip_serializing_if = "is_empty_udfs")]
    pub udfs: Option<UDFs>,
    /// Connectors `/decide` found eligible; omitted when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eligibleConnectors: Option<Vec<String>>,
}

// Full scoring data to the compact form `flow_new` writes.
impl From<GatewayScoringData> for GatewayScoringDataV2 {
    fn from(data: GatewayScoringData) -> Self {
        Self {
            merchantId: data.merchantId,
            instrument: data.instrument,
            orderType: data.orderType,
            cardType: data.cardType,
            bankCode: data.bankCode,
            authType: data.authType,
            paymentSource: data.paymentSource,
            isPaymentSourceEnabledForSrRouting: data.isPaymentSourceEnabledForSrRouting,
            isAuthLevelEnabledForSrRouting: data.isAuthLevelEnabledForSrRouting,
            isBankLevelEnabledForSrRouting: data.isBankLevelEnabledForSrRouting,
            isGriEnabledForElimination: data.isGriEnabledForElimination,
            isGriEnabledForSrRouting: data.isGriEnabledForSrRouting,
            routingApproach: data.routingApproach,
            dateCreated: data.dateCreated,
            eliminationEnabled: data.eliminationEnabled,
            cardIsIn: data.cardIsIn,
            cardSwitchProvider: data.cardSwitchProvider,
            currency: data.currency,
            country: data.country,
            gatewayReferenceId: data.gatewayReferenceId,
            udfs: data.udfs,
            eligibleConnectors: data.eligibleConnectors.filter(|list| !list.is_empty()),
        }
    }
}

// Compact form back to full scoring data, with the dropped fields at their defaults.
impl From<GatewayScoringDataV2> for GatewayScoringData {
    fn from(data: GatewayScoringDataV2) -> Self {
        Self {
            merchantId: data.merchantId,
            instrument: data.instrument,
            orderType: data.orderType,
            cardType: data.cardType,
            bankCode: data.bankCode,
            authType: data.authType,
            paymentSource: data.paymentSource,
            isPaymentSourceEnabledForSrRouting: data.isPaymentSourceEnabledForSrRouting,
            isAuthLevelEnabledForSrRouting: data.isAuthLevelEnabledForSrRouting,
            isBankLevelEnabledForSrRouting: data.isBankLevelEnabledForSrRouting,
            isGriEnabledForElimination: data.isGriEnabledForElimination,
            isGriEnabledForSrRouting: data.isGriEnabledForSrRouting,
            routingApproach: data.routingApproach,
            dateCreated: data.dateCreated,
            eliminationEnabled: data.eliminationEnabled,
            cardIsIn: data.cardIsIn,
            cardSwitchProvider: data.cardSwitchProvider,
            currency: data.currency,
            country: data.country,
            is_legacy_decider_flow: false,
            gatewayReferenceId: data.gatewayReferenceId,
            // flow_new always wrote UDFs, empty when the order had none.
            udfs: Some(data.udfs.unwrap_or_else(|| UDFs(HashMap::new()))),
            udfs_consumed_for_routing: None,
            eligibleConnectors: data.eligibleConnectors,
        }
    }
}

/// A scoring context read from Redis: V1 (old, full) is tried first, then V2 (compact).
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum StoredGatewayScoringData {
    V1(GatewayScoringData),
    V2(GatewayScoringDataV2),
}

// Either stored form as the scoring data `/update-gateway-score` works with.
impl From<StoredGatewayScoringData> for GatewayScoringData {
    fn from(stored: StoredGatewayScoringData) -> Self {
        match stored {
            StoredGatewayScoringData::V2(data) => data.into(),
            StoredGatewayScoringData::V1(data) => data,
        }
    }
}

#[derive(Debug)]
#[allow(dead_code)]
pub struct MetricsStreamKeyShard(String, i32);

#[derive(Debug)]
#[allow(dead_code)]
pub struct MetricsStreamKey(String);

// # TODO - Implement RedisKey for MetricsStreamKeyShard
// impl RC::RedisKey for MetricsStreamKeyShard {
//     fn get_key(&self) -> String {
//         let MetricsStreamKeyShard(txnUuid, shardNumber) = self;
//         let slot = unsafe { std::mem::transmute::<_, u16>(L::key_to_slot(txnUuid.as_bytes())) };
//         let shardStream = slot % (*shardNumber as u16);
//         format!("routing_etl{{shard-{}}}", shardStream)
//     }
// }

// impl RC::RedisKey for MetricsStreamKey {
//     fn get_key(&self) -> String {
//         self.0.clone()
//     }
// }

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScoreKeyType {
    EliminationGlobalKey,
    EliminationMerchantKey,
    OutageGlobalKey,
    OutageMerchantKey,
    SrV2Key,
    SrV3Key,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GatewayDeciderApproach {
    SrSelection,
    SrSelectionV2Routing,
    SrSelectionV3Routing,
    PriorityLogic,
    Default,
    None,
    MerchantPreference,
    PlAllDowntimeRouting,
    PlDowntimeRouting,
    PlGlobalDowntimeRouting,
    SrV2AllDowntimeRouting,
    SrV2DowntimeRouting,
    SrV2GlobalDowntimeRouting,
    SrV2Hedging,
    SrV2AllDowntimeHedging,
    SrV2DowntimeHedging,
    SrV2GlobalDowntimeHedging,
    SrV3AllDowntimeRouting,
    SrV3DowntimeRouting,
    SrV3GlobalDowntimeRouting,
    SrV3Hedging,
    SrV3AllDowntimeHedging,
    SrV3DowntimeHedging,
    SrV3GlobalDowntimeHedging,
    NtwBasedRouting,
    AbTestStaticAlgorithm,
    SrSelectionMultiObjective,
    /// A volume-contract nudge moved the payment off the SR head — the volume-driven sibling of
    /// [`Self::SrSelectionMultiObjective`].
    SrSelectionVolumeCommitment,
    PreferredConnectorRouting,
    PreferredConnectorAllDowntimeRouting,
    PreferredConnectorDowntimeRouting,
    PreferredConnectorGlobalDowntimeRouting,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DownTime {
    AllDowntime,
    GlobalDowntime,
    Downtime,
    NoDowntime,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResetApproach {
    EliminationReset,
    Srv2Reset,
    Srv3Reset,
    NoReset,
    Srv2EliminationReset,
    Srv3EliminationReset,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RankingAlgorithm {
    SrBasedRouting,
    PlBasedRouting,
    NtwBasedRouting,
    NtwSrHybridRouting,
}

impl fmt::Display for RankingAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SrBasedRouting => write!(f, "SR_BASED_ROUTING"),
            Self::PlBasedRouting => write!(f, "PL_BASED_ROUTING"),
            Self::NtwBasedRouting => write!(f, "NTW_BASED_ROUTING"),
            Self::NtwSrHybridRouting => write!(f, "NTW_SR_HYBRID_ROUTING"),
        }
    }
}

impl GatewayDeciderApproach {
    pub fn is_hedging(&self) -> bool {
        matches!(
            self,
            Self::SrV2Hedging
                | Self::SrV2AllDowntimeHedging
                | Self::SrV2DowntimeHedging
                | Self::SrV2GlobalDowntimeHedging
                | Self::SrV3Hedging
                | Self::SrV3AllDowntimeHedging
                | Self::SrV3DowntimeHedging
                | Self::SrV3GlobalDowntimeHedging
        )
    }
}

// pub type DeciderFlow<R> = for<'a> fn(&'a mut (dyn MonadFlow + 'a)) -> ReaderT<DeciderParams, StateT<DeciderState, &'a mut (dyn MonadFlow + 'a)>, R>;

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiDeciderRequest {
    pub orderReference: ApiOrderReference,
    pub orderMetadata: ApiOrderMetadataV2,
    pub txnDetail: ApiTxnDetail,
    pub txnCardInfo: ApiTxnCardInfo,
    pub card_token: Option<Secret<String>>,
    pub txn_type: Option<String>,
    pub should_create_mandate: Option<bool>,
    pub enforce_gateway_list: Option<Vec<AValue>>,
    pub priority_logic_script: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiMerchantAccount {
    pub id: i64,
    pub merchantId: String,
    pub city: Option<String>,
    pub officeLine2: Option<String>,
    pub officeLine1: Option<String>,
    pub merchantZip: Option<String>,
    pub contactPersonPrimary: Option<String>,
    pub mobile: Option<String>,
    pub country: Option<String>,
    pub website: Option<String>,
    pub contactPersonEmail: Option<String>,
    pub resellerId: Option<String>,
    pub enableSendingCardIsin: Option<bool>,
    pub returnUrl: Option<String>,
    pub merchantName: Option<String>,
    pub realModeOnly: bool,
    pub autoRefundConflictTransactions: Option<bool>,
    pub autoRefundMultipleChargedTransactions: bool,
    pub autoRefundConflictThresholdInMins: Option<i32>,
    pub enableSaveCardBeforeAuth: Option<bool>,
    pub webHookAPIVersion: Option<String>,
    pub webHookURL: Option<String>,
    pub lockerId: Option<String>,
    pub gatewayDecidedByHealthEnabled: Option<bool>,
    pub gatewayPriority: Option<String>,
    pub gatewayPriorityLogic: String,
    pub useCodeForGatewayPriority: bool,
    pub enableTransactionFilter: Option<bool>,
    pub enabledInstantRefund: bool,
    pub cardEncodingKey: Option<Secret<String>>,
    pub shouldAddSurcharge: Option<bool>,
    pub enableGatewayReferenceIdBasedRouting: Option<bool>,
    pub enableSuccessRateBasedGatewayElimination: bool,
    pub gatewaySuccessRateBasedDeciderInput: String,
    pub gatewaySuccessRateBasedOutageInput: String,
    pub secondaryMerchantAccountId: Option<i64>,
    pub internalHashKey: Option<Secret<String>>,
    pub tokenLockerId: Option<String>,
    pub executeMandateAutoRetryEnabled: Option<bool>,
    pub autoRevokeMandate: Option<bool>,
    pub mandateRetryConfig: Option<String>,
    pub fingerprintOnTokenize: Option<bool>,
    pub mustUseGivenOrderIdForTxn: Option<bool>,
    pub externalMetadata: Option<String>,
    pub internalMetadata: Option<String>,
    pub userId: Option<i64>,
    pub installmentEnabled: Option<bool>,
    pub basiliskKeyId: Option<String>,
    pub encryptionKeyIds: Option<String>,
    pub tenantAccountId: Option<String>,
    pub priorityLogicConfig: Option<String>,
}

// #TODO - Implement A::FromJSON and A::ToJSON for ApiMerchantAccount
// impl A::FromJSON for ApiMerchantAccount {
//     fn parse_json(value: A::Value) -> Result<Self, A::Error> {
//         A::generic_parse_json(A::default_options().field_label_modifier(|x| if x == "merchantZip" { "zip" } else { x }), value)
//     }
// }

// impl A::ToJSON for ApiMerchantAccount {
//     fn to_json(&self) -> A::Value {
//         A::generic_to_json(A::default_options().field_label_modifier(|x| if x == "merchantZip" { "zip" } else { x }), self)
//     }
// }

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiTxnDetail {
    pub id: Option<String>,
    pub version: i64,
    pub errorMessage: Option<String>,
    pub orderId: String,
    pub status: String,
    pub txnId: String,
    pub txnType: String,
    pub dateCreated: Option<OffsetDateTime>,
    pub lastModified: Option<OffsetDateTime>,
    pub successResponseId: Option<String>,
    pub txnMode: Option<String>,
    pub addToLocker: Option<bool>,
    pub merchantId: Option<String>,
    pub bankErrorCode: Option<String>,
    pub bankErrorMessage: Option<String>,
    pub gateway: Option<String>,
    pub expressCheckout: Option<bool>,
    pub redirect: Option<bool>,
    pub gatewayPayload: Option<String>,
    pub isEmi: Option<bool>,
    pub emiBank: Option<String>,
    pub emiTenure: Option<i32>,
    pub username: Option<String>,
    pub txnUuid: Option<String>,
    pub merchantGatewayAccountId: Option<i64>,
    pub txnAmount: Option<f64>,
    pub txnObjectType: Option<String>,
    pub sourceObject: Option<String>,
    pub sourceObjectId: Option<String>,
    pub currency: Option<String>,
    pub country: Option<String>,
    pub netAmount: Option<f64>,
    pub surchargeAmount: Option<f64>,
    pub taxAmount: Option<f64>,
    pub internalMetadata: Option<String>,
    pub metadata: Option<String>,
    pub txnFlowType: Option<String>,
    pub txnFlowSubType: Option<String>,
    pub offerDeductionAmount: Option<f64>,
    pub txnLinkUuid: Option<String>,
    pub internalTrackingInfo: Option<String>,
    pub responseCode: Option<String>,
    pub responseMessage: Option<String>,
    pub compactPgResponse: Option<String>,
    pub partitionKey: Option<PrimitiveDateTime>,
    pub paymentMethodSubDetail: Option<String>,
    pub txnAmountBreakup: Option<String>,
}

// #TODO - Implement A::FromJSON and A::ToJSON for ApiTxnDetail

// impl A::FromJSON for ApiTxnDetail {
//     fn parse_json(value: A::Value) -> Result<Self, A::Error> {
//         A::generic_parse_json(A::default_options().field_label_modifier(|x| if x == "txnType" { "type" } else { x }), value)
//     }
// }

// impl A::ToJSON for ApiTxnDetail {
//     fn to_json(&self) -> A::Value {
//         A::generic_to_json(A::default_options().field_label_modifier(|x| if x == "txnType" { "type" } else { x }), self)
//     }
// }

// impl Capture::Requireable for ApiTxnDetail {
//     fn from_url() -> Result<Self, Capture::Error> {
//         Err(Capture::CustomError("fromURL instance for ApiTxnDetail not implemented".to_string()))
//     }

//     fn from_json(value: A::Value) -> Result<Self, Capture::Error> {
//         match A::from_json(value) {
//             Ok(a) => Ok(a),
//             Err(err) => Err(Capture::CustomError(err.to_string())),
//         }
//     }
// }

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiOrderMetadataV2 {
    pub id: Option<String>,
    pub browser: Option<String>,
    pub browserVersion: Option<String>,
    pub dateCreated: OffsetDateTime,
    pub device: Option<String>,
    pub lastUpdated: OffsetDateTime,
    pub metadata: Option<HMap<String, AValue>>,
    pub mobile: Option<bool>,
    pub operatingSystem: Option<String>,
    pub orderReferenceId: String,
    pub ipAddress: Option<String>,
    pub referer: Option<String>,
    pub userAgent: Option<String>,
    pub partitionKey: Option<PrimitiveDateTime>,
}

// #TODO - Implement A::FromJSON and A::ToJSON for ApiOrderMetadataV2
// impl Capture::Requireable for ApiOrderMetadataV2 {
//     fn from_url() -> Result<Self, Capture::Error> {
//         Err(Capture::CustomError("fromURL instance for ApiOrderMetadataV2 not implemented".to_string()))
//     }

//     fn from_json(value: A::Value) -> Result<Self, Capture::Error> {
//         match A::from_json(value) {
//             Ok(a) => Ok(a),
//             Err(err) => Err(Capture::CustomError(err.to_string())),
//         }
//     }
// }

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiTxnCardInfo {
    pub id: Option<String>,
    pub txnId: String,
    pub cardIsin: Option<String>,
    pub cardIssuerBankName: Option<String>,
    pub cardExpYear: Option<String>,
    pub cardExpMonth: Option<String>,
    pub cardSwitchProvider: Option<String>,
    pub cardType: Option<String>,
    pub cardLastFourDigits: Option<String>,
    pub nameOnCard: Option<String>,
    pub cardFingerprint: Option<String>,
    pub cardReferenceId: Option<String>,
    pub txnDetailId: Option<String>,
    pub dateCreated: Option<OffsetDateTime>,
    pub paymentMethodType: Option<String>,
    pub paymentMethod: Option<String>,
    pub cardGlobalFingerprint: Option<String>,
    #[serde(serialize_with = "mask_secret_option")]
    pub paymentSource: Option<Secret<String>>,
    pub authType: Option<String>,
    pub partitionKey: Option<PrimitiveDateTime>,
}

// #TODO - Implement A::FromJSON and A::ToJSON for ApiTxnCardInfo
// impl Capture::Requireable for ApiTxnCardInfo {
//     fn from_url() -> Result<Self, Capture::Error> {
//         Err(Capture::CustomError("fromURL instance for ApiTxnCardInfo not implemented".to_string()))
//     }

//     fn from_json(value: A::Value) -> Result<Self, Capture::Error> {
//         match A::from_json(value) {
//             Ok(a) => Ok(a),
//             Err(err) => Err(Capture::CustomError(err.to_string())),
//         }
//     }
// }

/// The legacy decider request carries its merchant in three places; all of them must agree with
/// the session.
#[derive(Debug, Serialize, Deserialize, Clone, crate::auth::MerchantScoped)]
pub struct DomainDeciderRequest {
    #[merchant]
    pub orderReference: ETO::Order,
    pub orderMetadata: ETOMV2::OrderMetadataV2,
    #[merchant]
    pub txnDetail: ETTD::TxnDetail,
    pub txnOfferDetails: Option<Vec<ETTOD::TxnOfferDetail>>,
    pub txnCardInfo: ETCa::txn_card_info::TxnCardInfo,
    #[merchant]
    pub merchantAccount: ETM::merchant_account::MerchantAccount,
    pub cardToken: Option<Secret<String>>,
    pub txnType: Option<String>,
    pub shouldCreateMandate: Option<bool>,
    pub enforceGatewayList: Option<Vec<String>>,
    pub priorityLogicOutput: Option<GatewayPriorityLogicOutput>,
    pub priorityLogicScript: Option<String>,
    pub isEdccApplied: Option<bool>,
    pub shouldConsumeResult: Option<bool>,
}

// impl Given<SecretContext> for DomainDeciderRequest {}
#[derive(Debug, Clone, Serialize, Deserialize, crate::auth::MerchantScoped)]
#[serde(rename_all = "camelCase")]
pub struct DomainDeciderRequestForApiCallV2 {
    pub payment_info: PaymentInfo,
    #[merchant]
    pub merchant_id: String,
    pub eligible_gateway_list: Option<Vec<String>>,
    pub ranking_algorithm: Option<RankingAlgorithm>,
    pub elimination_enabled: Option<bool>,
    #[serde(default)]
    pub enable_multi_objective: Option<bool>,
}

pub fn deserialize_optional_udfs_to_hashmap<'de, D>(
    deserializer: D,
) -> Result<Option<UDFs>, D::Error>
where
    D: Deserializer<'de>,
{
    // First try to deserialize as Option<Vec<Option<String>>>
    let opt_raw_vec: Option<Vec<Option<String>>> = Option::deserialize(deserializer)?;

    match opt_raw_vec {
        None => Ok(None),
        Some(raw_vec) => {
            // Convert the Vec<Option<String>> to a HashMap<i32, String>
            let hashmap: HashMap<i32, String> = raw_vec
                .into_iter()
                .enumerate()
                .filter_map(|(index, value)| value.map(|v| (index as i32, v)))
                .collect();

            Ok(Some(UDFs(hashmap)))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentInfo {
    payment_id: String,
    pub amount: f64,
    currency: Currency,
    country: Option<CountryISO2>,
    customer_id: Option<ETCu::CustomerId>,
    #[serde(default, deserialize_with = "deserialize_optional_udfs_to_hashmap")]
    udfs: Option<UDFs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_connectors: Option<Vec<String>>,
    payment_type: TxnObjectType,
    pub metadata: Option<String>,
    internal_metadata: Option<String>,
    is_emi: Option<bool>,
    emi_bank: Option<String>,
    emi_tenure: Option<i32>,
    payment_method_type: String,
    payment_method: String,
    payment_source: Option<Secret<String>>,
    auth_type: Option<ETCa::txn_card_info::AuthType>,
    card_issuer_bank_name: Option<String>,
    pub card_isin: Option<String>,
    card_type: Option<ETCa::card_type::CardType>,
    card_switch_provider: Option<String>,
    #[serde(default)]
    card_program: Option<String>,
    #[serde(default)]
    card_issuer_country: Option<String>,
    /// Acceptance channel: `ecom` / `pos` / `contactless`. Feeds the in-house category predictor
    /// (the strongest signal between online and in-person interchange categories). Optional.
    #[serde(default, rename = "channel")]
    channel: Option<String>,
}

fn routing_param_text(request: &RoutingRequest, key: &str) -> Option<String> {
    request.parameters.get(key).and_then(|value| match value {
        Some(ValueType::EnumVariant(value))
        | Some(ValueType::StrValue(value))
        | Some(ValueType::GlobalRef(value)) => Some(value.clone()),
        Some(ValueType::MetadataVariant(value)) => Some(value.value.clone()),
        _ => None,
    })
}

fn routing_param_number(request: &RoutingRequest, key: &str) -> Option<u64> {
    request.parameters.get(key).and_then(|value| match value {
        Some(ValueType::Number(value)) => Some(*value),
        _ => None,
    })
}

fn normalize_static_enum(value: String) -> String {
    value.replace('-', "_").to_ascii_uppercase()
}

impl From<(&RoutingRequest, Option<Self>)> for DomainDeciderRequestForApiCallV2 {
    fn from((request, dynamic): (&RoutingRequest, Option<Self>)) -> Self {
        Self {
            payment_info: PaymentInfo {
                payment_id: request.payment_id.clone().unwrap_or_default(),
                amount: routing_param_number(request, "amount").unwrap_or_default() as f64,
                currency: routing_param_text(request, "currency")
                    .and_then(|value| Currency::text_to_curr(&normalize_static_enum(value)).ok())
                    .unwrap_or(Currency::USD),
                country: routing_param_text(request, "billing_country")
                    .or_else(|| routing_param_text(request, "business_country"))
                    .and_then(|value| {
                        CountryISO2::text_to_country(&normalize_static_enum(value)).ok()
                    }),
                customer_id: None,
                udfs: None,
                preferred_connectors: dynamic.and_then(|r| r.payment_info.preferred_connectors),
                payment_type: routing_param_text(request, "payment_type")
                    .and_then(|value| TxnObjectType::from_text(normalize_static_enum(value)))
                    .unwrap_or(TxnObjectType::Unknown),
                metadata: None,
                internal_metadata: None,
                is_emi: None,
                emi_bank: None,
                emi_tenure: None,
                payment_method_type: routing_param_text(request, "payment_method_type")
                    .map(normalize_static_enum)
                    .unwrap_or_else(|| "null".to_string()),
                payment_method: routing_param_text(request, "payment_method")
                    .map(normalize_static_enum)
                    .unwrap_or_default(),
                payment_source: None,
                auth_type: routing_param_text(request, "authentication_type")
                    .or_else(|| routing_param_text(request, "auth_type"))
                    .and_then(|value| {
                        ETCa::txn_card_info::text_to_auth_type(&normalize_static_enum(value)).ok()
                    }),
                card_issuer_bank_name: None,
                card_isin: routing_param_text(request, "card_bin")
                    .or_else(|| routing_param_text(request, "extended_card_bin")),
                card_type: routing_param_text(request, "card_type").and_then(|value| {
                    ETCa::card_type::CardType::try_from(normalize_static_enum(value)).ok()
                }),
                card_switch_provider: routing_param_text(request, "card_network"),
                card_program: None,
                card_issuer_country: routing_param_text(request, "issuer_country"),
                channel: None,
            },
            merchant_id: request.created_by.clone(),
            eligible_gateway_list: request.fallback_output.as_ref().map(|connectors| {
                connectors
                    .iter()
                    .map(crate::euclid::ast::ConnectorInfo::identifier)
                    .collect()
            }),
            ranking_algorithm: Some(RankingAlgorithm::SrBasedRouting),
            elimination_enabled: None,
            enable_multi_objective: None,
        }
    }
}

// write a function to transfer DomainDeciderRequestForApiCallV2 to DomainDeciderRequest

impl DomainDeciderRequestForApiCallV2 {
    pub fn from_decide(
        request: &crate::types::decide::DecideRequest,
        static_request: &RoutingRequest,
    ) -> Result<Self, String> {
        let mut dynamic = Self::from((static_request, None));
        let info = &mut dynamic.payment_info;
        info.amount = request.amount as f64;
        info.payment_method = request
            .payment_method_type
            .clone()
            .map(normalize_static_enum)
            .unwrap_or_default();
        info.payment_method_type = request
            .payment_method_sub_type
            .clone()
            .map(normalize_static_enum)
            .unwrap_or_else(|| "null".to_string());
        info.currency = Currency::text_to_curr(&request.currency.to_ascii_uppercase())
            .map_err(|_| "Invalid currency".to_string())?;
        info.country = request
            .billing_country
            .as_ref()
            .or(request.business_country.as_ref())
            .map(|country| {
                CountryISO2::text_to_country(&country.to_ascii_uppercase())
                    .map_err(|_| "Country fields must use ISO 3166 alpha-2 codes".to_string())
            })
            .transpose()?;
        info.customer_id = request.customer_id.clone().map(ETCu::CustomerId);
        if let Some(auth_type) = request.authentication_type.as_ref() {
            info.auth_type = Some(
                ETCa::txn_card_info::text_to_auth_type(&normalize_static_enum(auth_type.clone()))
                    .map_err(|_| "Invalid authentication type".to_string())?,
            );
        }
        if let Some(card) = &request.card {
            info.card_isin = card.card_isin.clone().or(card.card_extended_bin.clone());
            info.card_type = card.card_type.clone().and_then(|value| {
                ETCa::card_type::CardType::try_from(normalize_static_enum(value)).ok()
            });
            info.card_issuer_bank_name = card.card_issuer.clone();
            info.card_program = card.card_subtype.clone();
            info.card_issuer_country = card.card_issuing_country_code.clone();
            info.card_switch_provider = card
                .card_switch_provider
                .clone()
                .or(card.card_network.clone());
        }
        info.preferred_connectors =
            request
                .routing_config
                .preferred_connectors
                .as_ref()
                .map(|connectors| {
                    connectors
                        .iter()
                        .map(crate::types::decide::DecideConnector::identifier)
                        .collect()
                });
        dynamic.ranking_algorithm = request
            .routing_config
            .ranking_algorithm
            .clone()
            .or(dynamic.ranking_algorithm);
        dynamic.elimination_enabled = request.routing_config.elimination_enabled;
        dynamic.enable_multi_objective = request.routing_config.enable_multi_objective;
        Ok(dynamic)
    }

    pub fn payment_id(&self) -> &str {
        &self.payment_info.payment_id
    }

    /// The payment's instrument, checked as [`PaymentInstrument::parse`] does.
    /// `/decide-gateway` rejects a request that fails this.
    pub fn check_payment_method(&self) -> Result<PaymentInstrument, InstrumentError> {
        PaymentInstrument::parse(
            &self.payment_info.payment_method,
            Some(&self.payment_info.payment_method_type),
        )
    }

    /// The payment's instrument, unchecked: what the engine routes on once the request is in.
    /// `/routing/hybrid` builds its request from rule parameters its caller already validated.
    pub fn instrument(&self) -> PaymentInstrument {
        PaymentInstrument::parse_lenient(
            Some(&self.payment_info.payment_method),
            Some(&self.payment_info.payment_method_type),
        )
    }

    pub fn auth_type(&self) -> Option<String> {
        self.payment_info
            .auth_type
            .as_ref()
            .map(ToString::to_string)
    }

    /// Card scheme (card_network SR dimension) — the card switch provider, matching how the
    /// decider keys SR clusters.
    pub fn card_network(&self) -> Option<String> {
        self.payment_info.card_switch_provider.clone()
    }

    pub fn currency(&self) -> String {
        self.payment_info.currency.to_string()
    }

    pub fn country(&self) -> Option<String> {
        self.payment_info.country.as_ref().map(ToString::to_string)
    }

    /// Card funding type (debit / credit) as an uppercase string, e.g. "DEBIT". Callers that
    /// match against Euclid rule values should lowercase it (the rule builder uses "debit"/"credit").
    pub fn card_type(&self) -> Option<String> {
        self.payment_info
            .card_type
            .as_ref()
            .map(ToString::to_string)
    }

    /// The domain request for this call, for `merchant_account` — the merchant the caller already
    /// loaded and answered "not found" for, so the conversion itself cannot fail.
    pub fn to_domain_decider_request(
        &self,
        merchant_account: ETM::merchant_account::MerchantAccount,
    ) -> DomainDeciderRequest {
        DomainDeciderRequest {
            orderReference: ETO::Order {
                id: ETO::id::to_order_prim_id(1),
                amount: ETMo::Money::from_double(self.payment_info.amount),
                currency: self.payment_info.currency.clone(),
                dateCreated: OffsetDateTime::now_utc(),
                merchantId: ETM::id::to_merchant_id(self.merchant_id.clone()),
                orderId: ETO::id::to_order_id(self.payment_info.payment_id.clone()),
                status: ETO::OrderStatus::Created,
                description: None,
                customerId: self.payment_info.customer_id.clone(),
                udfs: self
                    .payment_info
                    .udfs
                    .clone()
                    .unwrap_or(UDFs(HashMap::new())),
                preferredGateway: self.payment_info.preferred_connector_for_routing(),
                productId: None,
                orderType: ETO::OrderType::from_txn_object_type(
                    self.payment_info.payment_type.clone(),
                ),
                metadata: self.payment_info.metadata.clone(),
                internalMetadata: self.payment_info.internal_metadata.clone(),
            },
            shouldConsumeResult: None,
            orderMetadata: ETOMV2::OrderMetadataV2 {
                id: ETOMV2::to_order_metadata_v2_pid(1),
                date_created: OffsetDateTime::now_utc(),
                last_updated: OffsetDateTime::now_utc(),
                metadata: self.payment_info.metadata.clone(),
                order_reference_id: 1,
                ip_address: None,
                partition_key: None,
            },
            txnDetail: ETTD::TxnDetail {
                id: ETTD::to_txn_detail_id(1),
                orderId: ETO::id::to_order_id(self.payment_info.payment_id.clone()),
                status: ETTD::TxnStatus::Started,
                txnId: ETId::to_transaction_id(self.payment_info.payment_id.clone()),
                txnType: Some("NOT_DEFINED".to_string()),
                dateCreated: OffsetDateTime::now_utc(),
                addToLocker: Some(false),
                merchantId: ETM::id::to_merchant_id(self.merchant_id.clone()),
                gateway: None,
                expressCheckout: Some(false),
                isEmi: Some(self.payment_info.is_emi.unwrap_or(false)),
                emiBank: self.payment_info.emi_bank.clone(),
                emiTenure: self.payment_info.emi_tenure,
                txnUuid: self.payment_info.payment_id.clone(),
                merchantGatewayAccountId: None,
                txnAmount: Some(ETMo::Money::from_double(self.payment_info.amount)),
                txnObjectType: Some(self.payment_info.payment_type.clone()),
                // The engine reads the specific method from the source object, as legacy routing did.
                sourceObject: Some(self.instrument().method_type_code().into_owned()),
                sourceObjectId: None,
                currency: self.payment_info.currency.clone(),
                country: self.payment_info.country,
                netAmount: Some(ETMo::Money::from_double(self.payment_info.amount)),
                surchargeAmount: None,
                taxAmount: None,
                internalMetadata: self.payment_info.internal_metadata.clone().map(Secret::new),
                metadata: self.payment_info.metadata.clone().map(Secret::new),
                offerDeductionAmount: None,
                internalTrackingInfo: None,
                partitionKey: None,
                txnAmountBreakup: None,
            },
            txnOfferDetails: None,
            txnCardInfo: ETCa::txn_card_info::TxnCardInfo {
                id: ETCa::txn_card_info::to_txn_card_info_pid(1),
                card_isin: self.payment_info.card_isin.clone(),
                cardIssuerBankName: self.payment_info.card_issuer_bank_name.clone(),
                cardSwitchProvider: self.payment_info.card_switch_provider.clone(),
                card_type: self.payment_info.card_type.clone(),
                card_program: self.payment_info.card_program.clone(),
                card_issuer_country: self.payment_info.card_issuer_country.clone(),
                channel: self.payment_info.channel.clone(),
                nameOnCard: None,
                dateCreated: OffsetDateTime::now_utc(),
                instrument: self.instrument(),
                paymentSource: self.payment_info.payment_source.clone(),
                authType: self.payment_info.auth_type.clone(),
                partitionKey: None,
            },
            merchantAccount: merchant_account,
            cardToken: None,
            txnType: None,
            shouldCreateMandate: None,
            enforceGatewayList: None,
            priorityLogicOutput: None,
            priorityLogicScript: None,
            isEdccApplied: Some(false),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DomainDeciderRequestForApiCall {
    pub orderReference: ETO::Order,
    pub orderMetadata: ETOMV2::OrderMetadataV2,
    pub txnDetail: ETTD::TxnDetail,
    pub txnCardInfo: ETCa::txn_card_info::TxnCardInfo,
    pub card_token: Option<Secret<String>>,
    pub txn_type: Option<String>,
    pub should_create_mandate: Option<bool>,
    pub enforce_gateway_list: Option<Vec<AValue>>,
    pub priority_logic_script: Option<String>,
}

// impl Given<SecretContext> for DomainDeciderRequestForApiCall {}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiOrderReference {
    pub id: Option<String>,
    pub version: Option<i32>,
    pub amount: Option<f64>,
    pub currency: Option<String>,
    pub dateCreated: OffsetDateTime,
    pub lastModified: OffsetDateTime,
    pub merchantId: Option<String>,
    pub orderId: Option<String>,
    pub status: String,
    pub customerEmail: Option<String>,
    pub customerId: Option<String>,
    pub browser: Option<String>,
    pub browserVersion: Option<String>,
    pub popupLoaded: Option<bool>,
    pub popupLoadedTime: Option<String>,
    pub description: Option<String>,
    pub udf1: Option<String>,
    pub udf10: Option<String>,
    pub udf2: Option<String>,
    pub udf3: Option<String>,
    pub udf4: Option<String>,
    pub udf5: Option<String>,
    pub udf6: Option<String>,
    pub udf7: Option<String>,
    pub udf8: Option<String>,
    pub udf9: Option<String>,
    pub returnUrl: Option<String>,
    pub amountRefunded: Option<f64>,
    pub refundedEntirely: Option<bool>,
    pub preferredGateway: Option<String>,
    pub customerPhone: Option<String>,
    pub productId: Option<String>,
    pub billingAddressId: Option<String>,
    pub shippingAddressId: Option<String>,
    pub orderUuid: Option<String>,
    pub lastSynced: Option<OffsetDateTime>,
    pub orderType: Option<String>,
    pub mandateFeature: Option<String>,
    pub autoRefund: Option<bool>,
    pub partitionKey: Option<OffsetDateTime>,
    pub parentOrderId: Option<String>,
    pub internalMetadata: Option<String>,
    pub metadata: Option<String>,
    pub amountInfo: Option<String>,
}

// #TODO - Implement A::FromJSON and A::ToJSON for ApiOrderReference
// impl Capture::Requireable for ApiOrderReference {
//     fn from_url() -> Result<Self, Capture::Error> {
//         Err(Capture::CustomError("fromURL instance for ApiOrderReference not implemented".to_string()))
//     }

//     fn from_json(value: A::Value) -> Result<Self, Capture::Error> {
//         match A::from_json(value) {
//             Ok(a) => Ok(a),
//             Err(err) => Err(Capture::CustomError(err.to_string())),
//         }
//     }
// }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SrV3InputConfig {
    pub defaultLatencyThreshold: Option<f64>,
    pub defaultBucketSize: Option<i32>,
    pub defaultHedgingPercent: Option<f64>,
    pub defaultLowerResetFactor: Option<f64>,
    pub defaultUpperResetFactor: Option<f64>,
    pub defaultGatewayExtraScore: Option<Vec<GatewayWiseExtraScore>>,
    pub subLevelInputConfig: Option<Vec<SrV3SubLevelInputConfig>>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SrV3SubLevelInputConfig {
    pub paymentMethodType: Option<String>,
    pub paymentMethod: Option<String>,
    pub cardNetwork: Option<String>,
    pub cardIsIn: Option<String>,
    pub currency: Option<String>,
    pub country: Option<String>,
    pub authType: Option<String>,
    pub latencyThreshold: Option<f64>,
    pub bucketSize: Option<i32>,
    pub hedgingPercent: Option<f64>,
    pub lowerResetFactor: Option<f64>,
    pub upperResetFactor: Option<f64>,
    pub gatewayExtraScore: Option<Vec<GatewayWiseExtraScore>>,
    /// Provenance of this sub-level entry. The auto-calibration job stamps `"autopilot"` on
    /// entries it manages; human-authored entries have no source. Lets a routing path (e.g. an
    /// A/B control arm with `use_autopilot = false`) skip autopilot-tuned entries and fall back
    /// to the manual/default config. Mirrors `SRSubLevelInputConfig.source` on the API struct.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GatewayWiseExtraScore {
    pub gatewayName: String,
    pub gatewaySigmaFactor: f64,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TransactionLatencyThreshold {
    /// To have a hard threshold for latency, which is used to filter out gateways that exceed this threshold.
    pub gatewayLatency: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UnifiedError {
    pub code: String,
    pub user_message: String,
    pub developer_message: String,
}

impl UnifiedError {
    pub fn new(
        code: impl Into<String>,
        user_message: impl Into<String>,
        developer_message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            user_message: user_message.into(),
            developer_message: developer_message.into(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub status: String,
    pub error_code: String,
    pub error_message: String,
    pub priority_logic_tag: Option<String>,
    pub routing_approach: Option<GatewayDeciderApproach>,
    pub filter_wise_gateways: Option<AValue>,
    pub error_info: UnifiedError,
    pub priority_logic_output: Option<GatewayPriorityLogicOutput>,
    pub is_dynamic_mga_enabled: bool,
}

impl ErrorResponse {
    /// An error with no routing decision behind it: no priority logic, approach or gateways to report.
    pub fn new(
        status: impl Into<String>,
        error_code: impl Into<String>,
        error_message: impl Into<String>,
        error_info: UnifiedError,
    ) -> Self {
        Self {
            status: status.into(),
            error_code: error_code.into(),
            error_message: error_message.into(),
            priority_logic_tag: None,
            routing_approach: None,
            filter_wise_gateways: None,
            error_info,
            priority_logic_output: None,
            is_dynamic_mga_enabled: false,
        }
    }

    /// 400 for a request body that does not parse; `developer_message` says why.
    pub fn request_parse_error(error_message: &str, developer_message: String) -> Self {
        Self::new(
            "400",
            "400",
            error_message,
            UnifiedError::new(
                "INVALID_INPUT",
                "Invalid request params. Please verify your input.",
                developer_message,
            ),
        )
    }

    /// 503 `SCORES_UNAVAILABLE`: a routing score could not be read, so no decision is made and
    /// the caller routes with its own fallback.
    pub fn scores_unavailable(is_dynamic_mga_enabled: bool) -> Self {
        crate::logger::error!(
            tag = "redis_score_unavailable",
            action = "decision_refused",
            "Refusing the routing decision: a routing score could not be read"
        );
        let message =
            "Routing scores are temporarily unavailable; route this payment with a fallback.";
        Self {
            is_dynamic_mga_enabled,
            ..Self::new(
                "503",
                "scores_unavailable",
                message,
                UnifiedError::new(
                    "SCORES_UNAVAILABLE",
                    "Routing scores are temporarily unavailable.",
                    message,
                ),
            )
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugFilterEntry {
    pub filterName: String,
    pub gateways: Vec<String>,
}

pub type DebugFilterList = Vec<DebugFilterEntry>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayScore {
    pub gateway: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugScoringEntry {
    pub scoringName: String,
    pub gatewayScores: Vec<GatewayScore>,
}

pub type DebugScoringList = Vec<DebugScoringEntry>;

pub fn toListOfGatewayScore(m: GatewayScoreMap) -> Vec<GatewayScore> {
    m.into_iter()
        .map(|(k, v)| GatewayScore {
            gateway: k,
            score: v,
        })
        .collect()
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct DecidedGateway {
    pub decided_gateway: String,
    pub fallback_gateways: Vec<String>,
    pub gateway_priority_map: Option<AValue>,
    pub filter_wise_gateways: Option<AValue>,
    pub priority_logic_tag: Option<String>,
    pub routing_approach: GatewayDeciderApproach,
    pub gateway_before_evaluation: Option<String>,
    pub priority_logic_output: Option<GatewayPriorityLogicOutput>,
    pub debit_routing_output: Option<network_decider::types::DebitRoutingOutput>,
    pub reset_approach: ResetApproach,
    pub routing_dimension: Option<String>,
    pub routing_dimension_level: Option<String>,
    pub is_scheduled_outage: bool,
    pub is_dynamic_mga_enabled: bool,
    pub gateway_mga_id_map: Option<AValue>,
    pub is_rust_based_decider: bool,
    pub latency: Option<u64>,
    pub multi_objective_info: Option<super::multi_objective::MultiObjectiveInfo>,
    pub volume_steer_info: Option<super::volume_commitment::VolumeSteerInfo>,
}

#[derive(Debug, Serialize, Clone, Deserialize)]
pub struct DeciderParams {
    pub dpMerchantAccount: ETM::merchant_account::MerchantAccount,
    pub dpOrder: ETO::Order,
    pub dpTxnDetail: ETTD::TxnDetail,
    pub dpTxnOfferDetails: Option<Vec<ETTOD::TxnOfferDetail>>,
    pub dpTxnCardInfo: ETCa::txn_card_info::TxnCardInfo,
    pub dpTxnOfferInfo: Option<ETTOI::TxnOfferInfo>,
    pub dpVaultProvider: Option<ETCa::vault_provider::VaultProvider>,
    pub dpTxnType: Option<String>,
    pub dpMerchantPrefs: ETM::merchant_iframe_preferences::MerchantIframePreferences,
    pub dpOrderMetadata: ETOMV2::OrderMetadataV2,
    pub dpEnforceGatewayList: Option<Vec<String>>,
    pub dpPriorityLogicOutput: Option<GatewayPriorityLogicOutput>,
    pub dpPriorityLogicScript: Option<String>,
    pub dpEDCCApplied: Option<bool>,
    pub dpShouldConsumeResult: Option<bool>,
    pub dpRedisCompressionConfig: Option<RedisCompressionConfigCombined>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TxnsApiResponse {
    pub order_id: String,
    pub txn_id: String,
    pub txn_uuid: String,
    pub status: String,
    pub resp_code: Option<String>,
    pub resp_message: Option<String>,
    pub offer_details: Offers,
    pub payment: AuthResp,
    pub juspay: Option<OrderTokenResp>,
    pub merchant_return_url: Option<String>,
    pub native_godel_support: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct OrderTokenResp {
    pub client_auth_token: Option<String>,
    pub client_auth_token_expiry: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AuthResp {
    pub authentication: Params,
    pub sdk_params: Option<AValue>,
    pub qr_code: Option<AValue>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Params {
    pub url: String,
    pub method: String,
    pub params: Option<AValue>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Offers {
    pub offers: Vec<Option<Offer>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Offer {
    pub offer_id: String,
    pub status: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EmiType {
    NoCostEmi,
    LowCostEmi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ValidationType {
    CardMandate,
    Emandate,
    Tpv,
    TpvMandate,
    Reward,
    TpvEmandate,
}

impl fmt::Display for DeciderScoringName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UpdateScoreForIssuer => write!(f, "UpdateScoreForIssuer"),
            Self::UpdateScoreForIsin => write!(f, "UpdateScoreForIsin"),
            Self::UpdateScoreForCardBrand => write!(f, "UpdateScoreForCardBrand"),
            Self::UpdateScoreWithHealth => write!(f, "UpdateScoreWithHealth"),
            Self::UpdateScoreIfLastTxnFailure => {
                write!(f, "UpdateScoreIfLastTxnFailure")
            }
            Self::UpdateScoreForOutage => write!(f, "UpdateScoreForOutage"),
            Self::ScoringByGatewayScoreBasedOnGlobalSuccessRate => {
                write!(f, "ScoringByGatewayScoreBasedOnGlobalSuccessRate")
            }
            Self::UpdateGatewayScoreBasedOnSuccessRate => {
                write!(f, "UpdateGatewayScoreBasedOnSuccessRate")
            }
            Self::FinalScoring => write!(f, "FinalScoring"),
            Self::GetScoreWithPriority => write!(f, "GetScoreWithPriority"),
            Self::GetCachedScoresBasedOnSuccessRate => {
                write!(f, "GetCachedScoresBasedOnSuccessRate")
            }
            Self::GetCachedScoresBasedOnSrV3 => {
                write!(f, "GetCachedScoresBasedOnSrV3")
            }
        }
    }
}

impl fmt::Display for DetailedGatewayScoringType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EliminationPenalise => write!(f, "ELIMINATION_PENALISE"),
            Self::EliminationReward => write!(f, "ELIMINATION_REWARD"),
            Self::Srv2Penalise => write!(f, "SRV2_PENALISE"),
            Self::Srv2Reward => write!(f, "SRV2_REWARD"),
            Self::Srv3Penalise => write!(f, "SRV3_PENALISE"),
            Self::Srv3Reward => write!(f, "SRV3_REWARD"),
        }
    }
}

impl fmt::Display for RoutingFlowType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EliminationFlow => write!(f, "ELIMINATION_FLOW"),
            Self::Srv2Flow => write!(f, "SRV2_FLOW"),
            Self::Srv3Flow => write!(f, "SRV3_FLOW"),
        }
    }
}

impl fmt::Display for ScoreUpdateStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Penalised => write!(f, "PENALISED"),
            Self::Rewarded => write!(f, "REWARDED"),
            Self::NotInitiated => write!(f, "NOT_INITIATED"),
        }
    }
}

impl fmt::Display for ScoreKeyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EliminationGlobalKey => write!(f, "ELIMINATION_GLOBAL_KEY"),
            Self::EliminationMerchantKey => write!(f, "ELIMINATION_MERCHANT_KEY"),
            Self::OutageGlobalKey => write!(f, "OUTAGE_GLOBAL_KEY"),
            Self::OutageMerchantKey => write!(f, "OUTAGE_MERCHANT_KEY"),
            Self::SrV2Key => write!(f, "SR_V2_KEY"),
            Self::SrV3Key => write!(f, "SR_V3_KEY"),
        }
    }
}

impl fmt::Display for GatewayDeciderApproach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SrSelection => write!(f, "SR_SELECTION"),
            Self::SrSelectionV2Routing => write!(f, "SR_SELECTION_V2_ROUTING"),
            Self::SrSelectionV3Routing => write!(f, "SR_SELECTION_V3_ROUTING"),
            Self::PriorityLogic => write!(f, "PRIORITY_LOGIC"),
            Self::Default => write!(f, "DEFAULT"),
            Self::None => write!(f, "NONE"),
            Self::MerchantPreference => write!(f, "MERCHANT_PREFERENCE"),
            Self::PlAllDowntimeRouting => write!(f, "PL_ALL_DOWNTIME_ROUTING"),
            Self::PlDowntimeRouting => write!(f, "PL_DOWNTIME_ROUTING"),
            Self::PlGlobalDowntimeRouting => {
                write!(f, "PL_GLOBAL_DOWNTIME_ROUTING")
            }
            Self::SrV2AllDowntimeRouting => {
                write!(f, "SR_V2_ALL_DOWNTIME_ROUTING")
            }
            Self::SrV2DowntimeRouting => write!(f, "SR_V2_DOWNTIME_ROUTING"),
            Self::SrV2GlobalDowntimeRouting => {
                write!(f, "SR_V2_GLOBAL_DOWNTIME_ROUTING")
            }
            Self::SrV2Hedging => write!(f, "SR_V2_HEDGING"),
            Self::SrV2AllDowntimeHedging => {
                write!(f, "SR_V2_ALL_DOWNTIME_HEDGING")
            }
            Self::SrV2DowntimeHedging => write!(f, "SR_V2_DOWNTIME_HEDGING"),
            Self::SrV2GlobalDowntimeHedging => {
                write!(f, "SR_V2_GLOBAL_DOWNTIME_HEDGING")
            }
            Self::SrV3AllDowntimeRouting => {
                write!(f, "SR_V3_ALL_DOWNTIME_ROUTING")
            }
            Self::SrV3DowntimeRouting => write!(f, "SR_V3_DOWNTIME_ROUTING"),
            Self::SrV3GlobalDowntimeRouting => {
                write!(f, "SR_V3_GLOBAL_DOWNTIME_ROUTING")
            }
            Self::SrV3Hedging => write!(f, "SR_V3_HEDGING"),
            Self::SrV3AllDowntimeHedging => {
                write!(f, "SR_V3_ALL_DOWNTIME_HEDGING")
            }
            Self::SrV3DowntimeHedging => write!(f, "SR_V3_DOWNTIME_HEDGING"),
            Self::SrV3GlobalDowntimeHedging => {
                write!(f, "SR_V3_GLOBAL_DOWNTIME_HEDGING")
            }
            Self::NtwBasedRouting => {
                write!(f, "NTW_BASED_ROUTING")
            }
            Self::AbTestStaticAlgorithm => write!(f, "AB_TEST_STATIC_ALGORITHM"),
            Self::SrSelectionMultiObjective => {
                write!(f, "SR_SELECTION_MULTI_OBJECTIVE")
            }
            Self::SrSelectionVolumeCommitment => {
                write!(f, "SR_SELECTION_VOLUME_COMMITMENT")
            }
            Self::PreferredConnectorRouting => write!(f, "PREFERRED_CONNECTOR_ROUTING"),
            Self::PreferredConnectorAllDowntimeRouting => {
                write!(f, "PREFERRED_CONNECTOR_ALL_DOWNTIME_ROUTING")
            }
            Self::PreferredConnectorDowntimeRouting => {
                write!(f, "PREFERRED_CONNECTOR_DOWNTIME_ROUTING")
            }
            Self::PreferredConnectorGlobalDowntimeRouting => {
                write!(f, "PREFERRED_CONNECTOR_GLOBAL_DOWNTIME_ROUTING")
            }
        }
    }
}

impl fmt::Display for DownTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AllDowntime => write!(f, "ALL_DOWNTIME"),
            Self::GlobalDowntime => write!(f, "GLOBAL_DOWNTIME"),
            Self::Downtime => write!(f, "DOWNTIME"),
            Self::NoDowntime => write!(f, "NO_DOWNTIME"),
        }
    }
}

impl fmt::Display for ResetApproach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EliminationReset => write!(f, "ELIMINATION_RESET"),
            Self::Srv2Reset => write!(f, "SRV2_RESET"),
            Self::Srv3Reset => write!(f, "SRV3_RESET"),
            Self::NoReset => write!(f, "NO_RESET"),
            Self::Srv2EliminationReset => write!(f, "SRV2_ELIMINATION_RESET"),
            Self::Srv3EliminationReset => write!(f, "SRV3_ELIMINATION_RESET"),
        }
    }
}

impl fmt::Display for ValidationType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CardMandate => write!(f, "CARD_MANDATE"),
            Self::Emandate => write!(f, "EMANDATE"),
            Self::Tpv => write!(f, "TPV"),
            Self::TpvMandate => write!(f, "TPV_MANDATE"),
            Self::Reward => write!(f, "REWARD"),
            Self::TpvEmandate => write!(f, "TPV_EMANDATE"),
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Success => write!(f, "SUCCESS"),
            Self::Failure => write!(f, "FAILURE"),
        }
    }
}

impl fmt::Display for PriorityLogicFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoError => write!(f, "NO_ERROR"),
            Self::ConnectionFailed => write!(f, "CONNECTION_FAILED"),
            Self::CompilationError => write!(f, "COMPILATION_ERROR"),
            Self::MemoryExceeded => write!(f, "MEMORY_EXCEEDED"),
            Self::GatewayNameParseFailure => {
                write!(f, "GATEWAY_NAME_PARSE_FAILURE")
            }
            Self::ResponseContentTypeNotSupported => {
                write!(f, "RESPONSE_CONTENT_TYPE_NOT_SUPPORTED")
            }
            Self::ResponseDecodeFailure => write!(f, "RESPONSE_DECODE_FAILURE"),
            Self::ResponseParseError => write!(f, "RESPONSE_PARSE_ERROR"),
            Self::PlEvaluationFailed => write!(f, "PL_EVALUATION_FAILED"),
            Self::NullAfterEnforce => write!(f, "NULL_AFTER_ENFORCE"),
            Self::UnhandledException => write!(f, "UNHANDLED_EXCEPTION"),
            Self::CodeTooLarge => write!(f, "CODE_TOO_LARGE"),
        }
    }
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FIRST => write!(f, "FIRST"),
            Self::SECOND => write!(f, "SECOND"),
            Self::THIRD => write!(f, "THIRD"),
            Self::FOURTH => write!(f, "FOURTH"),
        }
    }
}

impl fmt::Display for EmiType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCostEmi => write!(f, "NO_COST_EMI"),
            Self::LowCostEmi => write!(f, "LOW_COST_EMI"),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Marketplace {
    pub amount: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Vendor {
    pub split: Vec<VendorSplit>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VendorSplit {
    pub sub_mid: String,
    pub amount: f64,
    pub merchant_commission: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SplitSettlementDetails {
    pub mdr_borne_by: String,
    pub marketplace: Marketplace,
    pub vendor: Vendor,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiDeciderFullRequest {
    pub captures: ApiDeciderRequest,
}

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayPriorityLogicOutput {
    pub is_enforcement: bool,
    pub gws: Vec<String>,
    pub priority_logic_tag: Option<String>,
    pub gateway_reference_ids: HMap<String, String>,
    pub primary_logic: Option<PriorityLogicData>,
    pub fallback_logic: Option<PriorityLogicData>,
}

impl GatewayPriorityLogicOutput {
    pub fn new(
        is_enforcement: bool,
        gws: Vec<String>,
        priority_logic_tag: Option<String>,
        gateway_reference_ids: HMap<String, String>,
        primary_logic: Option<PriorityLogicData>,
        fallback_logic: Option<PriorityLogicData>,
    ) -> Self {
        Self {
            is_enforcement,
            gws,
            priority_logic_tag,
            gateway_reference_ids,
            primary_logic,
            fallback_logic,
        }
    }
    pub fn set_is_enforcement(&mut self, is_enforcement: bool) -> &mut Self {
        self.is_enforcement = is_enforcement;
        self
    }
    pub fn set_priority_logic_tag(&mut self, priorityLogicTag: Option<String>) -> &mut Self {
        self.priority_logic_tag = priorityLogicTag;
        self
    }
    pub fn set_primary_logic(&mut self, primaryLogic: Option<PriorityLogicData>) -> &mut Self {
        self.primary_logic = primaryLogic;
        self
    }
    pub fn set_gws(&mut self, setGws: Vec<String>) -> &mut Self {
        self.gws = setGws;
        self
    }
    pub fn build(&self) -> Self {
        Self {
            is_enforcement: self.is_enforcement,
            gws: self.gws.clone(),
            priority_logic_tag: self.priority_logic_tag.clone(),
            gateway_reference_ids: self.gateway_reference_ids.clone(),
            primary_logic: self.primary_logic.clone(),
            fallback_logic: self.fallback_logic.clone(),
        }
    }
}

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct PriorityLogicData {
    pub name: Option<String>,
    pub status: Status,
    pub failure_reason: PriorityLogicFailure,
}

#[derive(Debug, PartialEq, Clone, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriorityLogicFailure {
    NoError,
    ConnectionFailed,
    CompilationError,
    MemoryExceeded,
    GatewayNameParseFailure,
    ResponseContentTypeNotSupported,
    ResponseDecodeFailure,
    ResponseParseError,
    PlEvaluationFailed,
    NullAfterEnforce,
    UnhandledException,
    CodeTooLarge,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize, Clone)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    Success,
    Failure,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Dimension {
    FIRST,
    SECOND,
    THIRD,
    FOURTH,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ResetGatewayInput {
    pub gateway: String,
    pub eliminationThreshold: Option<f64>,
    pub eliminationMaxCount: Option<i64>,
    pub gatewayEliminationThreshold: Option<f64>,
    pub gatewayReferenceId: Option<String>,
    pub key: Option<String>,
    pub hardTtl: u128,
    pub softTtl: f64,
    pub gatewayReferenceIdEnabled: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ResetCallParams {
    pub txn_detail_id: String,
    pub txn_id: String,
    pub merchant_id: String,
    pub order_id: String,
    pub resetGatewayScoreReqArr: Vec<ResetGatewayInput>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct OptimizationRedisBlockData {
    pub aggregate: Vec<GatewayScoreDetails>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GatewayScoreDetails {
    pub timestamp: f64,
    pub block_total_txn: i64,
    pub transactions_detail: Vec<GatewayDetails>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GatewayDetails {
    pub success_txn_count: i64,
    pub total_txn_count: i64,
    pub gateway_name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SuccessRateData {
    pub successTxnCount: i64,
    pub totalTxn: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LogCurrScore {
    pub gateway: String,
    pub current_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InternalMetadata {
    pub isCvvLessTxn: Option<bool>,
    pub storedCardVaultProvider: Option<String>,
    pub paymentOption: Option<String>,
    pub tokenProvider: Option<String>,
    pub paymentChannel: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PaymentFlowInfoInInternalTrackingInfo {
    pub paymentFlowInfo: PaymentFlowInfo,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PaymentFlowInfo {
    pub paymentFlows: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DefaultSRBasedGatewayEliminationInput {
    pub gatewayWiseInputs: Option<Vec<ETGRI::GatewayWiseSuccessRateBasedRoutingInput>>,
    pub defaultEliminationThreshold: f64,
    pub defaultEliminationLevel: ETGRI::EliminationLevel,
    pub enabledPaymentMethodTypes: Option<Vec<String>>,
    pub globalGatewayWiseInputs: Option<Vec<ETGRI::GatewayWiseSuccessRateBasedRoutingInput>>,
    pub defaultGlobalEliminationThreshold: Option<f64>,
    pub defaultGlobalEliminationMaxCountThreshold: Option<i64>,
    pub defaultGlobalEliminationLevel: Option<ETGRI::EliminationLevel>,
    pub defaultGlobalSelectionMaxCountThreshold: Option<i64>,
    pub selectionTransactionCountThreshold: Option<i64>,
    pub defaultGlobalSoftTxnResetCount: Option<i64>,
    pub defaultGatewayLevelEliminationThreshold: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GlobalSREvaluationScoreLog {
    #[serde(rename = "transaction_count")]
    pub transactionCount: i64,
    #[serde(rename = "current_score")]
    pub currentScore: f64,
    #[serde(rename = "merchant_id")]
    pub merchantId: MerchantId,
    #[serde(rename = "elimination_threshold")]
    pub eliminationThreshold: f64,
    #[serde(rename = "elimination_max_count_threshold")]
    pub eliminationMaxCountThreshold: i64,
    pub gateway: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SRStaleScoreLog {
    pub score_key: String,
    pub merchant_id: String,
    pub gateway_scores: Vec<(String, f64)>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ConfigurableBlock {
    pub max_blocks_allowed: i32,
    pub block_timeperiod: f64,
    pub max_transactions_per_block: i32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Weights {
    pub index: i32,
    pub value: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct JuspayBankCodeInternalMetadata {
    pub juspayBankCode: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExecutePriorityLogicRequest {
    pub order: ETO::Order,
    pub orderMetadata: ETOMV2::OrderMetadataV2,
    pub txnDetail: ETTD::TxnDetail,
    pub txnCardInfo: ETCa::txn_card_info::TxnCardInfo,
    pub merchantAccount: ETM::merchant_account::MerchantAccount,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GatewayInfo {
    pub name: String,
    pub offer_code: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GatewayRule {
    pub force_routing: Option<bool>,
    pub gateway_info: Vec<GatewayInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuccessRate1AndNConfig {
    pub successRate: f64,
    pub nValue: f64,
    pub paymentMethodType: String,
    pub paymentMethod: Option<String>,
    pub txnObjectType: Option<String>,
    pub gatewayReferenceId: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FilterLevel {
    TxnObjectType,
    PaymentMethod,
    PaymentMethodType,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfigSource {
    GlobalDefault,
    MerchantDefault,
    ServiceConfig,
    REDIS,
}

/// SR1, SR2 and N for elimination v2, with the dimension they were found for and their source.
#[derive(Debug)]
pub struct EliminationV2Inputs {
    pub sr1: f64,
    pub sr2: f64,
    pub n: f64,
    pub n_prime: Option<f64>,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub txn_object_type: Option<String>,
    pub source: ConfigSource,
}

impl EliminationV2Inputs {
    /// Values that hold for every dimension of the merchant.
    pub fn for_all_dimensions(sr1: f64, sr2: f64, n: f64, source: ConfigSource) -> Self {
        Self {
            sr1,
            sr2,
            n,
            n_prime: None,
            payment_method_type: None,
            payment_method: None,
            txn_object_type: None,
            source,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BooleanOrString;

#[derive(Debug, Serialize, Deserialize)]
pub struct EMIAccountDetails {
    pub emiTenure: Option<i32>,
    pub isEmi: Option<AValue>,
}

pub struct DeciderFlow<'a> {
    pub reader: Reader<DeciderParams>,
    pub logger: &'a mut HashMap<String, String>,
    pub writer: &'a mut DeciderState,
}

impl DeciderFlow<'_> {
    pub fn get(&self) -> &DeciderParams {
        &self.reader.reader
    }

    pub fn state(&self) -> &TenantAppState {
        &self.reader.tenant_state
    }
}

pub async fn initial_decider_flow<'a>(
    decider_params: DeciderParams,
    logger: &'a mut HashMap<String, String>,
    writer: &'a mut DeciderState,
) -> DeciderFlow<'a> {
    let app_state = get_tenant_app_state().await;
    let reader = Reader {
        reader: decider_params,
        tenant_state: (*app_state).clone(),
    };
    DeciderFlow {
        reader,
        logger,
        writer,
    }
}

pub struct Reader<T> {
    pub reader: T,
    pub tenant_state: TenantAppState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SrRoutingDimensions {
    pub card_network: Option<String>,
    pub card_isin: Option<String>,
    pub currency: Option<String>,
    pub country: Option<String>,
    pub auth_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricEntry {
    pub n_value: f64,
    pub success_rate: f64,
    pub sigma_factor: f64,
    pub average_latency: f64,
    pub tp99_latency: f64,
    pub default_success_threshold: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SrMetrics {
    pub dimension: String,
    pub value: MetricEntry,
}

impl PaymentInfo {
    fn preferred_connector_for_routing(&self) -> Option<String> {
        self.preferred_connectors
            .as_ref()
            .and_then(|connectors| connectors.first().cloned())
    }
}

#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod preferred_connectors_contract_tests {
    use super::{GatewayDeciderApproach, PaymentInfo};
    use serde_json::json;

    #[test]
    fn canonical_contract_selects_and_serializes_the_first_connector(
    ) -> Result<(), serde_json::Error> {
        let value = json!({"paymentId":"pay_test", "amount":100, "currency":"CAD",
            "preferredConnectors":["loonio:mca_one", "gigadat:mca_two"],
            "paymentType":"ORDER_PAYMENT", "paymentMethodType":"interac", "paymentMethod":"bank_redirect"});
        let info: PaymentInfo = serde_json::from_value(value)?;
        assert_eq!(
            info.preferred_connector_for_routing().as_deref(),
            Some("loonio:mca_one")
        );
        let serialized = serde_json::to_value(info)?;
        assert_eq!(
            serialized.get("preferredConnectors"),
            Some(&json!(["loonio:mca_one", "gigadat:mca_two"]))
        );
        Ok(())
    }

    #[test]
    fn absent_and_empty_fields_do_not_select_a_connector() -> Result<(), serde_json::Error> {
        let base = json!({"paymentId":"pay_test", "amount":100, "currency":"CAD", "paymentType":"ORDER_PAYMENT", "paymentMethodType":"interac", "paymentMethod":"bank_redirect"});
        let no_preference: PaymentInfo = serde_json::from_value(base.clone())?;
        assert_eq!(no_preference.preferred_connector_for_routing(), None);

        let mut empty = base.clone();
        empty["preferredConnectors"] = json!([]);
        let empty: PaymentInfo = serde_json::from_value(empty)?;
        assert_eq!(empty.preferred_connector_for_routing(), None);
        Ok(())
    }

    #[test]
    fn routing_labels_use_only_connector_names() -> Result<(), serde_json::Error> {
        for suffix in [
            "ROUTING",
            "ALL_DOWNTIME_ROUTING",
            "DOWNTIME_ROUTING",
            "GLOBAL_DOWNTIME_ROUTING",
        ] {
            let label = format!("PREFERRED_CONNECTOR_{suffix}");
            let approach: GatewayDeciderApproach = serde_json::from_value(json!(label.clone()))?;
            assert_eq!(approach.to_string(), label);
            assert_eq!(serde_json::to_value(approach)?, json!(label));
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod stored_gateway_scoring_data_tests {
    use super::{GatewayScoringData, GatewayScoringDataV2, StoredGatewayScoringData};
    use crate::decider::gatewaydecider::utils::{sr_key, sr_key_components};
    use serde_json::json;

    // Old (V1) and new (V2) scoring contexts both read, round-trip, and score the same SR v3 key.
    #[test]
    fn stored_scoring_data_reads_both_formats() -> Result<(), serde_json::Error> {
        let read =
            |value: serde_json::Value| -> Result<(bool, GatewayScoringData), serde_json::Error> {
                let stored: StoredGatewayScoringData = serde_json::from_value(value)?;
                let is_v1 = matches!(stored, StoredGatewayScoringData::V1(_));
                Ok((is_v1, stored.into()))
            };

        // V1 as the deployed /decide writes it: "" card type, UNKNOWN bank code, empty UDFs.
        let (is_v1, old) = read(json!({"merchantId":"m1","paymentMethod":"CARD",
            "paymentMethodType":"CREDIT","orderType":"UNKNOWN","cardType":"","bankCode":"UNKNOWN",
            "authType":"THREE_DS","paymentSource":"FILTERED",
            "isPaymentSourceEnabledForSrRouting":false,
            "isAuthLevelEnabledForSrRouting":false,"isBankLevelEnabledForSrRouting":false,
            "isGriEnabledForElimination":false,"isGriEnabledForSrRouting":false,
            "routingApproach":"PRIORITY_LOGIC","dateCreated":"2026-11-20 09:43:06.030351 +00:00:00",
            "eliminationEnabled":true,"cardIsIn":"555534","cardSwitchProvider":"Mastercard",
            "currency":"BRL","country":"BR","is_legacy_decider_flow":false,
            "gatewayReferenceId":null,
            "udfs":{},"udfs_consumed_for_routing":null}))?;
        assert!(is_v1, "the deployed code's key reads as V1");

        // V1 with the older array-form date also still reads.
        let (is_v1, older) = read(json!({"merchantId":"m2","paymentMethod":"UNKNOWN",
            "paymentMethodType":"","orderType":"UNKNOWN","cardType":null,"bankCode":null,
            "authType":"THREE_DS","paymentSource":"FILTERED",
            "isPaymentSourceEnabledForSrRouting":false,
            "isAuthLevelEnabledForSrRouting":false,"isBankLevelEnabledForSrRouting":false,
            "isGriEnabledForElimination":false,"isGriEnabledForSrRouting":false,
            "routingApproach":"SR_SELECTION_V3_ROUTING",
            "dateCreated":[2026, 322, 12, 20, 43, 479565000, 0, 0, 0],"eliminationEnabled":false,
            "cardIsIn":null,"cardSwitchProvider":null,"currency":"EUR","country":null,
            "is_legacy_decider_flow":false,"gatewayReferenceId":null,"udfs":{},
            "udfs_consumed_for_routing":null}))?;
        assert!(is_v1);
        assert_eq!(older.merchantId, "m2");

        // V2 as this branch writes the same payment: no empty fields, no bank code, no UDFs.
        let v2 = json!({"merchantId":"m1","paymentMethod":"CARD","paymentMethodType":"CREDIT",
            "orderType":"UNKNOWN","authType":"THREE_DS","routingApproach":"PRIORITY_LOGIC",
            "dateCreated":1795167786030_i64,"eliminationEnabled":true,"cardIsIn":"555534",
            "cardSwitchProvider":"Mastercard","currency":"BRL","country":"BR"});
        let (is_v1, new) = read(v2.clone())?;
        assert!(!is_v1, "a V2 key is not mistaken for V1");
        assert_eq!(
            (new.bankCode.as_deref(), new.cardType.as_deref()),
            (None, None)
        );
        assert_eq!(
            serde_json::to_value(GatewayScoringDataV2::from(new.clone()))?,
            v2
        );

        // Older contexts read eligible connectors as absent; a stored list round-trips.
        assert_eq!(
            (
                old.eligibleConnectors.clone(),
                new.eligibleConnectors.clone()
            ),
            (None, None)
        );
        let mut with_eligible = v2.clone();
        with_eligible["eligibleConnectors"] = json!(["checkout:mca_cko", "worldpay:mca_wp"]);
        let (is_v1, with_eligible_read) = read(with_eligible.clone())?;
        assert!(!is_v1);
        assert_eq!(
            serde_json::to_value(GatewayScoringDataV2::from(with_eligible_read))?,
            with_eligible
        );

        // A real bank code is kept.
        let mut with_bank = v2.clone();
        with_bank["bankCode"] = json!("HDFC");
        let (_, with_bank_read) = read(with_bank.clone())?;
        assert_eq!(
            serde_json::to_value(GatewayScoringDataV2::from(with_bank_read))?,
            with_bank
        );

        // Old and new keys of one payment score the same SR v3 key, from the same instant.
        let fields = [
            "card_network",
            "card_is_in",
            "currency",
            "country",
            "auth_type",
        ]
        .map(String::from);
        let key = |data: &GatewayScoringData| sr_key(&sr_key_components(data, true, &fields, None));
        assert_eq!(
            key(&old),
            "{gw_sr_v3_score_m1_UNKNOWN_CREDIT_CARD_Mastercard_555534_BRL_BR_THREE_DS"
        );
        assert_eq!(key(&old), key(&new));
        assert_eq!((new.dateCreated - old.dateCreated).whole_milliseconds(), 0);
        Ok(())
    }
}

// These requests name no payment.
crate::impl_api_event_payload!(DomainDeciderRequest);

impl crate::analytics::payload::ApiEventPayload for DomainDeciderRequestForApiCallV2 {
    fn payment_id(&self) -> Option<&str> {
        Some(Self::payment_id(self))
    }
}

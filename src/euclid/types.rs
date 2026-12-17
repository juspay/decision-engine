use super::ast::ConnectorInfo;
use crate::euclid::ast::{Output, Program, ValueType};
use crate::storage::backend::schema;
use diesel::prelude::AsChangeset;
use diesel::Identifiable;
use diesel::Insertable;
use diesel::{Queryable, Selectable};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    ops::Deref,
};
use time::PrimitiveDateTime;

pub type Metadata = HashMap<String, serde_json::Value>;

#[derive(Debug, Clone, Serialize, strum::Display, PartialEq)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum DataType {
    Number,
    EnumVariant,
    MetadataValue,
    StrValue,
    GlobalRef,
}

#[derive(Clone, Debug, Serialize, Deserialize, crate::auth::MerchantScoped)]
pub struct RoutingRule {
    pub rule_id: Option<String>,
    pub name: String,
    /// Optional, and null on the wire: Hyperswitch's own column is nullable. Stored as an empty
    /// string, which is what the column requires.
    #[serde(default)]
    pub description: Option<String>,
    #[merchant]
    pub created_by: String,
    pub algorithm: StaticRoutingAlgorithm,
    #[serde(default)]
    pub algorithm_for: AlgorithmType,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, strum::Display)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum StaticRoutingAlgorithm {
    Single(Box<ConnectorInfo>),
    Priority(Vec<ConnectorInfo>),
    VolumeSplit(Vec<super::ast::VolumeSplit<ConnectorInfo>>),
    Advanced(Program),
    AbTest(Box<ABTestData>),
    /// Volume-commitment contract configuration — a stored document, not an evaluable
    /// algorithm. Must ride the `algorithm_for = "volume_commitment"` slot (validated), so the
    /// payment/payout/3DS evaluate paths never see it.
    VolumeContract(Box<super::volume_contract::VolumeContractConfig>),
}

/// Per-arm routing overrides for A/B experiments. Applied inside scoring_flow / the
/// multi-objective post-step before gateway selection, so no isolated score pools are
/// needed. All fields are optional — an absent field falls through to the merchant
/// config / feature flag / default, exactly as if no override were present.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SrConfigOverride {
    /// Share of traffic (0–100) sent to non-top gateways to keep scores fresh (explore-exploit).
    /// Overrides `defaultHedgingPercent` from the merchant's SR config.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hedging_percent: Option<f64>,
    /// SR score threshold (0–1) below which a gateway is eliminated from routing.
    /// Overrides the merchant's elimination rule threshold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elimination_threshold: Option<f64>,
    /// Whether the multi-objective (cost-aware) post-step runs for this arm. Overrides the
    /// merchant `cost_savings_enabled` flag / per-request value. Used by the
    /// "Turn cost on" experiment (control = false, variant = true).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_multi_objective: Option<bool>,
    /// Merchant margin (fraction of ticket) the multi-objective EV ranking applies for this
    /// arm. Overrides `SuccessRateData.margin`. Lower margin lets cost win more often.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    /// Whether this arm honors autopilot-calibrated (source = "autopilot") bucket/hedging
    /// sub-level config. When `false`, autopilot-sourced entries are skipped and the arm
    /// falls back to the merchant's manual/default config. Used by the "Autopilot value"
    /// experiment (control = false → manual, variant = true → live autopilot).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_autopilot: Option<bool>,
}

/// The routing API an experiment is applied on. Each endpoint applies only the arm layers it
/// supports: `/routing/evaluate` the rule layer, `/decide-gateway` the SR layer, and
/// `/routing/hybrid` both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExperimentEndpoint {
    HybridRouting,
    DecideGateway,
    Evaluate,
    /// An endpoint name this build does not know. Never matches a live endpoint.
    #[serde(other)]
    Unknown,
}

impl ExperimentEndpoint {
    pub const ALL: [Self; 3] = [Self::HybridRouting, Self::DecideGateway, Self::Evaluate];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HybridRouting => "hybrid_routing",
            Self::DecideGateway => "decide_gateway",
            Self::Evaluate => "evaluate",
            Self::Unknown => "unknown",
        }
    }
}

/// One side of an A/B experiment, as a bundle of routing layers. An absent layer is not applied
/// by that arm; an endpoint that supports the layer runs without it (no rule → the request's
/// fallback connectors, no SR layer → the merchant's live SR config).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExperimentArm {
    /// Saved routing algorithm (single / priority / volume split / rule-based) that produces the
    /// arm's candidate connectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_algorithm_id: Option<String>,
    /// SR routing with per-arm overrides (autopilot, cost savings, hedging, elimination).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sr: Option<SrConfigOverride>,
}

impl ExperimentArm {
    pub fn is_empty(&self) -> bool {
        self.rule_algorithm_id.is_none() && self.sr.is_none()
    }
}

/// Algorithm id the single-strategy arm format uses for "SR routing" rather than a saved
/// algorithm.
pub const SR_ROUTING_ARM_ID: &str = "sr_routing";

/// Arm id the single-variant format records its variant under.
pub const LEGACY_VARIANT_ARM_ID: &str = "variant";
/// Arm id the control arm is recorded under. No variant may use it.
pub const CONTROL_ARM_ID: &str = "control";
/// Most variants one experiment may run beside its control.
pub const MAX_EXPERIMENT_VARIANTS: usize = 5;
/// Most traffic all variants together may take, so control always keeps the majority.
pub const MAX_TOTAL_VARIANT_SPLIT_PCT: u32 = 50;

/// One variant of a multi-variant experiment: an arm, its id and its share of traffic.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExperimentVariant {
    /// Stable id the variant's decisions are recorded under (`variant_arm` in analytics). Unique
    /// within the experiment and never `control`.
    pub id: String,
    /// Display name. Absent shows the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Percentage of traffic routed to this variant.
    pub split_pct: u8,
    #[serde(flatten)]
    pub arm: ExperimentArm,
    /// Set when the auth-rate guardrail stopped this variant while the experiment kept running.
    /// Its payments are then routed by the live setup, untracked, like payments the experiment
    /// doesn't cover. A deliberate activation clears it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
}

fn is_zero_pct(pct: &u8) -> bool {
    *pct == 0
}

/// The largest `min_sample_size` an experiment can have, which bounds the payments it routes (at
/// most twice the target, per comparison, while outcomes catch up).
pub const MAX_SAMPLE_SIZE: u32 = 500_000;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ABTestData {
    /// Layered control arm. When present it defines control and the single-strategy control
    /// fields below are ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<ExperimentArm>,
    /// Variants compared against control, each with its own traffic share. When present they
    /// define the experiment's variants and every single-variant field (`variant`,
    /// `variant_algorithm_id`, `variant_sr_config`, `variant_split_pct`) is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variants: Option<Vec<ExperimentVariant>>,
    /// Single-variant format: the one layered variant arm, recorded as `variant`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<ExperimentArm>,
    /// Endpoints the experiment splits traffic on. Absent means every endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoints: Option<Vec<ExperimentEndpoint>>,
    /// Single-strategy arm format: `sr_routing` or a saved algorithm id, read as an arm with only
    /// that layer (see `ab_test::arms::resolved_arm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_algorithm_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_algorithm_id: Option<String>,
    /// Single-variant format: percentage of traffic routed to the variant arm (1–50). Zero, and
    /// left out of the stored definition, for multi-variant experiments.
    #[serde(default, skip_serializing_if = "is_zero_pct")]
    pub variant_split_pct: u8,
    /// The experiment's size: resolved payments (with an outcome) each comparison, control plus a
    /// variant, collects. Its results report a significance verdict at this many, and the
    /// experiment then completes and the active rule routes every payment again. It also completes
    /// once a comparison has routed twice this many, should outcomes stop arriving. At most
    /// [`MAX_SAMPLE_SIZE`].
    pub min_sample_size: u32,
    /// Stop a variant for new payments when its auth rate is more than this many pp below control
    /// and the drop is statistically clear (see `ab_test::guardrail::is_breached`).
    pub guardrail_threshold_pp: f64,
    /// SR overrides for a single-strategy `sr_routing` variant arm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_sr_config: Option<SrConfigOverride>,
    /// SR overrides for a single-strategy `sr_routing` control arm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_sr_config: Option<SrConfigOverride>,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
    strum::Display,
    strum::EnumString,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum AlgorithmType {
    #[default]
    Payment,
    Payout,
    ThreeDsAuthentication,
    /// Activation slot for the merchant's volume-commitment contract document. Not an
    /// evaluable routing flow.
    VolumeCommitment,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq, crate::auth::MerchantScoped)]
pub struct RoutingRequest {
    pub payment_id: Option<String>,
    #[merchant]
    pub created_by: String,
    pub fallback_output: Option<Vec<ConnectorInfo>>,
    pub parameters: HashMap<String, Option<ValueType>>,
    /// Transaction type whose active rule should be evaluated; absent keeps the
    /// legacy type-blind lookup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub algorithm_for: Option<String>,
}

/// One evaluation in a batch request: only the parameters (and optional payment id)
/// differ per entry; everything shared lives on `RoutingBatchRequest`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RoutingBatchEntry {
    pub payment_id: Option<String>,
    pub parameters: HashMap<String, Option<ValueType>>,
}

/// Evaluates the caller's active algorithm against several parameter sets in one round
/// trip. The algorithm is resolved and parsed once; results are positional.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, crate::auth::MerchantScoped)]
pub struct RoutingBatchRequest {
    #[merchant]
    pub created_by: String,
    pub fallback_output: Option<Vec<ConnectorInfo>>,
    /// Transaction type whose active rule should be evaluated; absent keeps the
    /// legacy type-blind lookup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub algorithm_for: Option<String>,
    pub requests: Vec<RoutingBatchEntry>,
}

/// Positional results for a batch evaluation. An entry the engine could not evaluate
/// has `status: "error"` and empty outputs, so one failing entry does not fail the rest.
#[derive(Debug, serde::Serialize)]
pub struct RoutingBatchResponse {
    pub results: Vec<RoutingEvaluateResponse>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BackendOutput {
    pub rule_name: Option<String>,
    pub output: Output,
    pub evaluated_output: Vec<ConnectorInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RoutingDictionaryRecord {
    pub rule_id: String,
    pub name: String,
    pub algorithm_for: String,
    pub created_at: time::PrimitiveDateTime,
    pub modified_at: time::PrimitiveDateTime,
}

impl RoutingDictionaryRecord {
    pub fn new(
        rule_id: String,
        name: String,
        algorithm_for: String,
        created_at: time::PrimitiveDateTime,
        modified_at: time::PrimitiveDateTime,
    ) -> Self {
        Self {
            rule_id,
            name,
            algorithm_for,
            created_at,
            modified_at,
        }
    }
}

#[derive(
    Debug, Default, Clone, serde::Serialize, serde::Deserialize, crate::auth::MerchantScoped,
)]
pub struct SrDimensionConfig {
    #[merchant]
    pub merchant_id: String,
    pub paymentInfo: SrDimensionInfo,
}

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct SrDimensionInfo {
    pub udfs: Vec<i32>,
    pub fields: Option<Vec<String>>,
}
pub const ELIGIBLE_DIMENSIONS: [&str; 5] = [
    "currency",
    "country",
    "auth_type",
    "card_is_in",
    "card_network",
];
#[derive(Debug, serde::Serialize)]
pub struct RoutingEvaluateResponse {
    pub payment_id: Option<String>,
    pub status: String,
    pub output: serde_json::Value,
    pub evaluated_output: Vec<ConnectorInfo>,
    pub eligible_connectors: Vec<ConnectorInfo>,
    /// Why `evaluated_output` holds what it does. `status` reports several of these as
    /// `default_selection`; `/decide` reports each one by name.
    #[serde(skip)]
    pub selection: RuleSelection,
    /// The name of the advanced-algorithm rule whose conditions matched, even when its
    /// connectors were then narrowed to the eligible ones. `None` for other algorithm types and
    /// when no rule matched.
    #[serde(skip)]
    pub matched_rule: Option<String>,
}

/// How the rule layer arrived at its connectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuleSelection {
    /// A rule, or a single, priority or volume-split algorithm, chose the connectors.
    Matched,
    /// No rule matched and no candidates were supplied, so the algorithm's default selection
    /// answered.
    #[default]
    DefaultSelection,
    /// No rule matched, so the supplied candidates answered in their own order.
    NoRuleMatched,
    /// None of the connectors the rule chose were candidates, so the candidates answered.
    OutputNotEligible,
    /// Some connectors the rule chose were not candidates and were dropped.
    OutputPartiallyEligible,
    /// The merchant has no active algorithm, so the candidates answered.
    NoActiveAlgorithm,
}

// #[derive(AsChangeset, Debug, Clone, Identifiable, Insertable, Queryable, Selectable)]
#[derive(
    AsChangeset,
    Insertable,
    Debug,
    serde::Serialize,
    serde::Deserialize,
    Identifiable,
    Queryable,
    Selectable,
)]
#[diesel(table_name = schema::routing_algorithm)]
pub struct RoutingAlgorithm {
    pub id: String,
    pub created_by: String,
    pub name: String,
    pub description: String,
    // #[cfg(feature = "mysql")]
    pub algorithm_data: String,
    pub algorithm_for: String,
    // #[cfg(feature = "postgres")]
    // pub algorithm_data: serde_json::Value,
    #[cfg(feature = "postgres")]
    pub metadata: Option<serde_json::Value>,
    #[cfg(feature = "mysql")]
    pub metadata: Option<String>,
    pub created_at: PrimitiveDateTime,
    pub modified_at: PrimitiveDateTime,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct JsonifiedRoutingAlgorithm {
    pub id: String,
    pub created_by: String,
    pub name: String,
    pub description: String,
    pub algorithm_data: serde_json::Value,
    pub algorithm_for: String,
    pub created_at: PrimitiveDateTime,
    pub modified_at: PrimitiveDateTime,
}

impl From<RoutingAlgorithm> for JsonifiedRoutingAlgorithm {
    fn from(ra: RoutingAlgorithm) -> Self {
        let algorithm_data: serde_json::Value =
            serde_json::from_str(&ra.algorithm_data).unwrap_or_else(|_| serde_json::Value::Null);
        Self {
            id: ra.id,
            created_by: ra.created_by,
            name: ra.name,
            description: ra.description,
            algorithm_data,
            algorithm_for: ra.algorithm_for,
            created_at: ra.created_at,
            modified_at: ra.modified_at,
        }
    }
}

#[derive(
    AsChangeset, Insertable, Debug, serde::Serialize, serde::Deserialize, Identifiable, Queryable,
)]
#[diesel(table_name = schema::routing_algorithm_mapper)]
#[diesel(primary_key(id))]
pub struct RoutingAlgorithmMapper {
    pub id: i32,
    pub created_by: String,
    pub routing_algorithm_id: String,
    pub algorithm_for: String,
}

#[derive(Insertable, Debug, serde::Serialize, serde::Deserialize)]
#[diesel(table_name = schema::routing_algorithm_mapper)]
pub struct RoutingAlgorithmMapperNew {
    pub created_by: String,
    pub routing_algorithm_id: String,
    pub algorithm_for: String,
}

impl RoutingAlgorithmMapperNew {
    pub fn new(created_by: String, routing_algorithm_id: String, algorithm_for: String) -> Self {
        Self {
            created_by,
            routing_algorithm_id,
            algorithm_for,
        }
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, crate::auth::MerchantScoped)]
pub struct ActivateRoutingConfigRequest {
    #[merchant]
    pub created_by: String,
    pub routing_algorithm_id: String,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, crate::auth::MerchantScoped)]
pub struct DeactivateRoutingConfigRequest {
    #[merchant]
    pub created_by: String,
    pub routing_algorithm_id: String,
}

/// Delete an existing routing algorithm (e.g. an A/B experiment). Only permitted while the
/// algorithm is inactive.
#[derive(Debug, serde::Serialize, serde::Deserialize, crate::auth::MerchantScoped)]
pub struct DeleteRoutingConfigRequest {
    #[merchant]
    pub created_by: String,
    pub routing_algorithm_id: String,
}

/// Edit an existing (inactive) routing algorithm in place — updates its name/description and
/// algorithm definition without minting a new id.
#[derive(Debug, serde::Serialize, serde::Deserialize, crate::auth::MerchantScoped)]
pub struct UpdateRoutingConfigRequest {
    #[merchant]
    pub created_by: String,
    pub routing_algorithm_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub algorithm: StaticRoutingAlgorithm,
}

#[derive(AsChangeset, Debug, serde::Serialize, serde::Deserialize, Queryable, Selectable)]
#[diesel(table_name = schema::routing_algorithm_mapper)]
pub struct RoutingAlgorithmMapperUpdate {
    pub routing_algorithm_id: String,
    pub algorithm_for: String,
}

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum InterpreterErrorType {
    #[error("Invalid key received '{0}'")]
    InvalidKey(String),
    #[error("Invalid Comparison")]
    InvalidComparison,
    #[error("Invalid Output '{0}'")]
    OutputEvaluationFailed(String),
}

#[derive(Debug, Clone, Serialize, thiserror::Error)]
pub struct InterpreterError {
    pub error_type: InterpreterErrorType,
    pub metadata: HashMap<String, serde_json::Value>,
}

impl fmt::Display for InterpreterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        InterpreterErrorType::fmt(&self.error_type, f)
    }
}

/// Scalar routing keys, and the list key whose conditions are matched against each.
const LIST_KEY_ALIASES: [(&str, &str); 2] = [
    ("card_bin", "card_bins"),
    ("extended_card_bin", "extended_card_bins"),
];

#[derive(Debug)]
pub struct Context(HashMap<String, Option<ValueType>>);
impl Context {
    /// Gives each list key the value its conditions match against; requests supply only the scalar.
    pub fn new(mut parameters: HashMap<String, Option<ValueType>>) -> Self {
        for (scalar, list) in LIST_KEY_ALIASES {
            // A caller that supplied the list key itself keeps what it sent.
            if parameters.contains_key(list) {
                continue;
            }
            let value = match parameters.get(scalar) {
                Some(Some(value @ ValueType::StrValue(_))) => value.clone(),
                _ => continue,
            };
            parameters.insert(list.to_string(), Some(value));
        }
        Self(parameters)
    }
}
impl Deref for Context {
    type Target = HashMap<String, Option<ValueType>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KeyDataType {
    #[serde(rename = "integer")]
    Integer,
    #[serde(rename = "enum")]
    Enum,
    #[serde(rename = "udf")]
    Udf,
    #[serde(rename = "str_value")]
    StrValue,
    #[serde(rename = "global_ref")]
    GlobalRef,
    /// A list of strings in the condition, matched against the one value the payment supplies.
    #[serde(rename = "str_value_array")]
    StrValueArray,
}

impl KeyDataType {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Integer => "integer",
            Self::Enum => "enum",
            Self::Udf => "udf",
            Self::StrValue => "str_value",
            Self::GlobalRef => "global_ref",
            Self::StrValueArray => "str_value_array",
        }
    }
}

/// Represents a key configuration in the TOML file
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct KeyConfig {
    #[serde(rename = "type")]
    pub data_type: KeyDataType,
    #[serde(default)]
    pub values: Option<String>,
    #[serde(default)]
    pub min_value: Option<i64>,
    #[serde(default)]
    pub max_value: Option<i64>,
    #[serde(default)]
    pub min_length: Option<usize>,
    #[serde(default)]
    pub max_length: Option<usize>,
    #[serde(default)]
    pub exact_length: Option<usize>,
    #[serde(default)]
    pub regex: Option<String>,
}

impl KeyConfig {
    pub fn has_validation_constraints(&self) -> bool {
        self.min_value.is_some()
            || self.max_value.is_some()
            || self.min_length.is_some()
            || self.max_length.is_some()
            || self.exact_length.is_some()
            || self.regex.is_some()
    }

    pub fn build_validation_rules(&self) -> Result<FieldValidationRules, String> {
        let regex_pattern = match &self.regex {
            Some(pattern) => Some(
                regex::Regex::new(pattern)
                    .map_err(|e| format!("Invalid regex pattern '{}': {}", pattern, e))?,
            ),
            None => None,
        };

        Ok(FieldValidationRules {
            min_value: self.min_value,
            max_value: self.max_value,
            min_length: self.min_length,
            max_length: self.max_length,
            exact_length: self.exact_length,
            regex_pattern,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct FieldValidationRules {
    pub min_value: Option<i64>,
    pub max_value: Option<i64>,
    pub min_length: Option<usize>,
    pub max_length: Option<usize>,
    pub exact_length: Option<usize>,
    pub regex_pattern: Option<regex::Regex>,
}

/// Structure for the [keys] section in the TOML
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
pub struct KeysConfig {
    /// Ordered, because this map is served verbatim by `/config/routing-keys` and the dashboard
    /// takes the first entry as the default field of a new rule condition. A `HashMap` iterates in
    /// an order that its per-process random seed decides, so both that default and the order of the
    /// field dropdown changed on every restart.
    #[serde(flatten)]
    pub keys: BTreeMap<String, KeyConfig>,
}

impl KeysConfig {
    /// Sets the keys that name payment methods from the code's vocabulary, replacing any the
    /// config file declares, so the rule engine, the dashboard and request checks agree. See
    /// [`crate::types::payment_instrument::payment_method_routing_keys`].
    pub fn with_payment_method_keys(mut self) -> Self {
        for (key, values) in crate::types::payment_instrument::payment_method_routing_keys() {
            self.keys.insert(
                key,
                KeyConfig {
                    data_type: KeyDataType::Enum,
                    values: Some(values.join(", ")),
                    min_value: None,
                    max_value: None,
                    min_length: None,
                    max_length: None,
                    exact_length: None,
                    regex: None,
                },
            );
        }
        self
    }

    /// Declares a list key beside each scalar BIN key, so a rule can match a payment's BIN against
    /// a list of them. The environment TOMLs that sandbox and production mount are owned by infra,
    /// so this is what makes the keys exist there; a declaration in the file is replaced.
    ///
    /// Constraints are taken from the scalar key, which is also the key whose value the list is
    /// matched against ([`LIST_KEY_ALIASES`]), so the two cannot disagree about what a BIN is.
    pub fn with_bin_list_keys(mut self) -> Self {
        for (scalar, list) in LIST_KEY_ALIASES {
            let Some(source) = self.keys.get(scalar) else {
                continue;
            };
            self.keys.insert(
                list.to_string(),
                KeyConfig {
                    data_type: KeyDataType::StrValueArray,
                    ..source.clone()
                },
            );
        }
        self
    }
}

/// The complete TOML configuration structure
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
pub struct TomlConfig {
    pub keys: KeysConfig,
}

// These requests name no payment.
crate::impl_api_event_payload!(
    ActivateRoutingConfigRequest,
    DeactivateRoutingConfigRequest,
    RoutingBatchRequest,
    RoutingRule,
    SrDimensionConfig,
    DeleteRoutingConfigRequest,
    UpdateRoutingConfigRequest
);

impl crate::analytics::payload::ApiEventPayload for RoutingRequest {
    fn payment_id(&self) -> Option<&str> {
        self.payment_id.as_deref()
    }
}

#[cfg(test)]
mod list_key_tests {
    use super::*;

    fn context_of(pairs: Vec<(&str, Option<ValueType>)>) -> Context {
        Context::new(
            pairs
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect::<HashMap<_, _>>(),
        )
    }

    fn str_value(value: &str) -> Option<ValueType> {
        Some(ValueType::StrValue(value.to_string()))
    }

    /// A scalar BIN key as the environment TOMLs declare it.
    fn scalar_key(exact_length: u8) -> KeyConfig {
        KeyConfig {
            data_type: KeyDataType::StrValue,
            values: None,
            min_value: None,
            max_value: None,
            min_length: None,
            max_length: None,
            exact_length: Some(exact_length.into()),
            regex: Some(format!("^[0-9]{{{exact_length}}}$")),
        }
    }

    fn keys_of(pairs: Vec<(&str, KeyConfig)>) -> KeysConfig {
        KeysConfig {
            keys: pairs
                .into_iter()
                .map(|(key, config)| (key.to_string(), config))
                .collect(),
        }
    }

    #[test]
    fn a_list_key_is_declared_beside_each_scalar() {
        let injected = keys_of(vec![
            ("card_bin", scalar_key(6)),
            ("extended_card_bin", scalar_key(8)),
        ])
        .with_bin_list_keys();

        for key in ["card_bins", "extended_card_bins"] {
            assert_eq!(
                injected.keys.get(key).map(|config| &config.data_type),
                Some(&KeyDataType::StrValueArray),
                "{key}"
            );
        }
    }

    #[test]
    fn a_list_key_inherits_what_a_bin_is_from_its_scalar() {
        // Taken from the scalar rather than written out again, so the two cannot disagree.
        let injected = keys_of(vec![("card_bin", scalar_key(6))]).with_bin_list_keys();

        let listed = injected.keys.get("card_bins").expect("card_bins declared");
        assert_eq!(listed.exact_length, Some(6));
        assert_eq!(listed.regex.as_deref(), Some("^[0-9]{6}$"));
    }

    #[test]
    fn no_list_key_is_declared_without_its_scalar() {
        // An environment without extended_card_bin gets no list key matched against nothing.
        let injected = keys_of(vec![("card_bin", scalar_key(6))]).with_bin_list_keys();

        assert!(injected.keys.contains_key("card_bins"));
        assert!(!injected.keys.contains_key("extended_card_bins"));
    }

    #[test]
    fn a_declaration_in_the_file_is_replaced() {
        // The infra-owned TOMLs are not authoritative for these keys; the code is.
        let injected = keys_of(vec![
            ("card_bin", scalar_key(6)),
            ("card_bins", scalar_key(4)),
        ])
        .with_bin_list_keys();

        let listed = injected.keys.get("card_bins").expect("card_bins declared");
        assert_eq!(listed.data_type, KeyDataType::StrValueArray);
        assert_eq!(listed.exact_length, Some(6));
    }

    #[test]
    fn the_list_key_type_round_trips_through_serde() {
        let parsed: KeyDataType =
            serde_json::from_str(r#""str_value_array""#).expect("the wire name parses");
        assert_eq!(parsed, KeyDataType::StrValueArray);
        assert_eq!(parsed.as_str(), "str_value_array");
        assert_eq!(
            serde_json::to_string(&KeyDataType::StrValueArray).expect("serializes"),
            r#""str_value_array""#
        );
    }

    #[test]
    fn a_scalar_is_mirrored_onto_its_list_key() {
        let ctx = context_of(vec![
            ("card_bin", str_value("424242")),
            ("extended_card_bin", str_value("42424242")),
        ]);
        assert_eq!(ctx.get("card_bins"), Some(&str_value("424242")));
        assert_eq!(ctx.get("extended_card_bins"), Some(&str_value("42424242")));
    }

    #[test]
    fn a_caller_supplied_list_value_is_kept() {
        let ctx = context_of(vec![
            ("card_bin", str_value("424242")),
            ("card_bins", str_value("555555")),
        ]);
        assert_eq!(ctx.get("card_bins"), Some(&str_value("555555")));
    }

    #[test]
    fn no_list_key_is_added_without_its_scalar() {
        let ctx = context_of(vec![("amount", Some(ValueType::Number(1000)))]);
        assert!(!ctx.contains_key("card_bins"));
        assert!(!ctx.contains_key("extended_card_bins"));
    }

    #[test]
    fn a_scalar_that_is_not_a_string_is_left_alone() {
        // Only strings are compared against a list, so a number is not mirrored.
        let ctx = context_of(vec![("card_bin", Some(ValueType::Number(424242)))]);
        assert!(!ctx.contains_key("card_bins"));
    }

    #[test]
    fn an_absent_scalar_value_adds_nothing() {
        let ctx = context_of(vec![("card_bin", None)]);
        assert!(!ctx.contains_key("card_bins"));
    }
}

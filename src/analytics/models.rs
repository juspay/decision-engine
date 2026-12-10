use serde::{Deserialize, Serialize};

use crate::analytics::flow::{
    AnalyticsRoute, SUMMARY_KIND_DYNAMIC, SUMMARY_KIND_HYBRID, SUMMARY_KIND_PREVIEW,
};

pub const MAX_ANALYTICS_LOOKBACK_MS: i64 = 18 * 30 * 24 * 60 * 60 * 1000;
pub const MIN_ANALYTICS_PAGE: usize = 1;
pub const MIN_ANALYTICS_PAGE_SIZE: usize = 1;
pub const MAX_ANALYTICS_PAGE_SIZE: usize = 50;
pub const DEFAULT_ANALYTICS_PAGE_SIZE: usize = 10;
pub const DEFAULT_PAYMENT_AUDIT_PAGE_SIZE: usize = 20;
/// The payment audit pages up to 100 payments; each page is one keyed lookup, not a scan.
pub const MAX_PAYMENT_AUDIT_PAGE_SIZE: usize = 100;

pub fn normalise_page(page: Option<u32>) -> usize {
    page.unwrap_or(MIN_ANALYTICS_PAGE as u32)
        .max(MIN_ANALYTICS_PAGE as u32) as usize
}

pub fn normalise_page_size(page_size: Option<u32>, default: usize) -> usize {
    normalise_page_size_up_to(page_size, default, MAX_ANALYTICS_PAGE_SIZE)
}

/// Like [`normalise_page_size`], with its own upper bound.
pub fn normalise_page_size_up_to(page_size: Option<u32>, default: usize, max: usize) -> usize {
    page_size
        .unwrap_or(default as u32)
        .clamp(MIN_ANALYTICS_PAGE_SIZE as u32, max as u32) as usize
}

fn normalise_gateways(raw: Option<String>) -> Vec<String> {
    raw.into_iter()
        .flat_map(|value| value.split(',').map(str::to_owned).collect::<Vec<_>>())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

/// Which decision family the analytics charts read. `/decide_gateway` and `/routing/hybrid`
/// both run the same decider and record the same columns, but under different flow types and
/// with the decider payload nested one level deeper in `details`. Every decision-based metric
/// resolves its flow type and JSON paths through this so the two never have to be special-cased
/// at the call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsRoutingKind {
    #[default]
    MultiObjective,
    Hybrid,
}

impl AnalyticsRoutingKind {
    pub fn from_query(value: Option<&str>) -> Self {
        match value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("hybrid") => Self::Hybrid,
            _ => Self::MultiObjective,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MultiObjective => "multi_objective",
            Self::Hybrid => "hybrid",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsQuery {
    pub merchant_id: String,
    pub range: AnalyticsRange,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub page: usize,
    pub page_size: usize,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub card_network: Option<String>,
    pub card_is_in: Option<String>,
    pub currency: Option<String>,
    pub country: Option<String>,
    pub auth_type: Option<String>,
    pub gateways: Vec<String>,
    pub routing_kind: AnalyticsRoutingKind,
}

impl AnalyticsQuery {
    #[allow(clippy::too_many_arguments)]
    pub fn from_request(
        merchant_id: String,
        range: Option<String>,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        page: Option<u32>,
        page_size: Option<u32>,
        payment_method_type: Option<String>,
        payment_method: Option<String>,
        card_network: Option<String>,
        card_is_in: Option<String>,
        currency: Option<String>,
        country: Option<String>,
        auth_type: Option<String>,
        gateways: Option<String>,
        routing_kind: Option<String>,
    ) -> Self {
        let range = AnalyticsRange::from_query(range.as_deref());
        let (start_ms, end_ms) = match (start_ms, end_ms) {
            (Some(start_ms), Some(end_ms)) if start_ms >= 0 && end_ms > start_ms => {
                (Some(start_ms), Some(end_ms))
            }
            _ => (None, None),
        };

        Self {
            merchant_id,
            range,
            start_ms,
            end_ms,
            page: normalise_page(page),
            page_size: normalise_page_size(page_size, DEFAULT_ANALYTICS_PAGE_SIZE),
            payment_method_type: payment_method_type.filter(|value| !value.is_empty()),
            payment_method: payment_method.filter(|value| !value.is_empty()),
            card_network: card_network.filter(|value| !value.is_empty()),
            card_is_in: card_is_in.filter(|value| !value.is_empty()),
            currency: currency.filter(|value| !value.is_empty()),
            country: country.filter(|value| !value.is_empty()),
            auth_type: auth_type.filter(|value| !value.is_empty()),
            gateways: normalise_gateways(gateways),
            routing_kind: AnalyticsRoutingKind::from_query(routing_kind.as_deref()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsRange {
    M15,
    H1,
    H12,
    D1,
    W1,
}

impl AnalyticsRange {
    pub fn from_query(value: Option<&str>) -> Self {
        match value {
            Some("15m") => Self::M15,
            Some("12h") => Self::H12,
            Some("1d") => Self::D1,
            Some("1w") => Self::W1,
            _ => Self::H1,
        }
    }

    pub fn window_ms(&self) -> i64 {
        match self {
            Self::M15 => 15 * 60 * 1000,
            Self::H1 => 60 * 60 * 1000,
            Self::H12 => 12 * 60 * 60 * 1000,
            Self::D1 => 24 * 60 * 60 * 1000,
            Self::W1 => 7 * 24 * 60 * 60 * 1000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsKpi {
    pub label: String,
    pub value: String,
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartRetryTrigger {
    pub gateway: String,
    pub error_code: Option<String>,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartRetryFallback {
    pub gateway: String,
    pub retried: u64,
    pub recovered: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartRetryStats {
    pub retried_count: u64,
    pub recovered_count: u64,
    pub by_trigger: Vec<SmartRetryTrigger>,
    pub by_fallback: Vec<SmartRetryFallback>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsGatewayVolume {
    pub gateway: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsOverviewTotals {
    pub request_count: i64,
    pub error_count: i64,
    pub auth_rate: AnalyticsAuthRate,
    pub gateway_volumes: Vec<AnalyticsGatewayVolume>,
    pub requests_by_route: Vec<AnalyticsRouteHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsOverviewResponse {
    pub merchant_id: String,
    pub totals: AnalyticsOverviewTotals,
    pub kpis: Vec<AnalyticsKpi>,
    pub route_hits: Vec<AnalyticsRouteHit>,
    pub top_scores: Vec<GatewayScoreSnapshot>,
    pub top_errors: Vec<AnalyticsErrorSummary>,
    pub top_rules: Vec<AnalyticsRuleHit>,
    pub smart_retry_stats: SmartRetryStats,
    pub auth_rate: AnalyticsAuthRate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hybrid_split: Option<AnalyticsHybridSplit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsAuthRate {
    pub success_count: i64,
    pub failure_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsHybridSplit {
    pub decisions: i64,
    pub dynamic_success: i64,
    pub dynamic_fallback: i64,
    pub dynamic_skipped: i64,
    pub static_decided: i64,
    pub failed: i64,
    pub static_connectors: Vec<AnalyticsHybridConnectorPick>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsHybridConnectorPick {
    pub connector: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsRouteHit {
    pub route: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayScoreSnapshot {
    pub merchant_id: Option<String>,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub gateway: Option<String>,
    pub score_value: Option<f64>,
    pub sigma_factor: Option<f64>,
    pub average_latency: Option<f64>,
    pub tp99_latency: Option<f64>,
    pub transaction_count: Option<i64>,
    pub last_updated_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayScoreSeriesPoint {
    pub bucket_ms: i64,
    pub merchant_id: Option<String>,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub gateway: Option<String>,
    pub score_value: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsGatewayScoresResponse {
    pub merchant_id: String,
    pub range: String,
    pub snapshots: Vec<GatewayScoreSnapshot>,
    pub series: Vec<GatewayScoreSeriesPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsDecisionPoint {
    pub bucket_ms: i64,
    pub routing_approach: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsDecisionResponse {
    pub merchant_id: String,
    pub range: String,
    pub tiles: Vec<AnalyticsKpi>,
    pub series: Vec<AnalyticsDecisionPoint>,
    pub approaches: Vec<AnalyticsRuleHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsGatewaySharePoint {
    pub bucket_ms: i64,
    pub gateway: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsRoutingStatsResponse {
    pub merchant_id: String,
    pub range: String,
    pub gateway_share: Vec<AnalyticsGatewaySharePoint>,
    pub top_rules: Vec<AnalyticsRuleHit>,
    pub sr_trend: Vec<GatewayScoreSeriesPoint>,
    pub available_filters: RoutingFilterOptions,
}

/// The payment attribute the transaction timeline splits traffic by. Each maps to one column on
/// the decision event, so the dimension can never name an arbitrary column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineDimension {
    Connector,
    PaymentMethodType,
    PaymentMethod,
    CardNetwork,
    Currency,
    Country,
    AuthType,
    /// The SR dimension the decision scored in (`routing_dimension`, e.g.
    /// `ORDER_PAYMENT, CREDIT, CARD, VISA, USD`).
    SrDimension,
}

impl TimelineDimension {
    /// Every split, in the order the dashboard offers them.
    pub const ALL: [Self; 8] = [
        Self::Connector,
        Self::SrDimension,
        Self::PaymentMethod,
        Self::PaymentMethodType,
        Self::CardNetwork,
        Self::Currency,
        Self::Country,
        Self::AuthType,
    ];

    pub fn from_query(value: Option<&str>) -> Option<Self> {
        match value.map(str::trim).unwrap_or("connector") {
            "" | "connector" | "gateway" => Some(Self::Connector),
            "payment_method_type" => Some(Self::PaymentMethodType),
            "payment_method" => Some(Self::PaymentMethod),
            "card_network" => Some(Self::CardNetwork),
            "currency" => Some(Self::Currency),
            "country" => Some(Self::Country),
            "auth_type" => Some(Self::AuthType),
            "sr_dimension" => Some(Self::SrDimension),
            _ => None,
        }
    }

    /// The decision-event column holding this attribute.
    pub const fn column(self) -> &'static str {
        match self {
            Self::Connector => "gateway",
            Self::PaymentMethodType => "payment_method_type",
            Self::PaymentMethod => "payment_method",
            Self::CardNetwork => "card_network",
            Self::Currency => "currency",
            Self::Country => "country",
            Self::AuthType => "auth_type",
            Self::SrDimension => "sr_dimension",
        }
    }
}

/// Payments decided in one bucket for one dimension value and one connector, by reported outcome.
/// `pending` is every decided payment without a success or failure reported for it yet.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimelinePoint {
    pub bucket_ms: i64,
    pub value: String,
    pub connector: String,
    pub total: i64,
    pub success: i64,
    pub failure: i64,
    pub pending: i64,
}

/// A reason the merchant's PSP gave for failed payments in one bucket, value and connector.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimelineFailureReason {
    pub bucket_ms: i64,
    pub value: String,
    pub connector: String,
    pub reason: String,
    pub count: i64,
}

/// How decisions in one bucket and value were made (SR, hedging, default fallback, static rule…).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimelineApproach {
    pub bucket_ms: i64,
    pub value: String,
    pub routing_approach: String,
    pub count: i64,
}

/// Requests the engine rejected in one bucket; these carry no dimension, so they are merchant-wide.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimelineApiError {
    pub bucket_ms: i64,
    pub route: String,
    pub error_code: String,
    pub error_message: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsTransactionTimelineResponse {
    pub merchant_id: String,
    pub range: String,
    pub dimension: TimelineDimension,
    /// The SR dimension the payments were narrowed to, when one was asked for.
    pub sr_dimension: Option<String>,
    pub start_ms: i64,
    /// The window's end, or where the data stops when `truncated`.
    pub end_ms: i64,
    pub bucket_ms: i64,
    /// The range had more rows than one request reads: only the buckets before `end_ms` are here.
    pub truncated: bool,
    pub points: Vec<TimelinePoint>,
    pub failure_reasons: Vec<TimelineFailureReason>,
    pub approaches: Vec<TimelineApproach>,
    pub api_errors: Vec<TimelineApiError>,
    /// Flagged intervals of every payment (`value` None) and of each value of `dimension`.
    pub health: Vec<TimelineRowHealth>,
    /// Payments decided up to here predate outcome stamping, so they are left out.
    pub untracked_until_ms: Option<i64>,
    /// The SR dimensions with payments in the window (ignoring the page's filters), busiest first.
    pub dimensions: Vec<TimelineDimensionOption>,
    /// The splits worth offering across all dimensions.
    pub splits: Vec<TimelineDimension>,
}

/// How bad an interval looks, from healthy to critical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineSeverity {
    Ok,
    Notice,
    Warning,
    Critical,
}

/// What a flagged interval is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineSignalKind {
    /// The row's approval rate dropped.
    Auth,
    /// One connector did much worse than it usually does.
    Connector,
    /// One value of the split did worse than the rest of the interval.
    Segment,
    /// The routing API rejected requests (merchant-wide only).
    ApiErrors,
    /// Many payments never got an outcome.
    Pending,
}

/// One problem in one interval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineSignal {
    pub kind: TimelineSignalKind,
    pub severity: TimelineSeverity,
    pub connector: Option<String>,
    pub value: Option<String>,
    /// Failed payments for approval signals, rejected requests, or pending payments.
    pub payments: i64,
    /// Approval of the judged sample and its usual rate, in percent (approval signals).
    pub approval: Option<f64>,
    pub usual_approval: Option<f64>,
    pub failed: Option<i64>,
    pub outcomes: Option<i64>,
    /// How much of the interval was flagged, or how long the pooled incident ran.
    pub flagged_ms: Option<i64>,
    /// Judged over a whole merchant-wide incident because the value is too thin per interval.
    pub across_incident: bool,
    /// The most common failure reason, or the rejected requests' top error.
    pub reason: Option<String>,
    pub error_code: Option<String>,
}

/// A flagged interval: its worst severity and its signals, worst first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineBucketHealth {
    pub bucket_ms: i64,
    pub severity: TimelineSeverity,
    pub signals: Vec<TimelineSignal>,
}

/// The flagged intervals of one row: every payment (`value` None) or one value of the split.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineRowHealth {
    pub value: Option<String>,
    pub buckets: Vec<TimelineBucketHealth>,
}

/// What an incident's explanation found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplanationKind {
    /// One slice of payments holds the drop (see `slice`).
    Concentrated,
    /// Every slice degraded together: no attribute concentrates the drop.
    Everywhere,
    /// Approval was not significantly below its usual rate.
    NoDrop,
    /// Too little traffic in the window or before it to judge.
    InsufficientData,
}

/// A payment attribute fixed to one value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplanationCondition {
    pub attribute: TimelineDimension,
    pub value: String,
}

/// How the values of one attribute fared in the window: degraded beyond chance, or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExplanationAttribute {
    pub attribute: TimelineDimension,
    pub degraded: Vec<String>,
    pub healthy: Vec<String>,
    /// Every judged value with its numbers, worst approval first.
    pub values: Vec<ExplanationValue>,
}

/// One attribute value's settled payments and approval in the window, against its usual rate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExplanationValue {
    pub value: String,
    pub payments: u64,
    pub approval: f64,
    pub usual_approval: f64,
    pub degraded: bool,
}

/// How success-rate routing moved traffic off the connector an incident is on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutingReaction {
    pub connector: String,
    /// The minute the connector started failing.
    pub onset_ms: i64,
    /// The connector's share of decisions, in percent, before the incident and after routing reacted.
    pub share_before: f64,
    pub share_after: f64,
    /// From onset to the end of the minute its share first fell to half; None if it never did.
    pub reacted_in_ms: Option<i64>,
    /// The connector that took most of the traffic instead, and its share then, in percent.
    pub moved_to: Option<String>,
    pub moved_to_share: f64,
}

/// Why approval dropped in an incident window, against the period just before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsIncidentExplanation {
    pub merchant_id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub baseline_start_ms: i64,
    pub baseline_end_ms: i64,
    pub kind: ExplanationKind,
    /// The smallest set of attribute values that holds the drop; empty unless `concentrated`.
    pub slice: Vec<ExplanationCondition>,
    /// Settled payments of the slice (or of all payments) in the window.
    pub payments: u64,
    /// Approval in the window and its usual rate, in percent.
    pub approval: Option<f64>,
    pub usual_approval: Option<f64>,
    /// Share of the window's extra failures the slice holds, 0 to 1.
    pub share_of_drop: Option<f64>,
    /// Attributes outside the slice whose values degraded: the drop is across them.
    pub spread: Vec<ExplanationAttribute>,
    /// For each attribute in the slice, how its other values did.
    pub siblings: Vec<ExplanationAttribute>,
    /// Values the slice can't be separated from: its only value of an attribute that has several.
    pub confounded: Vec<ExplanationCondition>,
    /// The failure reason that grew most in the slice.
    pub top_reason: Option<String>,
    /// How routing moved traffic off the slice's connector, when the slice is on one.
    pub routing: Option<RoutingReaction>,
    /// The slice's cost per currency, largest first; empty unless `concentrated` or `everywhere`.
    pub impact: Vec<ExplanationImpact>,
    /// The split the page drew its rows with, when asked for, and `impact` shared out over its values.
    pub split: Option<TimelineDimension>,
    /// Per value and currency; each currency's excess amounts add up to `impact`'s.
    pub impact_by_value: Vec<TimelineValueImpact>,
}

/// What an incident's failures were worth in one currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExplanationImpact {
    pub currency: String,
    /// Settled payments, and those with a recorded amount (the only ones the amounts cover).
    pub payments: u64,
    pub priced_payments: u64,
    pub failed_payments: u64,
    /// Failures beyond what the slice's usual failure rate predicts for this traffic.
    pub excess_failed_payments: f64,
    pub attempted_amount: f64,
    pub failed_amount: f64,
    /// Failed amount beyond the usual failure rate, after smart retries: the incident's cost.
    pub excess_failed_amount: f64,
    /// Payments whose routed attempt failed and whose smart retry succeeded, and their amount.
    pub recovered_payments: u64,
    pub recovered_amount: f64,
}

/// One split value's cost in one currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineValueImpact {
    pub value: String,
    #[serde(flatten)]
    pub impact: ExplanationImpact,
}

/// One SR dimension that carried payments in the window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineDimensionOption {
    /// The dimension as decisions report it, e.g. `ORDER_PAYMENT, CREDIT, CARD, VISA, USD`.
    pub value: String,
    pub payments: u64,
    /// Attributes every payment in this dimension shares, e.g. `card_network: VISA`.
    pub fixed: std::collections::BTreeMap<String, String>,
    /// The splits worth offering inside it: attributes with more than one value, and connector.
    pub splits: Vec<TimelineDimension>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsAvailableCurrency {
    pub currency: String,
    pub decision_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsCostSavingsTrendPoint {
    pub bucket_ms: i64,
    pub saved_value: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsCostSavingsTotals {
    pub saved_value: f64,
    pub cost_won_count: u64,
    pub total_decisions: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsCostSavingsResponse {
    pub merchant_id: String,
    pub range: String,
    pub currency: Option<String>,
    pub available_currencies: Vec<AnalyticsAvailableCurrency>,
    pub trend: Vec<AnalyticsCostSavingsTrendPoint>,
    pub totals: AnalyticsCostSavingsTotals,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingFilterOptions {
    pub dimensions: Vec<RoutingFilterDimension>,
    pub missing_dimensions: Vec<RoutingFilterDimensionHint>,
    pub gateways: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingFilterDimension {
    pub key: String,
    pub label: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingFilterDimensionHint {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsErrorSummary {
    pub route: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub count: i64,
    pub last_seen_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsLogSample {
    pub route: Option<String>,
    pub merchant_id: Option<String>,
    pub payment_id: Option<String>,
    pub request_id: Option<String>,
    pub global_request_id: Option<String>,
    pub trace_id: Option<String>,
    pub gateway: Option<String>,
    pub routing_approach: Option<String>,
    pub status: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub flow_type: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsLogSummariesResponse {
    pub merchant_id: String,
    pub range: String,
    pub total_errors: i64,
    pub errors: Vec<AnalyticsErrorSummary>,
    pub samples: Vec<AnalyticsLogSample>,
    pub page: usize,
    pub page_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsRuleHit {
    pub rule_name: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PaymentAuditScope {
    #[default]
    All,
    Dynamic,
    Preview,
}

impl PaymentAuditScope {
    pub fn from_query(value: Option<&str>) -> Self {
        match value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("dynamic") => Self::Dynamic,
            Some("preview") => Self::Preview,
            _ => Self::All,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Dynamic => "dynamic",
            Self::Preview => "preview",
        }
    }

    pub const fn summary_kinds(self) -> Option<&'static [&'static str]> {
        match self {
            Self::All => None,
            Self::Dynamic => Some(&[SUMMARY_KIND_DYNAMIC, SUMMARY_KIND_HYBRID]),
            Self::Preview => Some(&[SUMMARY_KIND_PREVIEW]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentAuditRoutingKind {
    /// Multi Objective: `/decide` and `/routing/hybrid`, the endpoint it replaces.
    MultiObjective,
    /// `/decide-gateway` without debit routing.
    AuthRate,
    RuleBased,
    DebitRouting,
}

impl PaymentAuditRoutingKind {
    pub fn from_query(value: Option<&str>) -> Option<Self> {
        match value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            // `hybrid` named the view before `/decide` joined it.
            Some("multi_objective" | "hybrid") => Some(Self::MultiObjective),
            Some("auth_rate") => Some(Self::AuthRate),
            Some("rule_based") => Some(Self::RuleBased),
            Some("debit_routing") => Some(Self::DebitRouting),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MultiObjective => "multi_objective",
            Self::AuthRate => "auth_rate",
            Self::RuleBased => "rule_based",
            Self::DebitRouting => "debit_routing",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentAuditQuery {
    pub merchant_id: String,
    pub range: AnalyticsRange,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub page: usize,
    pub page_size: usize,
    pub payment_id: Option<String>,
    pub request_id: Option<String>,
    /// Gateways and routes: a payment matches when it went through any of them.
    pub gateway: Vec<String>,
    pub route: Vec<String>,
    pub status: Option<String>,
    pub flow_type: Option<String>,
    pub routing_approach: Option<String>,
    pub exclude_routing_approach: Option<String>,
    /// Payments that hit any of these error codes.
    pub error_code: Vec<String>,
    pub scope: PaymentAuditScope,
    pub routing_kind: Option<PaymentAuditRoutingKind>,
    pub payment_filters: PaymentAuditPaymentFilters,
}

/// A payment's outcome, from the statuses its score updates reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentAuditOutcome {
    /// Some attempt succeeded, including a success after failed retries.
    Success,
    /// A terminal failure was reported and no attempt succeeded.
    Failure,
    /// No terminal status reported yet.
    Pending,
}

impl PaymentAuditOutcome {
    pub fn from_query(value: Option<&str>) -> Option<Self> {
        match value?.trim().to_ascii_lowercase().as_str() {
            "success" => Some(Self::Success),
            "failure" => Some(Self::Failure),
            "pending" => Some(Self::Pending),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Pending => "pending",
        }
    }
}

/// Payment attributes the audit list filters on. Each is matched per payment rather than per
/// event: a payment matches when any of its events carries the value, so its other events (score
/// updates, rule evaluations) stay in its summary.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PaymentAuditPaymentFilters {
    /// Only payments whose latest routing decision differs from a reported update connector.
    #[serde(default)]
    pub connector_mismatch: bool,
    /// Payments with any of these outcomes; empty means unfiltered.
    pub outcome: Vec<PaymentAuditOutcome>,
    /// Each attribute matches a payment carrying any of its values; empty means unfiltered.
    pub currency: Vec<String>,
    pub payment_method: Vec<String>,
    pub payment_method_type: Vec<String>,
    pub card_network: Vec<String>,
    pub auth_type: Vec<String>,
    pub min_amount: Option<f64>,
    pub max_amount: Option<f64>,
    /// Routing keys and metadata keys, each matching a payment whose requests carried its value;
    /// a payment must match all of them.
    #[serde(default)]
    pub fields: Vec<PaymentFieldFilter>,
}

/// A payment field the audit list narrows by, as it was sent on any routing request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentFieldFilter {
    pub field: PaymentField,
    /// The value, plus its configured routing name where requests carry one (an ISO country
    /// code's country name). Matched ignoring case.
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum PaymentField {
    /// A configured routing key, such as `card_bin` or `billing_country`.
    RoutingKey(String),
    /// A key of the request's metadata, sent as `metadata.<key>`.
    Metadata(String),
}

impl PaymentFieldFilter {
    const METADATA_PREFIX: &'static str = "metadata.";

    /// The `payment_fields` param: a JSON object of field names to values, such as
    /// `{"card_bin":"424242","metadata.segment":"premium"}`. A field is a routing key the
    /// configuration defines (other than a numeric one: amounts filter by `min_amount` /
    /// `max_amount`) or `metadata.<key>`.
    pub fn parse_all(
        raw: Option<&str>,
        keys: &std::collections::BTreeMap<String, crate::euclid::types::KeyConfig>,
    ) -> Result<Vec<Self>, &'static str> {
        let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
            return Ok(Vec::new());
        };
        let fields: serde_json::Map<String, serde_json::Value> = serde_json::from_str(raw)
            .map_err(|_| "payment_fields must be a JSON object of field names to values")?;
        fields
            .into_iter()
            .map(|(name, value)| {
                let value = match value {
                    serde_json::Value::String(text) => text.trim().to_string(),
                    serde_json::Value::Number(number) => number.to_string(),
                    _ => return Err("payment_fields values must be text"),
                };
                if value.is_empty() {
                    return Err("payment_fields values must not be empty");
                }
                Self::parse(&name, value, keys)
            })
            .collect()
    }

    fn parse(
        name: &str,
        value: String,
        keys: &std::collections::BTreeMap<String, crate::euclid::types::KeyConfig>,
    ) -> Result<Self, &'static str> {
        use crate::euclid::types::KeyDataType;

        if let Some(key) = name.strip_prefix(Self::METADATA_PREFIX) {
            let valid = !key.is_empty()
                && key.len() <= 64
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
            if !valid {
                return Err(
                    "payment_fields metadata keys must be letters, digits, '_', '-' or '.'",
                );
            }
            return Ok(Self {
                field: PaymentField::Metadata(key.to_string()),
                values: vec![value],
            });
        }
        match keys.get(name).map(|config| &config.data_type) {
            None | Some(KeyDataType::Udf) => {
                Err("payment_fields names a field that is not a routing key or metadata.<key>")
            }
            Some(KeyDataType::Integer) => {
                Err("payment_fields cannot filter numeric fields; use min_amount and max_amount")
            }
            Some(_) => {
                let country_name = matches!(
                    name,
                    "billing_country" | "business_country" | "issuer_country"
                )
                .then(|| {
                    crate::types::country::routing_names::routing_country_name(
                        &value.to_ascii_uppercase(),
                    )
                })
                .flatten();
                let mut values = vec![value];
                values.extend(country_name.map(str::to_string));
                Ok(Self {
                    field: PaymentField::RoutingKey(name.to_string()),
                    values,
                })
            }
        }
    }
}

impl PaymentAuditPaymentFilters {
    /// The values of a comma-separated query param (`currency=USD,EUR`), blanks dropped.
    pub fn values(param: Option<&str>) -> Vec<String> {
        param
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect()
    }
}

impl PaymentAuditQuery {
    /// Sets the payment-attribute filters, dropping non-finite amount bounds.
    pub fn with_payment_filters(mut self, filters: PaymentAuditPaymentFilters) -> Self {
        self.payment_filters = PaymentAuditPaymentFilters {
            min_amount: filters.min_amount.filter(|v| v.is_finite()),
            max_amount: filters.max_amount.filter(|v| v.is_finite()),
            ..filters
        };
        self
    }
    /// The comma-separated routes, as their analytics route names. Unknown routes are dropped.
    fn normalise_route_filter(route: Option<String>) -> Vec<String> {
        PaymentAuditPaymentFilters::values(route.as_deref())
            .iter()
            .filter_map(|value| AnalyticsRoute::from_filter_value(value))
            .map(|route| route.as_str().to_string())
            .collect()
    }

    fn normalise_status_filter(status: Option<String>) -> Option<String> {
        status.and_then(|value| {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return None;
            }

            Some(match trimmed.to_ascii_lowercase().as_str() {
                "success" => "success".to_string(),
                "failure" => "FAILURE".to_string(),
                _ => trimmed.to_string(),
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_request(
        merchant_id: String,
        range: Option<String>,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        page: Option<u32>,
        page_size: Option<u32>,
        payment_id: Option<String>,
        request_id: Option<String>,
        gateway: Option<String>,
        route: Option<String>,
        status: Option<String>,
        flow_type: Option<String>,
        routing_approach: Option<String>,
        exclude_routing_approach: Option<String>,
        error_code: Option<String>,
        scope: Option<String>,
        routing_kind: Option<String>,
    ) -> Self {
        let range = AnalyticsRange::from_query(range.as_deref());
        let (start_ms, end_ms) = match (start_ms, end_ms) {
            (Some(start_ms), Some(end_ms)) if start_ms >= 0 && end_ms > start_ms => {
                (Some(start_ms), Some(end_ms))
            }
            _ => (None, None),
        };

        Self {
            merchant_id,
            range,
            start_ms,
            end_ms,
            page: normalise_page(page),
            page_size: normalise_page_size_up_to(
                page_size,
                DEFAULT_PAYMENT_AUDIT_PAGE_SIZE,
                MAX_PAYMENT_AUDIT_PAGE_SIZE,
            ),
            payment_id,
            request_id,
            gateway: PaymentAuditPaymentFilters::values(gateway.as_deref()),
            route: Self::normalise_route_filter(route),
            status: Self::normalise_status_filter(status),
            flow_type,
            routing_approach,
            exclude_routing_approach,
            error_code: PaymentAuditPaymentFilters::values(error_code.as_deref()),
            scope: PaymentAuditScope::from_query(scope.as_deref()),
            routing_kind: PaymentAuditRoutingKind::from_query(routing_kind.as_deref()),
            payment_filters: PaymentAuditPaymentFilters::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentAuditSummary {
    pub lookup_key: String,
    pub payment_id: Option<String>,
    pub request_id: Option<String>,
    pub merchant_id: Option<String>,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub event_count: usize,
    pub latest_status: Option<String>,
    /// The payment's outcome from the statuses its score updates reported, unlike
    /// `latest_status`, which is whichever event came last (a routing call's `success` included).
    pub outcome: PaymentAuditOutcome,
    pub latest_gateway: Option<String>,
    pub latest_stage: Option<String>,
    pub gateways: Vec<String>,
    pub routes: Vec<String>,
    /// A/B experiments that routed this payment, with the arm it was assigned; empty when it was
    /// not routed under one. Absent when the lookup failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experiments: Option<Vec<PaymentAuditExperiment>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentAuditEvent {
    pub id: String,
    pub flow_type: String,
    pub event_stage: Option<String>,
    pub route: Option<String>,
    pub merchant_id: Option<String>,
    pub payment_id: Option<String>,
    pub request_id: Option<String>,
    pub global_request_id: Option<String>,
    pub trace_id: Option<String>,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub gateway: Option<String>,
    pub routing_approach: Option<String>,
    pub rule_name: Option<String>,
    pub status: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub score_value: Option<f64>,
    pub sigma_factor: Option<f64>,
    pub average_latency: Option<f64>,
    pub tp99_latency: Option<f64>,
    pub transaction_count: Option<i64>,
    pub details: Option<String>,
    pub details_json: Option<serde_json::Value>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentAuditResponse {
    pub merchant_id: String,
    pub range: String,
    pub payment_id: Option<String>,
    pub request_id: Option<String>,
    pub gateway: Option<String>,
    pub route: Option<String>,
    pub status: Option<String>,
    pub flow_type: Option<String>,
    pub routing_approach: Option<String>,
    pub error_code: Option<String>,
    pub scope: String,
    pub routing_kind: Option<String>,
    pub page: usize,
    pub page_size: usize,
    pub total_results: usize,
    pub total_success: usize,
    pub total_failure: usize,
    pub results: Vec<PaymentAuditSummary>,
    pub timeline: Vec<PaymentAuditEvent>,
}

/// The values the payment audit's dropdown filters can take for a merchant: what its own
/// payments in the window carried, lower-cased as the filters match them (gateways as recorded).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PaymentAuditFilterOptions {
    pub gateways: Vec<String>,
    pub payment_methods: Vec<String>,
    pub payment_method_types: Vec<String>,
    pub card_networks: Vec<String>,
    pub auth_types: Vec<String>,
    pub currencies: Vec<String>,
    /// Error codes as recorded (matched exactly).
    pub error_codes: Vec<String>,
}

/// A payment's assignment to an A/B experiment on one routing endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentAuditExperiment {
    pub experiment_id: String,
    /// `control`, or the id of the variant (`variant` for single-variant experiments).
    pub arm: String,
    /// The endpoint that routed it under the experiment: `hybrid_routing`, `decide_gateway` or
    /// `evaluate`.
    pub endpoint: String,
    /// When the payment was first routed under this assignment.
    pub routed_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentArmMetrics {
    pub arm: String,
    /// Payments routed under the arm, including those with no terminal status reported yet.
    pub transaction_count: i64,
    pub success_count: i64,
    /// Payments that resolved without ever succeeding (a fail-then-retry-success payment counts
    /// only as a success).
    pub failure_count: i64,
    /// NAR — net auth rate: payments that eventually succeeded (any attempt) / resolved payments
    /// (success + failure). Payments still awaiting a terminal status are left out.
    pub auth_rate: f64,
    /// FAAR — first-attempt auth rate: payments whose first attempt succeeded / resolved payments.
    pub first_attempt_auth_rate: f64,
    /// TCS — total cost saved in money on successful payments: Σ (saved_bps/10⁴)·amount.
    /// `None` for arms that never ran cost routing (they save nothing by definition).
    pub total_cost_saved: Option<f64>,
    pub avg_latency_ms: Option<f64>,
    /// Average chosen-PSP cost (bps) over payments whose decision carried cost data. `None` for
    /// auth-only arms / experiments where multi-objective did not run.
    pub avg_chosen_cost_bps: Option<f64>,
    /// Average cost saved vs the SR head (bps); positive only on CostWon decisions. `None` when
    /// no cost data was recorded.
    pub avg_cost_saved_bps: Option<f64>,
    /// Economic value per resolved transaction in bps of ticket: the arm's mean of
    /// `v = success · (M·10_000 + saved_bps)` at the experiment's common business margin `M` —
    /// a success earns the margin plus whatever fee it saved vs the SR head (the gateway a
    /// cost-blind arm would have used on that transaction), a failure earns 0. Arms that never
    /// ran multi-objective record no cost_saved_bps (extracted as 0) — they truly saved
    /// nothing, so their EV is `auth_rate · M·10_000`, a pure auth comparison. `None` only when
    /// the arm has no resolved transactions.
    pub net_ev_bps: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ExperimentVerdict {
    /// Not enough transactions yet to make a judgment.
    CollectingData,
    /// Enough data; difference is not statistically significant.
    NotSignificant,
    /// Variant is statistically significantly better than control.
    VariantWins,
    /// Variant is statistically significantly worse than control.
    VariantLoses,
    /// Completed-payment auth rate dropped beyond the query's guardrail threshold, even if the
    /// significance sample target has not been reached. Reporting a breach here warns earlier
    /// than the live stop, which waits for a tenth of the target to resolve.
    GuardrailBreached,
}

/// One variant's results and how it compares with control.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentVariantComparison {
    /// The variant's id and metrics (`metrics.arm` is the id).
    pub metrics: ExperimentArmMetrics,
    /// Auth rate delta in percentage points (variant - control); 0 until both arms have a
    /// resolved payment. Context metric — the verdict comes from the EV z-test.
    pub delta_pp: f64,
    /// Two-tailed p-value of the EV z-test against control on the per-transaction value
    /// distribution. For auth-only comparisons (saved ≡ 0 on both arms) this is exactly the
    /// (unpooled) two-proportion auth z-test. Compared with `significance_level`, not 0.05.
    pub p_value: Option<f64>,
    /// Confidence interval on the tested delta at `1 − significance_level`. Units match what the
    /// UI displays: bps of EV delta for cost experiments, auth percentage points for auth-only
    /// ones.
    pub confidence_interval: Option<(f64, f64)>,
    pub verdict: ExperimentVerdict,
    /// EV delta in bps of ticket (variant − control), valued at `evaluation_margin`. The verdict
    /// metric when at least one arm of the experiment ran multi-objective; `None` for auth-only
    /// experiments, which are judged on the auth z-test instead.
    pub net_delta_bps: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentResultsResponse {
    pub experiment_id: String,
    pub merchant_id: String,
    pub control: ExperimentArmMetrics,
    /// Every variant compared with control, in the experiment's order.
    pub variants: Vec<ExperimentVariantComparison>,
    /// Per-comparison significance level: 0.05 divided by the number of variants compared
    /// (Bonferroni) — every requested variant and every variant that recorded payments — so the
    /// chance of any false "wins"/"loses" across all variants stays at 5%.
    pub significance_level: f64,
    /// The first variant's metrics. Kept for single-variant clients; read `variants`.
    pub variant: ExperimentArmMetrics,
    /// The first variant's `delta_pp`. Kept for single-variant clients; read `variants`.
    pub delta_pp: f64,
    /// The first variant's `p_value`. Kept for single-variant clients; read `variants`.
    pub p_value: Option<f64>,
    /// The first variant's `confidence_interval`. Kept for single-variant clients; read
    /// `variants`.
    pub confidence_interval: Option<(f64, f64)>,
    /// The first variant's `verdict`. Kept for single-variant clients; read `variants`.
    pub verdict: ExperimentVerdict,
    /// Min sample size from experiment config; used to show progress. Each comparison needs this
    /// many resolved payments across control and that variant.
    pub min_sample_size: u32,
    /// The first variant's `net_delta_bps`. Kept for single-variant clients; read `variants`.
    pub net_delta_bps: Option<f64>,
    /// The common business margin (fraction of ticket, net of baseline processing fees) used to
    /// value every arm's EV.
    pub evaluation_margin: f64,
}

pub struct ExperimentResultsQuery {
    pub experiment_id: String,
    pub merchant_id: String,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub min_sample_size: u32,
    pub guardrail_threshold_pp: f64,
    /// Common business margin (fraction of ticket) used to score net value for both arms.
    /// Defaults to `DEFAULT_EVALUATION_MARGIN` when the caller omits it.
    pub evaluation_margin: f64,
    /// Restricts results to one endpoint. An experiment applies different layers per endpoint,
    /// so arms are only comparable within one. `None` reads every endpoint together.
    pub endpoint: Option<crate::euclid::types::ExperimentEndpoint>,
    /// The variants to report, in order. Every one of them, and every variant that recorded
    /// payments, counts toward the Bonferroni correction, including those with nothing recorded
    /// yet. Empty reports the variants named by the recorded payments.
    pub variant_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentTransaction {
    pub payment_id: String,
    pub variant_arm: String,
    pub gateway: Option<String>,
    pub status: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentTransactionsResponse {
    pub experiment_id: String,
    pub total: u64,
    pub transactions: Vec<ExperimentTransaction>,
}

pub struct ExperimentTransactionsQuery {
    pub experiment_id: String,
    pub merchant_id: String,
    pub start_ms: Option<i64>,
    pub page: u64,
    pub page_size: u64,
    pub endpoint: Option<crate::euclid::types::ExperimentEndpoint>,
}

pub const ROUTING_EVENTS_BUCKET_MS: i64 = 5 * 60 * 1000;
pub const ROUTING_EVENTS_FAST_BUCKET_MS: i64 = 60 * 1000;
pub const ROUTING_EVENTS_SECOND_BUCKET_MS: i64 = 1000;
pub const ROUTING_EVENTS_STALENESS_BUCKETS: i64 = 12;
// Floor so tiny buckets don't age gateways out within seconds of quiet.
pub const ROUTING_EVENTS_STALENESS_FLOOR_MS: i64 = 10 * 60 * 1000;
// Second-granularity scans are row-heavy; cap the window in that mode.
pub const ROUTING_EVENTS_SECOND_BUCKET_MAX_WINDOW_MS: i64 = 60 * 60 * 1000;
pub const DEFAULT_ROUTING_EVENTS_MIN_TXN_COUNT: i64 = 10;
// SR scores are on a 0..1 scale (see gateway_scoring_service success_rate).
pub const DEFAULT_ROUTING_EVENTS_MIN_SCORE_DELTA: f64 = 0.01;
pub const DEFAULT_ROUTING_EVENTS_LIMIT: usize = 50;
pub const MAX_ROUTING_EVENTS_LIMIT: usize = 200;

/// `event_stage` marker written on the domain-event rows the SR auto-calibrator emits,
/// and the filter the routing-events detector reads them back by. Single source of truth
/// shared by the emit path (`DomainAnalyticsEvent::autopilot_calibration`) and the query path.
pub const AUTOPILOT_CALIBRATION_STAGE: &str = "autopilot_calibration";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingEventType {
    LeaderChanged,
    GatewayEnteredAuthBand,
    GatewayExitedAuthBand,
    /// The autopilot re-tuned a cluster's SRV3 bucket size / hedging %. Unlike the other
    /// variants (derived from the score series), this is a real emitted event replayed
    /// from the domain-event stream.
    CalibrationApplied,
}

impl RoutingEventType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LeaderChanged => "leader_changed",
            Self::GatewayEnteredAuthBand => "gateway_entered_auth_band",
            Self::GatewayExitedAuthBand => "gateway_exited_auth_band",
            Self::CalibrationApplied => "calibration_applied",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingEvent {
    /// Deterministic composite ID, stable across polls; clients dedupe on it.
    pub id: String,
    pub event_type: RoutingEventType,
    pub merchant_id: String,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub bucket_ms: i64,
    pub gateway: String,
    pub previous_gateway: Option<String>,
    pub score: Option<f64>,
    pub previous_score: Option<f64>,
    pub transaction_count: Option<i64>,
    // Calibration-only fields (all `None` for the score-derived event types). They carry
    // the autopilot's new/previous knobs and the full cluster grain (which is finer than
    // the pmt/pm the derived events track), so the UI can label and describe the retune.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket_size: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_bucket_size: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hedging_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_hedging_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_network: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingEventsResponse {
    pub merchant_id: String,
    pub range: String,
    pub events: Vec<RoutingEvent>,
    pub generated_at_ms: i64,
}

/// How the historical routing-events detector computes the auth band a non-leader
/// must sit within to count as cost-eligible. Mirrors the live decider's band so the
/// visualized crossings line up with what the decider actually applied.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthBandSpec {
    /// Multi-objective routing is off for the merchant — the band is meaningless, so
    /// only `LeaderChanged` events fire.
    Off,
    /// Per-candidate noise floor derived from the SRV3 bucket size, matching the live
    /// decider's cost-independent gate floor `z·√(σ_leader² + σ_cand²)` with
    /// `σ = √(p̂(1−p̂)/B)` (scores are the SR estimates p̂ on the 0..1 scale). This is
    /// the dominant, always-on component of the live band; the economic (cost-driven)
    /// widening can't be reconstructed from the historical score series, so it is
    /// omitted here — making this a conservative (never wider than live) band.
    NoiseFloor { bucket_size: i32, z: f64 },
    /// Fixed half-width on the 0..1 SR scale — an explicit caller override (and the
    /// shape the unit tests pin behavior against).
    Fixed(f64),
}

impl AuthBandSpec {
    /// Whether auth-band detection runs at all (multi-objective on).
    pub fn is_on(&self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Minimum score (0..1) a candidate must hold to be inside the leader's auth band.
    /// `NoiseFloor` widens the band per candidate with that candidate's own SR
    /// variance, so a noisier (lower-SR) gateway gets a slightly wider band — exactly
    /// like the live decider's `gate_for`. Not meaningful for `Off` (callers gate on
    /// [`AuthBandSpec::is_on`] first).
    pub fn band_floor(&self, leader_score: f64, candidate_score: f64) -> f64 {
        match self {
            Self::Off => f64::NEG_INFINITY,
            Self::Fixed(half_width) => leader_score - half_width,
            Self::NoiseFloor { bucket_size, z } => {
                let std_err = |p: f64| {
                    let b = (*bucket_size).max(1) as f64;
                    (p * (1.0 - p) / b).max(0.0).sqrt()
                };
                let floor =
                    z * (std_err(leader_score).powi(2) + std_err(candidate_score).powi(2)).sqrt();
                leader_score - floor
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct RoutingEventsQuery {
    pub merchant_id: String,
    pub range: AnalyticsRange,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub min_transaction_count: i64,
    pub min_score_delta: f64,
    /// How the auth band is computed for this scan (off / per-candidate noise floor /
    /// fixed override). Resolved by the handler — see `analytics::resolve_auth_band`.
    pub auth_band: AuthBandSpec,
    pub limit: usize,
    /// Bucket granularity: 5-min default, 1-min opt-in ("bucket=1m").
    /// Event IDs embed bucket_ms, so each granularity has its own stable ID space.
    pub bucket_ms: i64,
}

impl RoutingEventsQuery {
    #[allow(clippy::too_many_arguments)]
    pub fn from_request(
        merchant_id: String,
        range: Option<String>,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        payment_method_type: Option<String>,
        payment_method: Option<String>,
        min_transaction_count: Option<i64>,
        min_score_delta: Option<f64>,
        auth_band: AuthBandSpec,
        limit: Option<u32>,
        bucket: Option<String>,
    ) -> Self {
        let range = AnalyticsRange::from_query(range.as_deref());
        let (start_ms, end_ms) = match (start_ms, end_ms) {
            (Some(start_ms), Some(end_ms)) if start_ms >= 0 && end_ms > start_ms => {
                (Some(start_ms), Some(end_ms))
            }
            _ => (None, None),
        };

        Self {
            merchant_id,
            range,
            start_ms,
            end_ms,
            payment_method_type: payment_method_type.filter(|value| !value.is_empty()),
            payment_method: payment_method.filter(|value| !value.is_empty()),
            min_transaction_count: min_transaction_count
                .unwrap_or(DEFAULT_ROUTING_EVENTS_MIN_TXN_COUNT)
                .max(0),
            min_score_delta: min_score_delta
                .unwrap_or(DEFAULT_ROUTING_EVENTS_MIN_SCORE_DELTA)
                .max(0.0),
            // Already resolved by the handler: `Off` when multi-objective is off,
            // else a per-candidate noise floor (default) or an explicit fixed band.
            auth_band,
            limit: limit
                .map(|limit| limit as usize)
                .unwrap_or(DEFAULT_ROUTING_EVENTS_LIMIT)
                .clamp(1, MAX_ROUTING_EVENTS_LIMIT),
            bucket_ms: match bucket.as_deref() {
                Some("1s") => ROUTING_EVENTS_SECOND_BUCKET_MS,
                Some("1m") => ROUTING_EVENTS_FAST_BUCKET_MS,
                _ => ROUTING_EVENTS_BUCKET_MS,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        normalise_page, normalise_page_size, PaymentAuditQuery, DEFAULT_ANALYTICS_PAGE_SIZE,
        DEFAULT_PAYMENT_AUDIT_PAGE_SIZE, MAX_ANALYTICS_PAGE_SIZE, MAX_PAYMENT_AUDIT_PAGE_SIZE,
        MIN_ANALYTICS_PAGE,
    };

    #[test]
    fn normalise_page_defaults_and_bounds() {
        assert_eq!(normalise_page(None), MIN_ANALYTICS_PAGE);
        assert_eq!(normalise_page(Some(0)), MIN_ANALYTICS_PAGE);
        assert_eq!(normalise_page(Some(3)), 3);
    }

    #[test]
    fn normalise_page_size_uses_default_and_clamps_to_bounds() {
        assert_eq!(
            normalise_page_size(None, DEFAULT_ANALYTICS_PAGE_SIZE),
            DEFAULT_ANALYTICS_PAGE_SIZE
        );
        assert_eq!(
            normalise_page_size(Some(0), DEFAULT_PAYMENT_AUDIT_PAGE_SIZE),
            1
        );
        assert_eq!(
            normalise_page_size(Some(500), DEFAULT_ANALYTICS_PAGE_SIZE),
            MAX_ANALYTICS_PAGE_SIZE
        );
    }

    #[test]
    fn payment_audit_pages_up_to_100_while_other_analytics_stay_at_50() {
        let audit = |page_size| {
            PaymentAuditQuery::from_request(
                "m_1".to_string(),
                None,
                None,
                None,
                None,
                Some(page_size),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .page_size
        };
        assert_eq!(audit(100), 100);
        assert_eq!(audit(500), MAX_PAYMENT_AUDIT_PAGE_SIZE);
        assert_eq!(
            normalise_page_size(Some(100), DEFAULT_ANALYTICS_PAGE_SIZE),
            MAX_ANALYTICS_PAGE_SIZE
        );
    }
}

#[cfg(test)]
mod payment_audit_filter_tests {
    use super::{PaymentAuditRoutingKind, PaymentAuditScope};

    #[test]
    fn scope_defaults_to_all_and_only_narrow_scopes_pin_a_summary_kind() {
        assert_eq!(PaymentAuditScope::from_query(None), PaymentAuditScope::All);
        assert_eq!(
            PaymentAuditScope::from_query(Some("nonsense")),
            PaymentAuditScope::All
        );
        assert_eq!(
            PaymentAuditScope::from_query(Some(" Dynamic ")),
            PaymentAuditScope::Dynamic
        );
        assert_eq!(
            PaymentAuditScope::from_query(Some("preview")),
            PaymentAuditScope::Preview
        );
        assert_eq!(PaymentAuditScope::All.summary_kinds(), None);
        assert_eq!(
            PaymentAuditScope::Dynamic.summary_kinds(),
            Some(&["dynamic", "hybrid"][..])
        );
        assert_eq!(
            PaymentAuditScope::Preview.summary_kinds(),
            Some(&["preview"][..])
        );
    }

    fn routing_keys() -> std::collections::BTreeMap<String, crate::euclid::types::KeyConfig> {
        serde_json::from_value(serde_json::json!({
            "card_bin": {"type": "str_value"},
            "billing_country": {"type": "enum", "values": "India, UnitedStatesOfAmerica"},
            "amount": {"type": "integer"},
            "metadata": {"type": "udf"},
        }))
        .unwrap_or_default()
    }

    #[test]
    fn payment_fields_name_routing_keys_or_metadata_keys() {
        use super::{PaymentField, PaymentFieldFilter};
        let parsed = PaymentFieldFilter::parse_all(
            Some(
                r#"{"card_bin": " 424242 ", "billing_country": "us", "metadata.segment": "premium"}"#,
            ),
            &routing_keys(),
        );
        assert_eq!(
            parsed,
            Ok(vec![
                PaymentFieldFilter {
                    field: PaymentField::RoutingKey("card_bin".into()),
                    values: vec!["424242".into()],
                },
                PaymentFieldFilter {
                    field: PaymentField::RoutingKey("billing_country".into()),
                    // The ISO code, and the country name rule parameters carry.
                    values: vec!["us".into(), "UnitedStatesOfAmerica".into()],
                },
                PaymentFieldFilter {
                    field: PaymentField::Metadata("segment".into()),
                    values: vec!["premium".into()],
                },
            ])
        );
        assert_eq!(
            PaymentFieldFilter::parse_all(None, &routing_keys()),
            Ok(Vec::new())
        );
        assert_eq!(
            PaymentFieldFilter::parse_all(Some(" "), &routing_keys()),
            Ok(Vec::new())
        );
    }

    #[test]
    fn payment_fields_reject_what_they_cannot_match() {
        use super::PaymentFieldFilter;
        for raw in [
            "card_bin=424242",
            r#"["card_bin"]"#,
            r#"{"card_bni": "424242"}"#,
            r#"{"amount": "100"}"#,
            r#"{"metadata": "x"}"#,
            r#"{"metadata.": "x"}"#,
            r#"{"metadata.a'b": "x"}"#,
            r#"{"card_bin": ""}"#,
            r#"{"card_bin": {"value": "424242"}}"#,
        ] {
            assert!(
                PaymentFieldFilter::parse_all(Some(raw), &routing_keys()).is_err(),
                "{raw}"
            );
        }
    }

    #[test]
    fn routing_kind_parses_the_dashboard_filter_values_and_ignores_the_rest() {
        assert_eq!(
            PaymentAuditRoutingKind::from_query(Some("multi_objective")),
            Some(PaymentAuditRoutingKind::MultiObjective)
        );
        assert_eq!(
            PaymentAuditRoutingKind::from_query(Some("auth_rate")),
            Some(PaymentAuditRoutingKind::AuthRate)
        );
        assert_eq!(PaymentAuditRoutingKind::from_query(Some("decide")), None);
        assert_eq!(
            PaymentAuditRoutingKind::from_query(Some("RULE_BASED")),
            Some(PaymentAuditRoutingKind::RuleBased)
        );
        assert_eq!(
            PaymentAuditRoutingKind::from_query(Some("debit_routing")),
            Some(PaymentAuditRoutingKind::DebitRouting)
        );
        assert_eq!(
            PaymentAuditRoutingKind::from_query(Some("hybrid")),
            Some(PaymentAuditRoutingKind::MultiObjective)
        );
        assert_eq!(PaymentAuditRoutingKind::from_query(Some("")), None);
        assert_eq!(PaymentAuditRoutingKind::from_query(Some("tabs")), None);
        assert_eq!(PaymentAuditRoutingKind::from_query(None), None);
        assert_eq!(
            PaymentAuditRoutingKind::MultiObjective.as_str(),
            "multi_objective"
        );
    }

    #[test]
    fn analytics_routing_kind_defaults_to_multi_objective_for_anything_but_hybrid() {
        use super::AnalyticsRoutingKind;

        assert_eq!(
            AnalyticsRoutingKind::from_query(Some("hybrid")),
            AnalyticsRoutingKind::Hybrid
        );
        assert_eq!(
            AnalyticsRoutingKind::from_query(Some(" HYBRID ")),
            AnalyticsRoutingKind::Hybrid
        );
        assert_eq!(
            AnalyticsRoutingKind::from_query(Some("rule_based")),
            AnalyticsRoutingKind::MultiObjective
        );
        assert_eq!(
            AnalyticsRoutingKind::from_query(None),
            AnalyticsRoutingKind::MultiObjective
        );
        assert_eq!(
            AnalyticsRoutingKind::default(),
            AnalyticsRoutingKind::MultiObjective
        );
    }
}

// ── Volume commitments ───────────────────────────────────────────────────────────────────────
//
// A billing cycle is not a time range, so these do not use `AnalyticsQuery`: buckets are numbered
// from the instant a cycle opened rather than from the wall clock, and each connector can be on a
// cycle of its own. What analytics needs is only the windows to read; nothing here knows what a
// contract is.

/// One connector's cycle: the span to read, and how long a contract "day" lasts inside it.
#[derive(Debug, Clone)]
pub struct CommitmentWindow {
    pub connector: String,
    pub cycle_start_ms: i64,
    pub cycle_end_ms: i64,
    /// 86_400 on a calendar cycle, 60 on a test cycle, where a minute stands in for a day.
    pub day_secs: u64,
}

/// Everything the commitment dashboard reads, in one query.
#[derive(Debug, Clone)]
pub struct CommitmentAnalyticsQuery {
    pub merchant_id: String,
    /// Empty means there is nothing to read; every metric returns empty rather than querying.
    pub windows: Vec<CommitmentWindow>,
    /// Buckets per contract day: 1 for a day-resolution series, more for an intraday one.
    pub per_day: u32,
    /// How many events each half of the audit trail may return.
    pub audit_limit: u64,
    /// The `routing_approach` value the nudge stamps on a diverted decision. Passed in so this
    /// layer keeps no dependency on the decider's enums — the caller owns that vocabulary.
    pub steered_approach: String,
    /// Multiplier that puts a measured payment amount on the same scale as the contract's goals.
    /// Traffic reaches `/decide-gateway` in major currency units while goals are stored in minor
    /// ones; `1.0` where a contract counts transactions rather than money.
    pub amount_scale: f64,
}

impl CommitmentAnalyticsQuery {
    /// The cycle spanning every window — the widest audit range worth reading.
    pub fn span_ms(&self) -> Option<(i64, i64)> {
        let start = self.windows.iter().map(|w| w.cycle_start_ms).min()?;
        let end = self.windows.iter().map(|w| w.cycle_end_ms).max()?;
        Some((start, end))
    }

    pub fn connectors(&self) -> Vec<String> {
        self.windows.iter().map(|w| w.connector.clone()).collect()
    }

    /// The same connectors over the period immediately before each one's *own* cycle — the
    /// comparison the impact view makes. Every window is shifted back by its own length, because
    /// cycles can differ in both start and duration: shifting them all by one shared figure reads
    /// part of a later-starting connector's current cycle as its history.
    pub fn previous_cycle(&self) -> Self {
        Self {
            windows: self
                .windows
                .iter()
                .map(|w| CommitmentWindow {
                    connector: w.connector.clone(),
                    cycle_start_ms: w
                        .cycle_start_ms
                        .saturating_sub((w.cycle_end_ms - w.cycle_start_ms).max(1)),
                    cycle_end_ms: w.cycle_start_ms,
                    day_secs: w.day_secs,
                })
                .collect(),
            ..self.clone()
        }
    }

    /// The same windows read at a different bucket size.
    pub fn at_resolution(&self, per_day: u32) -> Self {
        Self {
            per_day,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod commitment_query_tests {
    use super::*;

    fn window(connector: &str, start_ms: i64, end_ms: i64) -> CommitmentWindow {
        CommitmentWindow {
            connector: connector.to_string(),
            cycle_start_ms: start_ms,
            cycle_end_ms: end_ms,
            day_secs: 86_400,
        }
    }

    fn query(windows: Vec<CommitmentWindow>) -> CommitmentAnalyticsQuery {
        CommitmentAnalyticsQuery {
            merchant_id: "m1".to_string(),
            windows,
            per_day: 24,
            audit_limit: 50,
            steered_approach: "SR_SELECTION_VOLUME_COMMITMENT".to_string(),
            amount_scale: 100.0,
        }
    }

    const DAY: i64 = 86_400_000;

    /// Each commitment's history is the period before *its* cycle. A document whose cycles open on
    /// different days would otherwise read the later one's opening days as its own baseline.
    #[test]
    fn every_window_steps_back_by_its_own_length() {
        let q = query(vec![
            window("stripe", 30 * DAY, 61 * DAY),
            window("adyen", 33 * DAY, 64 * DAY),
        ]);
        let previous = q.previous_cycle();
        let bounds: Vec<(i64, i64)> = previous
            .windows
            .iter()
            .map(|w| (w.cycle_start_ms / DAY, w.cycle_end_ms / DAY))
            .collect();
        assert_eq!(bounds, vec![(-1, 30), (2, 33)]);
    }

    #[test]
    fn resolution_changes_the_bucket_size_and_nothing_else() {
        let q = query(vec![window("stripe", 0, 31 * DAY)]);
        let daily = q.at_resolution(1);
        assert_eq!(daily.per_day, 1);
        assert_eq!(daily.windows.len(), 1);
        assert_eq!(daily.amount_scale, q.amount_scale);
    }
}

/// One PSP's volume in one bucket of its cycle, for the pacing chart.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentDayVolume {
    pub connector: String,
    /// Whole contract days since this PSP's cycle opened (0 = the first day).
    pub day_index: u32,
    /// Where the bucket starts in fractional contract days, at the resolution asked for.
    pub day: f64,
    pub total: f64,
    /// Of `total`, what the nudge moved here.
    pub steered: f64,
    pub payments: u64,
    pub steered_payments: u64,
}

/// What kind of audit entry an event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitmentAuditKind {
    Forecast,
    Steered,
    Eliminated,
}

/// One entry in the audit trail, reconstructed from stored events so it survives restarts.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentAuditEvent {
    pub at_epoch_ms: i64,
    pub kind: CommitmentAuditKind,
    /// The contract execution this belongs to. `None` on events written before runs were named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connector: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
}

/// Per-PSP totals over one window: `steered_*` moved *to* it, `ceded_*` moved *away* from it.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentWindowTotals {
    pub connector: String,
    pub payments: u64,
    pub volume: f64,
    pub steered_payments: u64,
    pub steered_volume: f64,
    pub ceded_payments: u64,
    pub ceded_volume: f64,
}

/// What the pacing dashboard reads from analytics, gathered in one pass.
#[derive(Debug, Clone, Default)]
pub struct CommitmentAnalytics {
    pub series: Vec<CommitmentDayVolume>,
    pub audit: Vec<CommitmentAuditEvent>,
}

/// The impact view's own read: this cycle against the one before it, totals and day-by-day.
/// Separate from `CommitmentAnalytics` because it spans two windows, and only one page asks for it.
#[derive(Debug, Clone, Default)]
pub struct CommitmentImpactData {
    pub before: Vec<CommitmentWindowTotals>,
    pub during: Vec<CommitmentWindowTotals>,
    pub baseline_days: Vec<CommitmentDayVolume>,
    pub cycle_days: Vec<CommitmentDayVolume>,
}

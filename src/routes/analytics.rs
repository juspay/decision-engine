use crate::analytics::models::{
    PaymentAuditOutcome, PaymentAuditPaymentFilters, PaymentFieldFilter,
};
use crate::analytics::{
    cost_savings as fetch_cost_savings, decisions as fetch_decisions,
    experiment_results as fetch_experiment_results,
    experiment_transactions as fetch_experiment_transactions,
    gateway_scores as fetch_gateway_scores, incident_explanation as fetch_incident_explanation,
    incident_impact_by_value as fetch_incident_impact_by_value,
    log_summaries as fetch_log_summaries, overview as fetch_overview,
    payment_audit as fetch_payment_audit,
    payment_audit_filter_options as fetch_payment_audit_filter_options,
    preview_trace as fetch_preview_trace, routing_events as fetch_routing_events,
    routing_stats as fetch_routing_stats, transaction_timeline as fetch_transaction_timeline,
    transaction_timeline_dimensions as fetch_transaction_timeline_dimensions, AnalyticsQuery,
    AuthBandSpec, ExperimentResultsQuery, ExperimentTransactionsQuery, PaymentAuditQuery,
    RoutingEventsQuery,
};
use crate::custom_extractors::{AuthenticatedAnalyticsContext, Json, TenantStateResolver};
use crate::error;
use crate::middleware::metered;
use axum::extract::Query;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Clone, Deserialize)]
pub struct AnalyticsQueryParams {
    pub range: Option<String>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub card_network: Option<String>,
    pub card_is_in: Option<String>,
    pub currency: Option<String>,
    pub country: Option<String>,
    pub auth_type: Option<String>,
    pub gateway: Option<String>,
    pub payment_id: Option<String>,
    pub request_id: Option<String>,
    pub route: Option<String>,
    pub status: Option<String>,
    pub flow_type: Option<String>,
    pub routing_approach: Option<String>,
    pub exclude_routing_approach: Option<String>,
    pub error_code: Option<String>,
    pub scope: Option<String>,
    pub routing_kind: Option<String>,
    /// Payment audit only: `success`, `failure` or `pending`.
    pub outcome: Option<String>,
    /// Payment audit only: amount bounds, inclusive.
    pub min_amount: Option<f64>,
    pub max_amount: Option<f64>,
    /// Payment audit only: compare routing decisions with reported update connectors.
    pub connector_mismatch: Option<bool>,
    /// Payment audit only: a JSON object of routing keys or `metadata.<key>` names to values.
    pub payment_fields: Option<String>,
    /// Transaction timeline only: the attribute to split payments by (default `connector`).
    pub dimension: Option<String>,
    /// Transaction timeline only: narrow to the payments decided in this SR dimension.
    pub sr_dimension: Option<String>,
}

fn analytics_query_from_params(
    merchant_id: String,
    params: &AnalyticsQueryParams,
) -> AnalyticsQuery {
    AnalyticsQuery::from_request(
        merchant_id,
        params.range.clone(),
        params.start_ms,
        params.end_ms,
        params.page,
        params.page_size,
        params.payment_method_type.clone(),
        params.payment_method.clone(),
        params.card_network.clone(),
        params.card_is_in.clone(),
        params.currency.clone(),
        params.country.clone(),
        params.auth_type.clone(),
        params.gateway.clone(),
        params.routing_kind.clone(),
    )
}

fn payment_audit_query_from_params(
    state: &crate::app::TenantAppState,
    merchant_id: String,
    params: &AnalyticsQueryParams,
) -> Result<PaymentAuditQuery, error::ContainerError<error::ApiError>> {
    let no_keys = BTreeMap::new();
    let routing_keys = state
        .config
        .routing_config
        .as_ref()
        .map_or(&no_keys, |config| &config.keys.keys);
    let fields = PaymentFieldFilter::parse_all(params.payment_fields.as_deref(), routing_keys)
        .map_err(error::ApiError::ValidationError)?;
    Ok(PaymentAuditQuery::from_request(
        merchant_id,
        params.range.clone(),
        params.start_ms,
        params.end_ms,
        params.page,
        params.page_size,
        params.payment_id.clone(),
        params.request_id.clone(),
        params.gateway.clone(),
        params.route.clone(),
        params.status.clone(),
        params.flow_type.clone(),
        params.routing_approach.clone(),
        params.exclude_routing_approach.clone(),
        params.error_code.clone(),
        params.scope.clone(),
        params.routing_kind.clone(),
    )
    .with_payment_filters(PaymentAuditPaymentFilters {
        connector_mismatch: params.connector_mismatch.unwrap_or(false),
        outcome: PaymentAuditPaymentFilters::values(params.outcome.as_deref())
            .iter()
            .filter_map(|value| PaymentAuditOutcome::from_query(Some(value)))
            .collect(),
        currency: PaymentAuditPaymentFilters::values(params.currency.as_deref()),
        payment_method: PaymentAuditPaymentFilters::values(params.payment_method.as_deref()),
        payment_method_type: PaymentAuditPaymentFilters::values(
            params.payment_method_type.as_deref(),
        ),
        card_network: PaymentAuditPaymentFilters::values(params.card_network.as_deref()),
        auth_type: PaymentAuditPaymentFilters::values(params.auth_type.as_deref()),
        min_amount: params.min_amount,
        max_amount: params.max_amount,
        fields,
    }))
}

pub fn serve() -> axum::Router<Arc<crate::tenant::GlobalAppState>> {
    axum::Router::<Arc<crate::tenant::GlobalAppState>>::new()
        .route("/", metered!(get, overview))
        .route("/overview", metered!(get, overview))
        .route("/gateway-scores", metered!(get, gateway_scores))
        .route("/decisions", metered!(get, decisions))
        .route("/routing-stats", metered!(get, routing_stats))
        .route("/cost-savings", metered!(get, cost_savings))
        .route("/transaction-timeline", metered!(get, transaction_timeline))
        .route(
            "/transaction-timeline/dimensions",
            metered!(get, transaction_timeline_dimensions),
        )
        .route(
            "/transaction-timeline/explain",
            metered!(get, transaction_timeline_explain),
        )
        .route(
            "/transaction-timeline/impact",
            metered!(get, transaction_timeline_impact),
        )
        .route("/routing-events", metered!(get, routing_events))
        .route("/log-summaries", metered!(get, log_summaries))
        .route("/payment-audit", metered!(get, payment_audit))
        .route(
            "/payment-audit/filter-options",
            metered!(get, payment_audit_filter_options),
        )
        .route("/preview-trace", metered!(get, preview_trace))
        .route(
            "/experiment/:experiment_id/results",
            metered!(get, experiment_results),
        )
        .route(
            "/experiment/:experiment_id/transactions",
            metered!(get, experiment_transactions),
        )
}

pub async fn overview(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<Json<crate::analytics::AnalyticsOverviewResponse>, error::ContainerError<error::ApiError>>
{
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    let response = fetch_overview(&state, &query).await?;
    Ok(Json(response))
}

pub async fn gateway_scores(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsGatewayScoresResponse>,
    error::ContainerError<error::ApiError>,
> {
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    Ok(Json(fetch_gateway_scores(&state, &query).await?))
}

pub async fn decisions(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<Json<crate::analytics::AnalyticsDecisionResponse>, error::ContainerError<error::ApiError>>
{
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    Ok(Json(fetch_decisions(&state, &query).await?))
}

pub async fn routing_stats(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsRoutingStatsResponse>,
    error::ContainerError<error::ApiError>,
> {
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    Ok(Json(fetch_routing_stats(&state, &query).await?))
}

pub async fn cost_savings(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsCostSavingsResponse>,
    error::ContainerError<error::ApiError>,
> {
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    Ok(Json(fetch_cost_savings(&state, &query).await?))
}

/// The merchant's payments over time, split by `dimension` and connector, with their outcomes,
/// PSP failure reasons, routing approaches and the API errors in each bucket.
pub async fn transaction_timeline(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsTransactionTimelineResponse>,
    error::ContainerError<error::ApiError>,
> {
    let dimension = crate::analytics::TimelineDimension::from_query(params.dimension.as_deref())
        .ok_or(error::ApiError::ValidationError(
            "dimension must be one of connector, sr_dimension, payment_method_type, \
             payment_method, card_network, card_is_in, currency, country, auth_type",
        ))?;
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    let sr_dimension = params.sr_dimension.as_deref().map(str::trim);
    Ok(Json(
        fetch_transaction_timeline(&state, &query, dimension, sr_dimension).await?,
    ))
}

/// The incident window `start_ms`..`end_ms` the explain and impact endpoints read.
fn incident_window(
    params: &AnalyticsQueryParams,
) -> Result<(i64, i64), error::ContainerError<error::ApiError>> {
    match (params.start_ms, params.end_ms) {
        (Some(start_ms), Some(end_ms)) if start_ms < end_ms => Ok((start_ms, end_ms)),
        _ => Err(error::ApiError::ValidationError(
            "start_ms and end_ms are required, with start_ms before end_ms",
        )
        .into()),
    }
}

/// What the incident window cost on each value of `dimension`, per currency.
pub async fn transaction_timeline_impact(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsTimelineImpactResponse>,
    error::ContainerError<error::ApiError>,
> {
    let window = incident_window(&params)?;
    let dimension = crate::analytics::TimelineDimension::from_query(params.dimension.as_deref())
        .ok_or(error::ApiError::ValidationError(
            "dimension must be one of connector, sr_dimension, payment_method_type, \
             payment_method, card_network, card_is_in, currency, country, auth_type",
        ))?;
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    let sr_dimension = params.sr_dimension.as_deref().map(str::trim);
    Ok(Json(
        fetch_incident_impact_by_value(&state, &query, dimension, sr_dimension, window).await?,
    ))
}

/// Why approval dropped in the incident window: the smallest slice of payments that holds the drop.
pub async fn transaction_timeline_explain(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsIncidentExplanation>,
    error::ContainerError<error::ApiError>,
> {
    let window = incident_window(&params)?;
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    let sr_dimension = params.sr_dimension.as_deref().map(str::trim);
    Ok(Json(
        fetch_incident_explanation(&state, &query, sr_dimension, window).await?,
    ))
}

/// The SR dimensions the merchant's payments were decided in over the window, and which splits
/// carry more than one value, so the transaction story only offers what the merchant uses.
pub async fn transaction_timeline_dimensions(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsTimelineDimensionsResponse>,
    error::ContainerError<error::ApiError>,
> {
    let merchant = crate::auth::session_merchant(Some(&auth_context))
        .ok_or(error::ApiError::ValidationError("missing merchant"))?;
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    Ok(Json(
        fetch_transaction_timeline_dimensions(&state, &merchant, &query).await?,
    ))
}

pub async fn log_summaries(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<
    Json<crate::analytics::AnalyticsLogSummariesResponse>,
    error::ContainerError<error::ApiError>,
> {
    let query = analytics_query_from_params(auth_context.merchant_id.clone(), &params);
    Ok(Json(fetch_log_summaries(&state, &query).await?))
}

pub async fn payment_audit(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<Json<crate::analytics::PaymentAuditResponse>, error::ContainerError<error::ApiError>> {
    let query = payment_audit_query_from_params(&state, auth_context.merchant_id.clone(), &params)?;
    Ok(Json(fetch_payment_audit(&state, &query).await?))
}

/// The values the payment audit's dropdown filters can take: what the merchant's payments in the
/// window (`range` or `start_ms`/`end_ms`) carried.
pub async fn payment_audit_filter_options(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<Json<crate::analytics::PaymentAuditFilterOptions>, error::ContainerError<error::ApiError>>
{
    let query = payment_audit_query_from_params(&state, auth_context.merchant_id.clone(), &params)?;
    Ok(Json(
        fetch_payment_audit_filter_options(&state, &query).await?,
    ))
}

pub async fn preview_trace(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<AnalyticsQueryParams>,
) -> Result<Json<crate::analytics::PaymentAuditResponse>, error::ContainerError<error::ApiError>> {
    let query = payment_audit_query_from_params(&state, auth_context.merchant_id.clone(), &params)?;
    Ok(Json(fetch_preview_trace(&state, &query).await?))
}

#[derive(Debug, Clone, Deserialize)]
pub struct RoutingEventsParams {
    pub range: Option<String>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub payment_method_type: Option<String>,
    pub payment_method: Option<String>,
    pub min_transaction_count: Option<i64>,
    pub min_score_delta: Option<f64>,
    pub tolerance_pp: Option<f64>,
    pub limit: Option<u32>,
    pub bucket: Option<String>,
}

pub async fn routing_events(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    Query(params): Query<RoutingEventsParams>,
) -> Result<Json<crate::analytics::RoutingEventsResponse>, error::ContainerError<error::ApiError>> {
    // Auth-band events are a multi-objective concept, so only surface them when MO
    // routing is enabled for the merchant (same feature flag the decider checks).
    // When on, mirror the live decision band: caller override → per-candidate noise
    // floor. When off, leave the band Off so only LeaderChanged events are emitted.
    let auth_band = resolve_auth_band(&auth_context.merchant_id, params.tolerance_pp).await;
    let query = RoutingEventsQuery::from_request(
        auth_context.merchant_id.clone(),
        params.range,
        params.start_ms,
        params.end_ms,
        params.payment_method_type,
        params.payment_method,
        params.min_transaction_count,
        params.min_score_delta,
        auth_band,
        params.limit,
        params.bucket,
    );
    Ok(Json(fetch_routing_events(&state, &query).await?))
}

/// Resolve how the routing-events historical detector should compute the auth band.
///
/// Auth-band crossing events (`gateway_entered_auth_band` / `gateway_exited_auth_band`,
/// surfaced in the UI as "{gateway} fluctuating at the cost-savings cutoff") are turned
/// OFF: this always returns `AuthBandSpec::Off`, so `emit_auth_band_events` never runs and
/// only `leader_changed` events are emitted.
///
/// To re-enable, restore the derivation below (kept for reference): mirror the live decider —
/// `Off` when multi-objective routing is off for the merchant; otherwise an explicit caller
/// override wins as a fixed band, and absent that a per-candidate **noise floor** derived from
/// the merchant's SRV3 bucket size (`z·√(σ_leader² + σ_cand²)`):
///
/// ```ignore
/// let multi_objective_on = crate::redis::feature::is_feature_enabled(
///     "cost_savings_enabled".to_string(),
///     merchant_id.to_string(),
///     crate::feedback::constants::kvRedis(),
/// ).await;
/// if !multi_objective_on { return AuthBandSpec::Off; }
/// match explicit {
///     Some(half_width) => AuthBandSpec::Fixed(half_width.max(0.0)),
///     None => {
///         let bucket_size =
///             crate::decider::gatewaydecider::flow_new::load_srv3_default_bucket_size(merchant_id).await;
///         AuthBandSpec::NoiseFloor { bucket_size, z: crate::decider::gatewaydecider::multi_objective::Z_NOISE }
///     }
/// }
/// ```
async fn resolve_auth_band(_merchant_id: &str, _explicit: Option<f64>) -> AuthBandSpec {
    AuthBandSpec::Off
}

/// Rejects an `endpoint` query value this build does not recognise, which would otherwise match
/// no events and read as an experiment with no traffic.
fn known_experiment_endpoint(
    endpoint: Option<crate::euclid::types::ExperimentEndpoint>,
) -> Result<Option<crate::euclid::types::ExperimentEndpoint>, error::ContainerError<error::ApiError>>
{
    match endpoint {
        Some(crate::euclid::types::ExperimentEndpoint::Unknown) => {
            Err(error::ApiError::ValidationError(
                "endpoint must be one of hybrid_routing, decide_gateway, evaluate",
            )
            .into())
        }
        other => Ok(other),
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExperimentResultsParams {
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub min_sample_size: Option<u32>,
    pub guardrail_threshold_pp: Option<f64>,
    /// Common business margin (fraction of ticket) to value net EV for cost/autopilot
    /// experiments. Omitted → `DEFAULT_EVALUATION_MARGIN`.
    pub evaluation_margin: Option<f64>,
    /// `hybrid_routing`, `decide_gateway` or `evaluate`. Omitted → every endpoint.
    pub endpoint: Option<crate::euclid::types::ExperimentEndpoint>,
    /// Variant ids to report, comma-separated, in order. The significance level is corrected for
    /// these and for every other variant that recorded payments. Omitted → the variants the
    /// recorded payments name.
    pub variants: Option<String>,
}

pub async fn experiment_results(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    axum::extract::Path(experiment_id): axum::extract::Path<String>,
    Query(params): Query<ExperimentResultsParams>,
) -> Result<Json<crate::analytics::ExperimentResultsResponse>, error::ContainerError<error::ApiError>>
{
    let query = ExperimentResultsQuery {
        experiment_id,
        merchant_id: auth_context.merchant_id.clone(),
        start_ms: params.start_ms,
        end_ms: params.end_ms,
        min_sample_size: params.min_sample_size.unwrap_or(1000),
        guardrail_threshold_pp: params.guardrail_threshold_pp.unwrap_or(3.0),
        evaluation_margin: params.evaluation_margin.unwrap_or(
            crate::analytics::clickhouse::endpoints::experiment_results::DEFAULT_EVALUATION_MARGIN,
        ),
        endpoint: known_experiment_endpoint(params.endpoint)?,
        variant_ids: params
            .variants
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect(),
    };
    Ok(Json(fetch_experiment_results(&state, &query).await?))
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExperimentTransactionsParams {
    pub start_ms: Option<i64>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    pub endpoint: Option<crate::euclid::types::ExperimentEndpoint>,
}

pub async fn experiment_transactions(
    TenantStateResolver(state): TenantStateResolver,
    AuthenticatedAnalyticsContext(auth_context): AuthenticatedAnalyticsContext,
    axum::extract::Path(experiment_id): axum::extract::Path<String>,
    Query(params): Query<ExperimentTransactionsParams>,
) -> Result<
    Json<crate::analytics::ExperimentTransactionsResponse>,
    error::ContainerError<error::ApiError>,
> {
    let query = ExperimentTransactionsQuery {
        experiment_id,
        merchant_id: auth_context.merchant_id.clone(),
        start_ms: params.start_ms,
        page: params.page.unwrap_or(1),
        page_size: params.page_size.unwrap_or(50).min(100),
        endpoint: known_experiment_endpoint(params.endpoint)?,
    };
    Ok(Json(fetch_experiment_transactions(&state, &query).await?))
}

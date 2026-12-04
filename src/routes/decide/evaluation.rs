//! The routing evaluator behind `/decide` and `/routing/hybrid`: it runs the rule layer and the
//! success-rate layer, records one audit event for the call, and hands the resolved
//! [`RoutingEvaluation`] to the endpoint to write as its response.

use crate::analytics::clickhouse::common::STATIC_ROUTING_APPROACH;
use crate::analytics::payload::{current_response_snapshot, masked_payload, omitted_payload};
use crate::analytics::{
    serialize_details, AnalyticsFlowContext, AnalyticsRoute, ApiFlow, DomainAnalyticsEvent,
    FlowType,
};
use crate::custom_extractors::{Json, RequestIds};
use crate::decider::gatewaydecider::flow_new::{
    decider_full_payload_hs_function, store_scoring_context_without_decider,
};
use crate::decider::gatewaydecider::types::{DecidedGateway, DomainDeciderRequestForApiCallV2};
use crate::error::ContainerError;
use crate::euclid::ast::ConnectorInfo;
use crate::euclid::errors::EuclidErrors;
use crate::euclid::handlers::routing_rules::{
    routing_evaluate_with_analytics, RoutingEvaluateAnalyticsFlows,
};
use crate::euclid::types::ExperimentEndpoint;
use crate::feedback::constants::kvRedis;
use crate::metrics::{API_LATENCY_HISTOGRAM, API_REQUEST_COUNTER, API_REQUEST_TOTAL_COUNTER};
use crate::redis::feature::is_feature_enabled;
use crate::types::decide::DecideRequest;
use crate::types::hybrid_routing::HybridRoutingRequest;
use crate::types::routing_evaluation::{RoutingEvaluation, SuccessRateOutcome};
use axum::response::IntoResponse;
use serde::Serialize;
use std::time::Instant;

fn to_json_value_or_invalid<T: Serialize>(
    value: &T,
    context: &str,
    mask_secrets: bool,
) -> Result<serde_json::Value, ContainerError<EuclidErrors>> {
    let serialized = if mask_secrets {
        masking::masked_serialize(value)
    } else {
        serde_json::to_value(value)
    };
    serialized.map_err(|err| {
        crate::logger::error!(
            serialization_context = context,
            "Failed to serialize hybrid routing response field: {}",
            err
        );
        EuclidErrors::FailedToSerializeJsonToString.into()
    })
}

fn insert_serialized<T: Serialize>(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    value: &T,
    context: &str,
    mask_secrets: bool,
) -> Result<(), ContainerError<EuclidErrors>> {
    to_json_value_or_invalid(value, context, mask_secrets).map(|json_value| {
        map.insert(key.to_string(), json_value);
    })
}

fn log_serializable_response<T: Serialize>(label: &str, value: &T) {
    match masking::masked_serialize(value) {
        Ok(response_value) => {
            crate::logger::debug!(decision_engine_response_label = label, decision_engine_response = ?response_value)
        }
        Err(err) => crate::logger::warn!(
            decision_engine_response_label = label,
            "Failed to serialize response for logging: {}",
            err
        ),
    }
}

/// The client-facing connector list for a static routing result. A straight clone of
/// `evaluated_output`, which is already the routing answer — selection at the head, eligible
/// fallbacks behind it (see `routing_evaluate`).
///
/// Not `eligible_connectors`, which is what the rule *could* pick, in declaration order, not what
/// it *chose*.
fn extract_static_eligible_gateways(
    response: &crate::euclid::types::RoutingEvaluateResponse,
) -> Vec<ConnectorInfo> {
    response.evaluated_output.clone()
}

fn extract_gateway_identifiers(connectors: &[ConnectorInfo]) -> Vec<String> {
    connectors.iter().map(ConnectorInfo::identifier).collect()
}

pub const SR_ROUTING_FEATURE_FLAG: &str = "sr_routing_enabled";
/// Whether outcomes of hybrid payments decided by their rule output (SR skipped) update SR scores.
pub const SR_SCORES_FROM_RULE_ROUTING_FEATURE_FLAG: &str = "sr_scores_from_rule_routing_enabled";

#[derive(Serialize)]
struct DynamicRoutingEnvelope<'a> {
    status: &'static str,
    decision: Option<&'a DecidedGateway>,
    fallback_connectors: Option<&'a [ConnectorInfo]>,
}

/// The audit record of an evaluation: `static_routing`, `dynamic_routing` and
/// `evaluated_connectors`, each present only when that part produced something. The analytics
/// queries read it at these paths, and `/routing/hybrid` answers with it.
/// The analytics copy uses masked serialization before field types are erased into JSON values.
fn record_body(
    evaluation: &RoutingEvaluation,
    mask_secrets: bool,
) -> Result<serde_json::Map<String, serde_json::Value>, ContainerError<EuclidErrors>> {
    let mut res = serde_json::Map::new();
    if let Some(static_response) = evaluation.static_routing.as_ref() {
        insert_serialized(
            &mut res,
            "static_routing",
            static_response,
            "static_routing",
            mask_secrets,
        )?;
    }
    let dynamic_payload = match &evaluation.success_rate {
        SuccessRateOutcome::Applied(decision) => Some(DynamicRoutingEnvelope {
            status: "success",
            decision: Some(decision),
            fallback_connectors: None,
        }),
        SuccessRateOutcome::Failed {
            fallback_connectors,
            ..
        } => Some(DynamicRoutingEnvelope {
            status: "fallback",
            decision: None,
            fallback_connectors: Some(fallback_connectors),
        }),
        SuccessRateOutcome::Skipped => None,
    };
    if let Some(dynamic_payload) = dynamic_payload {
        insert_serialized(
            &mut res,
            "dynamic_routing",
            &dynamic_payload,
            "dynamic_routing",
            mask_secrets,
        )?;
    }
    if let Some(connectors) = evaluation.evaluated_connectors.as_ref() {
        insert_evaluated_connectors(&mut res, connectors, mask_secrets)?;
    }
    Ok(res)
}

/// Stores the normalized client-facing connector field.
///
/// Clients should rely on `evaluated_connectors` for connector consumption
/// instead of branching on static/dynamic payload shapes.
fn insert_evaluated_connectors(
    map: &mut serde_json::Map<String, serde_json::Value>,
    connectors: &[ConnectorInfo],
    mask_secrets: bool,
) -> Result<(), ContainerError<EuclidErrors>> {
    insert_serialized(
        map,
        "evaluated_connectors",
        &connectors.to_vec(),
        "evaluated_connectors",
        mask_secrets,
    )
}

/// The audit record of one hybrid call. The whole request and the whole response are captured
/// once, with the pieces the audit page reads: connector scores and the selection reason.
#[derive(Serialize)]
struct HybridRoutingSuccessDetail<'a> {
    /// The SR dimension the dynamic decision scored in, top-level so ClickHouse copies it into
    /// the `sr_dimension` column at insert. Absent when only static routing ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    sr_dimension: Option<&'a str>,
    request: &'a HybridRoutingRequest,
    response: &'a serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_request: Option<&'a DecideRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_response: Option<&'a serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    score_context: Option<&'a serde_json::Value>,
    selection_reason: &'a HybridDecisionSummary,
}

#[derive(Serialize)]
struct HybridRoutingFailureDetail<'a> {
    request: &'a HybridRoutingRequest,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_request: Option<&'a DecideRequest>,
    error: serde_json::Value,
}

/// What a successful hybrid call resolved to. This is the `selection_reason` of its audit event,
/// so the field order here is the order the audit page reads. `score_context` rides along for the
/// detail's own field and stays out of the reason.
#[derive(Serialize)]
struct HybridDecisionSummary {
    decided_gateway: Option<String>,
    routing_approach: String,
    dynamic_status: &'static str,
    #[serde(
        serialize_with = "serialize_connector_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    static_connectors: Vec<String>,
    priority_logic_tag: Option<String>,
    #[serde(skip_serializing)]
    score_context: Option<serde_json::Value>,
    /// The dynamic decision's SR dimension; recorded on the detail, not in the reason.
    #[serde(skip_serializing)]
    sr_dimension: Option<String>,
}

impl HybridDecisionSummary {
    fn static_only(dynamic_status: &'static str, connectors: Vec<String>) -> Self {
        Self {
            decided_gateway: connectors.first().cloned(),
            routing_approach: STATIC_ROUTING_APPROACH.to_string(),
            dynamic_status,
            static_connectors: connectors,
            priority_logic_tag: None,
            score_context: None,
            sr_dimension: None,
        }
    }
}

fn serialize_connector_list<S>(connectors: &[String], serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(&connectors.join(", "))
}

/// A decider that refused the call, with the error response it answered with.
pub struct HybridFailure {
    response: axum::response::Response,
    error_code: String,
    error_message: String,
    error: serde_json::Value,
}

/// Why an evaluation produced no decision.
pub enum EvaluationError {
    Rejected(Box<HybridFailure>),
    Failed(ContainerError<EuclidErrors>),
}

impl From<ContainerError<EuclidErrors>> for EvaluationError {
    fn from(error: ContainerError<EuclidErrors>) -> Self {
        Self::Failed(error)
    }
}

impl axum::response::IntoResponse for EvaluationError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Rejected(failure) => failure.response,
            Self::Failed(error) => error.into_response(),
        }
    }
}

impl From<EvaluationError> for crate::error::RouteError {
    fn from(error: EvaluationError) -> Self {
        match error {
            EvaluationError::Rejected(failure) => {
                let status = failure.response.status();
                let cause = format!("{}: {}", failure.error_code, failure.error);
                if status.is_server_error() {
                    Self::internal(cause)
                } else {
                    Self::new(status, failure.error_message).with_cause(cause)
                }
            }
            EvaluationError::Failed(error) => error.into(),
        }
    }
}

/// Runs one evaluation and answers with the body `render` writes from it, given the call's request
/// id; `None` answers with the audit record itself.
pub(crate) async fn evaluate(
    ids: RequestIds,
    payload: HybridRoutingRequest,
    decide_request: Option<DecideRequest>,
    render: impl FnOnce(
            RoutingEvaluation,
            String,
        ) -> Result<Option<axum::response::Response>, ContainerError<EuclidErrors>>
        + Send,
) -> Result<axum::response::Response, EvaluationError> {
    // Both endpoints record the same flow types, which the decision analytics select on; the
    // route and the stage say which endpoint answered.
    let (route, routed_stage, failed_stage) = if decide_request.is_some() {
        (AnalyticsRoute::Decide, "decide_routed", "decide_failed")
    } else {
        (
            AnalyticsRoute::RoutingHybrid,
            "hybrid_routed",
            "hybrid_failed",
        )
    };
    let HybridRoutingRequest {
        mut static_routing_request,
        dynamic_routing_request,
    } = payload;
    if let Some(request) = static_routing_request.as_mut() {
        crate::routes::profile_connectors::transform_fallback(request).await?;
    }
    let dynamic_routing_request = if decide_request.is_some() {
        dynamic_routing_request.map(|mut dynamic| {
            dynamic.eligible_gateway_list = static_routing_request
                .as_ref()
                .and_then(|request| request.fallback_output.as_ref())
                .map(|connectors| extract_gateway_identifiers(connectors));
            dynamic
        })
    } else {
        static_routing_request.as_ref().map(|request| {
            DomainDeciderRequestForApiCallV2::from((request, dynamic_routing_request))
        })
    };
    let recorded_request = HybridRoutingRequest {
        static_routing_request: static_routing_request.clone(),
        dynamic_routing_request: dynamic_routing_request.clone(),
    };

    // Both halves and the audit event share one request id, minted when the caller sent none.
    let ids = RequestIds {
        request_id: Some(
            ids.request_id
                .unwrap_or_else(crate::analytics::next_event_id),
        ),
        ..ids
    };
    let request_id = ids.request_id.clone().unwrap_or_default();
    let global_request_id = ids.global_request_id.clone();
    let trace_id = ids.trace_id.clone();

    let merchant_id = dynamic_routing_request
        .as_ref()
        .map(|request| request.merchant_id.clone())
        .or_else(|| {
            static_routing_request
                .as_ref()
                .map(|request| request.created_by.clone())
        });
    let payment_id = dynamic_routing_request
        .as_ref()
        .map(|request| request.payment_id().to_string())
        .or_else(|| {
            static_routing_request
                .as_ref()
                .and_then(|request| request.payment_id.clone())
        });
    let span = tracing::Span::current();
    if let Some(value) = merchant_id.as_deref().filter(|value| !value.is_empty()) {
        span.record("merchant_id", value);
    }
    if let Some(value) = payment_id.as_deref().filter(|value| !value.is_empty()) {
        span.record("payment_id", value);
    }
    let auth_type = dynamic_routing_request
        .as_ref()
        .and_then(|request| request.auth_type());

    DomainAnalyticsEvent {
        merchant_id: merchant_id.clone(),
        payment_id: payment_id.clone(),
        request_id: Some(request_id.clone()),
        global_request_id: global_request_id.clone(),
        trace_id: trace_id.clone(),
        auth_type: auth_type.clone(),
        ..DomainAnalyticsEvent::request_hit(
            AnalyticsFlowContext::new(ApiFlow::DynamicRouting, FlowType::RoutingHybridRequestHit),
            route,
        )
    }
    .emit();

    let is_empty_request = static_routing_request.is_none() && dynamic_routing_request.is_none();

    // Whether the dynamic (SR) half runs. An active experiment decides for the payments it serves
    // (its arm's SR layer); otherwise the merchant's `sr-routing` setting does. An arm without an SR
    // layer needs the static half's rule output, so without one the setting decides.
    let run_dynamic_routing = match dynamic_routing_request.as_ref() {
        None => false,
        Some(req) => {
            let arm_has_sr_layer =
                crate::decider::gatewaydecider::ab_test::interceptor::hybrid_arm_has_sr_layer(
                    &req.merchant_id,
                    req.payment_id(),
                )
                .await;
            match arm_has_sr_layer {
                Some(true) => true,
                Some(false) if static_routing_request.is_some() => false,
                _ => {
                    is_feature_enabled(
                        SR_ROUTING_FEATURE_FLAG.to_string(),
                        req.merchant_id.clone(),
                        kvRedis(),
                    )
                    .await
                }
            }
        }
    };

    // The static half runs silently, this call records one event for both halves below.
    let (static_routing_response, static_routing_error, static_fallback_gateways) =
        match static_routing_request {
            Some(mut req) => {
                // Preserve static fallback connectors even when static evaluation fails,
                // so dynamic can still run with a bounded candidate set.
                let fallback_gateways = req.fallback_output.clone();

                // A/B arms are assigned by payment id; both halves must see the same one so the
                // rule layer and the SR layer come from the same arm. The dynamic request's id is
                // the one scores and outcomes are recorded under, so it wins.
                let dynamic_payment_id = dynamic_routing_request
                    .as_ref()
                    .map(|dynamic| dynamic.payment_id())
                    .filter(|id| !id.is_empty());
                if let Some(dynamic_payment_id) = dynamic_payment_id {
                    if req
                        .payment_id
                        .as_deref()
                        .is_some_and(|id| !id.is_empty() && id != dynamic_payment_id)
                    {
                        crate::logger::warn!(
                            "hybrid routing: static payment_id {:?} differs from dynamic payment_id {}; using the dynamic one",
                            req.payment_id,
                            dynamic_payment_id
                        );
                    }
                    req.payment_id = Some(dynamic_payment_id.to_string());
                }

                // The decider half records the experiment decision when it runs; otherwise the
                // rule output is the decision and is recorded here.
                // The static half is measured on its own, as the dynamic half's outcome is below;
                // the request as a whole is measured by its route's `endpoint` layer.
                const STATIC_HALF: &str = "hybrid_routing_evaluate_static";
                API_REQUEST_TOTAL_COUNTER
                    .with_label_values(&[STATIC_HALF])
                    .inc();
                let timer = API_LATENCY_HISTOGRAM
                    .with_label_values(&[STATIC_HALF])
                    .start_timer();
                let result = routing_evaluate_with_analytics(
                    ids.clone(),
                    Json(req),
                    RoutingEvaluateAnalyticsFlows::routing_hybrid(),
                    ExperimentEndpoint::HybridRouting,
                    !run_dynamic_routing,
                )
                .await;
                timer.observe_duration();
                API_REQUEST_COUNTER
                    .with_label_values(&[
                        STATIC_HALF,
                        if result.is_ok() { "success" } else { "failure" },
                    ])
                    .inc();
                match result {
                    Ok(response) => (Some(response.0), None, fallback_gateways),
                    Err(err) => (None, Some(err), fallback_gateways),
                }
            }
            None => (None, None, None),
        };

    // Prefer static evaluated connectors over static fallback connectors
    // when auto-populating dynamic candidates.
    let static_eligible_gateways = static_routing_response
        .as_ref()
        .map(extract_static_eligible_gateways);

    let dynamic_fallback_gateways = static_eligible_gateways
        .clone()
        .or(static_fallback_gateways);

    let dynamic_eval_result = match dynamic_routing_request {
        Some(mut req) => {
            if run_dynamic_routing {
                let request_eligible_gateways = match req.eligible_gateway_list.take() {
                    Some(gateways) if gateways.is_empty() => None,
                    Some(gateways) => Some(gateways),
                    None => None,
                };
                let static_eligible_gateway_ids = static_eligible_gateways
                    .as_ref()
                    .filter(|connectors| !connectors.is_empty())
                    .map(|connectors| extract_gateway_identifiers(connectors));
                let fallback_eligible_gateways = dynamic_fallback_gateways
                    .clone()
                    .map(|connectors| extract_gateway_identifiers(&connectors));
                req.eligible_gateway_list = static_eligible_gateway_ids
                    .or(request_eligible_gateways)
                    .or(fallback_eligible_gateways);
                let result = decider_full_payload_hs_function(
                    req,
                    Instant::now(),
                    ExperimentEndpoint::HybridRouting,
                )
                .await;
                Some(result)
            } else {
                crate::logger::debug!(
                    "dynamic routing skipped for merchant {}: sr_routing_enabled is off or the A/B arm has no SR layer",
                    req.merchant_id
                );
                // Saved before responding so the payment's `/update-gateway-score` finds it.
                if static_routing_response.is_some()
                    && is_feature_enabled(
                        SR_SCORES_FROM_RULE_ROUTING_FEATURE_FLAG.to_string(),
                        req.merchant_id.clone(),
                        kvRedis(),
                    )
                    .await
                {
                    // The rule's evaluated connectors are the candidates, so a smart retry stays within them.
                    let rule_connectors = static_eligible_gateways
                        .as_ref()
                        .filter(|connectors| !connectors.is_empty())
                        .map(|connectors| extract_gateway_identifiers(connectors));
                    if let Err(err) = store_scoring_context_without_decider(
                        &req,
                        STATIC_ROUTING_APPROACH,
                        rule_connectors,
                    )
                    .await
                    {
                        crate::logger::warn!(
                            "failed to store scoring context for rule-routed payment {}: {}",
                            req.payment_id(),
                            err.error_message
                        );
                    }
                }
                None
            }
        }
        None => None,
    };

    let static_connector_ids = static_eligible_gateways
        .as_ref()
        .map(|connectors| extract_gateway_identifiers(connectors))
        .unwrap_or_default();

    // Resolve the call to its evaluation, its audit record and the summary its audit event needs.
    let resolve = move || -> Result<
        Result<
            (
                RoutingEvaluation,
                serde_json::Map<String, serde_json::Value>,
                serde_json::Value,
                HybridDecisionSummary,
            ),
            HybridFailure,
        >,
        ContainerError<EuclidErrors>,
    > {
        let static_error = static_routing_error
            .as_ref()
            .map(|err| err.get_inner().to_string());
        let (dynamic, evaluated_connectors, summary) = match (
            is_empty_request,
            dynamic_eval_result,
            dynamic_fallback_gateways,
            static_eligible_gateways,
            static_routing_error,
        ) {
            (true, _, _, _, _) => {
                return Err(EuclidErrors::InvalidRequest(
                    "At least one of static_routing_request or dynamic_routing_request must be provided."
                        .to_string(),
                )
                .into())
            }
            (false, Some(Ok(dynamic_ok)), _, _, _) => {
                // Dynamic winner is the first-class output for normalized connector field.
                let summary = HybridDecisionSummary {
                    decided_gateway: Some(dynamic_ok.decided_gateway.clone()),
                    routing_approach: dynamic_ok.routing_approach.to_string(),
                    priority_logic_tag: dynamic_ok.priority_logic_tag.clone(),
                    score_context: dynamic_ok.gateway_priority_map.clone(),
                    sr_dimension: dynamic_ok.routing_dimension.clone(),
                    dynamic_status: "success",
                    static_connectors: static_connector_ids,
                };
                let dynamic_connector = vec![ConnectorInfo::from_identifier(&dynamic_ok.decided_gateway)];
                (
                    SuccessRateOutcome::Applied(Box::new(dynamic_ok)),
                    Some(dynamic_connector),
                    summary,
                )
            }
            (false, Some(Err(dynamic_err)), Some(dynamic_fallback), _, _) => {
                // when dynamic fails but fallback connectors exist,
                // return fallback connectors instead of hard-failing.
                let fallback_ids = extract_gateway_identifiers(&dynamic_fallback);
                (
                    SuccessRateOutcome::Failed {
                        error_message: dynamic_err.error_message,
                        fallback_connectors: dynamic_fallback.clone(),
                    },
                    Some(dynamic_fallback),
                    HybridDecisionSummary::static_only("fallback", fallback_ids),
                )
            }
            (false, Some(Err(dynamic_err)), None, _, _) => {
                log_serializable_response("dynamic_error_response", &dynamic_err);
                let error = masked_payload(&dynamic_err);
                return Ok(Err(HybridFailure {
                    error_code: dynamic_err.error_code.clone(),
                    error_message: dynamic_err.error_message.clone(),
                    error,
                    response: dynamic_err.into_response(),
                }));
            }
            (false, None, _, Some(static_gateways), _) => (
                SuccessRateOutcome::Skipped,
                Some(static_gateways),
                HybridDecisionSummary::static_only("skipped", static_connector_ids),
            ),
            (false, None, Some(dynamic_fallback), None, _) => {
                let fallback_ids = extract_gateway_identifiers(&dynamic_fallback);
                (
                    SuccessRateOutcome::Skipped,
                    Some(dynamic_fallback),
                    HybridDecisionSummary::static_only("skipped", fallback_ids),
                )
            }
            (false, None, _, None, Some(static_err)) => {
                crate::logger::debug!(decision_engine_response_label = "static_error_response", error = ?static_err);
                let error_message = static_err.get_inner().to_string();
                let error = static_err
                    .downcast_ref::<crate::error::ApiErrorResponse>()
                    .map(masked_payload)
                    .unwrap_or_else(omitted_payload);
                return Ok(Err(HybridFailure {
                    error_code: "HYBRID_STATIC_ROUTING_FAILED".to_string(),
                    error_message,
                    error,
                    response: static_err.into_response(),
                }));
            }
            (false, None, _, None, None) => (
                SuccessRateOutcome::Skipped,
                None,
                HybridDecisionSummary::static_only("skipped", static_connector_ids),
            ),
        };
        let evaluation = RoutingEvaluation {
            static_routing: static_routing_response,
            static_error,
            success_rate: dynamic,
            evaluated_connectors,
        };
        let record = record_body(&evaluation, false)?;
        let analytics_record = record_body(&evaluation, true)
            .map(serde_json::Value::Object)
            .unwrap_or_else(|_| omitted_payload());
        Ok(Ok((evaluation, record, analytics_record, summary)))
    };

    let dynamic_request = recorded_request.dynamic_routing_request.as_ref();
    let (payment_method, payment_method_type) = dynamic_request
        .map(|request| request.instrument().analytics_columns())
        .unwrap_or_default();
    let record_failure = |error_code: String, error_message: String, error: serde_json::Value| {
        DomainAnalyticsEvent {
            merchant_id: merchant_id.clone(),
            payment_id: payment_id.clone(),
            request_id: Some(request_id.clone()),
            global_request_id: global_request_id.clone(),
            trace_id: trace_id.clone(),
            details: serialize_details(&HybridRoutingFailureDetail {
                request: &recorded_request,
                api_request: decide_request.as_ref(),
                error,
            }),
            event_stage: Some(failed_stage.to_string()),
            auth_type: auth_type.clone(),
            ..DomainAnalyticsEvent::error(
                AnalyticsFlowContext::new(ApiFlow::DynamicRouting, FlowType::RoutingHybridError),
                route,
                error_code,
                error_message,
            )
        }
        .emit();
    };

    let api_result = match resolve() {
        Ok(Ok((evaluation, record, analytics_record, summary))) => {
            let response_value = serde_json::Value::Object(record);
            let api_response = render(evaluation, request_id.clone())?;
            // `render` wrote its typed response through `Json`, which recorded the masked copy in
            // the request's analytics capture. Both evaluation endpoints are captured routes.
            let analytics_api_response = api_response
                .as_ref()
                .map(|_| current_response_snapshot().unwrap_or_else(omitted_payload));
            crate::logger::debug!(decision_engine_success_response = ?analytics_record);
            DomainAnalyticsEvent {
                merchant_id: merchant_id.clone(),
                routing_approach: Some(summary.routing_approach.clone()),
                gateway: summary.decided_gateway.clone(),
                status: Some("success".to_string()),
                rule_name: summary.priority_logic_tag.clone(),
                details: serialize_details(&HybridRoutingSuccessDetail {
                    sr_dimension: summary.sr_dimension.as_deref(),
                    request: &recorded_request,
                    response: &analytics_record,
                    api_request: decide_request.as_ref(),
                    api_response: analytics_api_response.as_ref(),
                    score_context: summary.score_context.as_ref(),
                    selection_reason: &summary,
                }),
                payment_id: payment_id.clone(),
                request_id: Some(request_id.clone()),
                global_request_id: global_request_id.clone(),
                trace_id: trace_id.clone(),
                event_stage: Some(routed_stage.to_string()),
                payment_method_type: payment_method_type.clone(),
                payment_method: payment_method.clone(),
                auth_type: auth_type.clone(),
                card_network: dynamic_request.and_then(|request| request.card_network()),
                currency: dynamic_request.map(|request| request.currency()),
                country: dynamic_request.and_then(|request| request.country()),
                ..DomainAnalyticsEvent::new(
                    AnalyticsFlowContext::new(
                        ApiFlow::DynamicRouting,
                        FlowType::RoutingHybridDecision,
                    ),
                    route,
                )
            }
            .emit_decision();
            Ok(api_response.unwrap_or_else(|| {
                crate::custom_extractors::json_response_with_masked(
                    response_value,
                    analytics_record,
                )
            }))
        }
        Ok(Err(failure)) => {
            record_failure(
                failure.error_code.clone(),
                failure.error_message.clone(),
                failure.error.clone(),
            );
            Err(EvaluationError::Rejected(Box::new(failure)))
        }
        Err(err) => {
            let message = err.get_inner().to_string();
            record_failure(
                "HYBRID_ROUTING_FAILED".to_string(),
                message.clone(),
                serde_json::Value::String(message),
            );
            Err(err.into())
        }
    };
    api_result
}

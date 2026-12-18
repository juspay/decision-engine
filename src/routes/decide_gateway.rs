use std::time::Instant;

use crate::custom_extractors::{Json, RequestIds, ScopedJson, ScopedJsonRejection};
use crate::euclid::types::ExperimentEndpoint;
use crate::{
    analytics::{
        serialize_details, AnalyticsRoute, ApiFlow, DomainAnalyticsEvent, EventScope, FlowType,
    },
    decider::gatewaydecider::{
        flow_new::decider_full_payload_hs_function,
        types::{
            DecidedGateway, DomainDeciderRequestForApiCallV2, ErrorResponse,
            GatewayDeciderApproach, RankingAlgorithm, ResetApproach, UnifiedError,
        },
        volume_commitment::{self, test_cycle_log, STEERED_APPROACH},
    },
    logger,
};
use axum::response::IntoResponse;
use serde::Serialize;

// impl IntoResponse for ErrorResponse {
//     fn into_response(self) -> axum::http::Response<axum::body::Body> {
//         let body = serde_json::to_string(&self).unwrap();
//         axum::http::Response::builder()
//             .status(StatusCode::BAD_REQUEST)
//             .header("Content-Type", "application/json")
//             .body(axum::body::Body::from(body))
//             .unwrap()
//     }
// }

#[derive(Debug, Serialize)]
struct DecideGatewayReadFailureDetail<'a> {
    request_id: &'a str,
    response: &'a ErrorResponse,
}

#[derive(Debug, Serialize)]
struct DecideGatewaySelectionReason<'a> {
    decided_gateway: &'a str,
    routing_approach: &'a GatewayDeciderApproach,
    gateway_before_evaluation: Option<&'a str>,
    priority_logic_tag: Option<&'a str>,
    reset_approach: &'a ResetApproach,
}

#[derive(Debug, Serialize)]
struct DecideGatewaySuccessDetail<'a> {
    request: &'a DomainDeciderRequestForApiCallV2,
    response: &'a DecidedGateway,
    score_context: Option<&'a serde_json::Value>,
    selection_reason: DecideGatewaySelectionReason<'a>,
}

#[derive(Debug, Serialize)]
struct DecideGatewayFailureDetail<'a> {
    request_id: &'a str,
    request: &'a DomainDeciderRequestForApiCallV2,
    routing_approach: Option<&'a GatewayDeciderApproach>,
    response: &'a ErrorResponse,
}

#[derive(Debug, Serialize)]
struct DecideGatewayParseFailureDetail<'a> {
    request_id: &'a str,
    raw_request: masking::Secret<String>,
    response: &'a ErrorResponse,
}

pub(crate) fn requested_routing_approach(
    ranking_algorithm: Option<&RankingAlgorithm>,
    response_routing_approach: Option<&GatewayDeciderApproach>,
) -> Option<String> {
    response_routing_approach
        .map(ToString::to_string)
        .or_else(|| ranking_algorithm.map(ToString::to_string))
}

fn invalid_payment_method_response(developer_message: String) -> ErrorResponse {
    ErrorResponse::new(
        "400",
        "400",
        "Invalid payment method",
        UnifiedError::new(
            "INVALID_PAYMENT_METHOD",
            "paymentMethod and paymentMethodType are missing, swapped or do not fit together.",
            developer_message,
        ),
    )
}

impl IntoResponse for DecidedGateway {
    fn into_response(self) -> axum::http::Response<axum::body::Body> {
        Json(self).into_response()
    }
}

/// Runs the decider and records the request hit, the decision and any failure. Callers that
/// already hold a parsed request use this directly; `decide_gateway` wraps it with the raw-body
/// read and parse-failure reporting that only an HTTP entry point can do. `scope` carries the
/// request's merchant and payment IDs.
pub(crate) async fn run_decider_with_analytics(
    payload: DomainDeciderRequestForApiCallV2,
    scope: &EventScope,
    cpu_start: Instant,
) -> Result<DecidedGateway, ErrorResponse> {
    let auth_type = payload.auth_type();
    DomainAnalyticsEvent {
        auth_type: auth_type.clone(),
        ..scope.hit(FlowType::DecideGatewayRequestHit)
    }
    .emit();

    match decider_full_payload_hs_function(
        payload.clone(),
        cpu_start,
        ExperimentEndpoint::DecideGateway,
    )
    .await
    {
        Ok(decided_gateway) => {
            let routing_approach = decided_gateway.routing_approach.to_string();
            let (payment_method, payment_method_type) = payload.instrument().analytics_columns();

            DomainAnalyticsEvent {
                routing_approach: Some(routing_approach.clone()),
                gateway: Some(decided_gateway.decided_gateway.clone()),
                status: Some("success".to_string()),
                rule_name: decided_gateway.priority_logic_tag.clone(),
                details: serialize_details(&DecideGatewaySuccessDetail {
                    request: &payload,
                    response: &decided_gateway,
                    score_context: decided_gateway.gateway_priority_map.as_ref(),
                    selection_reason: DecideGatewaySelectionReason {
                        decided_gateway: &decided_gateway.decided_gateway,
                        routing_approach: &decided_gateway.routing_approach,
                        gateway_before_evaluation: decided_gateway
                            .gateway_before_evaluation
                            .as_deref(),
                        priority_logic_tag: decided_gateway.priority_logic_tag.as_deref(),
                        reset_approach: &decided_gateway.reset_approach,
                    },
                }),
                event_stage: Some("gateway_decided".to_string()),
                payment_method_type,
                payment_method,
                auth_type,
                card_network: payload.card_network(),
                currency: Some(payload.currency()),
                country: payload.country(),
                ..scope.event(FlowType::DecideGatewayDecision)
            }
            .emit_decision();
            // Only where test cycles are allowed: production never pays for the log.
            if volume_commitment::Deps::get().is_some_and(|deps| deps.config.allow_test_cycles) {
                record_test_cycle_decision(&payload, &decided_gateway, &routing_approach);
            }
            Ok(decided_gateway)
        }
        Err(e) => {
            logger::debug!(tag = "DecideGateway", "Error: {:?}", e);
            let routing_approach = requested_routing_approach(
                payload.ranking_algorithm.as_ref(),
                e.routing_approach.as_ref(),
            );
            DomainAnalyticsEvent {
                routing_approach,
                details: serialize_details(&DecideGatewayFailureDetail {
                    request_id: scope.request_id.as_deref().unwrap_or_default(),
                    request: &payload,
                    routing_approach: e.routing_approach.as_ref(),
                    response: &e,
                }),
                event_stage: Some("request_failed".to_string()),
                auth_type,
                ..scope.refused(FlowType::DecideGatewayError, &e)
            }
            .emit();
            Err(e)
        }
    }
}

/// Logs a test-cycle decision to Redis, off the response path.
fn record_test_cycle_decision(
    payload: &DomainDeciderRequestForApiCallV2,
    decided: &DecidedGateway,
    routing_approach: &str,
) {
    // Hedged and pinned payments carry no steer info: they still count, unsteered.
    let info = decided.volume_steer_info.as_ref();
    let merchant_id = payload.merchant_id.clone();
    let steered = routing_approach == STEERED_APPROACH.as_str();
    let decision = test_cycle_log::Decision {
        at_ms: chrono::Utc::now().timestamp_millis(),
        gateway: decided.decided_gateway.clone(),
        amount: payload.payment_info.amount,
        steered,
        sr_head: info.and_then(|i| i.sr_head.clone()),
        reason: info
            .filter(|_| steered)
            .map(|i| i.reason.clone())
            .unwrap_or_default(),
        run_id: info.and_then(|i| i.run_id.clone()),
        blocked: info.map(|i| i.blocked.clone()).unwrap_or_default(),
    };
    tokio::spawn(async move {
        if let Some(deps) = volume_commitment::Deps::get() {
            if deps.state.test_cycle_marked(&merchant_id).await
                && crate::redis::feature::is_feature_enabled(
                    volume_commitment::FEATURE_FLAG.to_string(),
                    merchant_id.clone(),
                    crate::feedback::constants::kvRedis(),
                )
                .await
            {
                test_cycle_log::TestCycleLog::new(&merchant_id)
                    .record_decision(&decision)
                    .await;
            }
        }
    });
}

#[axum::debug_handler]
pub async fn decide_gateway(
    headers: axum::http::HeaderMap,
    request: Result<ScopedJson<DomainDeciderRequestForApiCallV2>, ScopedJsonRejection>,
) -> Result<DecidedGateway, ErrorResponse> {
    let cpu_start = Instant::now();

    let ids = RequestIds::from_headers(&headers);
    let x_request_id = ids
        .request_id
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    // An absent x-request-id is recorded as "unknown".
    let scope = EventScope {
        request_id: Some(x_request_id.clone()),
        ..EventScope::new(ApiFlow::DynamicRouting, AnalyticsRoute::DecideGateway, &ids)
    };
    // Mask values by default and consolidate header diagnostics into one event.
    logger::debug!(
        tag = "DecideGateway",
        headers = ?headers
            .keys()
            .map(|name| (name.as_str(), "**MASKED**"))
            .collect::<std::collections::BTreeMap<_, _>>(),
        "Incoming request headers"
    );
    let (body, parsed) = match request {
        Ok(ScopedJson { payload, body, .. }) => {
            logger::debug!("Body: {:?}", masking::Secret::<_>::new(&body));
            (body, Ok(payload))
        }
        Err(ScopedJsonRejection::Parse { body, error }) => {
            logger::debug!("Body: {:?}", masking::Secret::<_>::new(&body));
            (body, Err(error))
        }
        Err(ScopedJsonRejection::Scope(violation)) => {
            return Err(violation.into());
        }
        Err(ScopedJsonRejection::Read(e)) => {
            let (error_code, error_message) = e.analytics_code_and_message();
            let analytics_stage = e.analytics_stage().to_string();
            let error_response = e.into_error_response();
            scope
                .error(
                    FlowType::DecideGatewayError,
                    error_code,
                    error_message.to_string(),
                )
                .details(serialize_details(&DecideGatewayReadFailureDetail {
                    request_id: &x_request_id,
                    response: &error_response,
                }))
                .stage(analytics_stage)
                .emit();
            return Err(error_response);
        }
    };
    // A parsed body names its merchant and payment, so even its refusal joins that payment's trail.
    let scope = match &parsed {
        Ok(payload) => scope.for_payment(&payload.merchant_id, payload.payment_id()),
        Err(_) => scope,
    };
    let api_decider_request = match parsed {
        Ok(payload) => match payload.check_payment_method() {
            Ok(_) => Ok(payload),
            Err(error) => Err(invalid_payment_method_response(error.to_string())),
        },
        Err(e) => Err(ErrorResponse::request_parse_error(
            "Error parsing request",
            crate::custom_extractors::json_rejection_message(&e),
        )),
    };
    let result = match api_decider_request {
        Ok(payload) => {
            let span = tracing::Span::current();
            if !payload.merchant_id.is_empty() {
                span.record("merchant_id", payload.merchant_id.as_str());
            }
            if !payload.payment_id().is_empty() {
                span.record("payment_id", payload.payment_id());
            }
            run_decider_with_analytics(payload, &scope, cpu_start).await
        }
        Err(error_response) => {
            scope
                .refused(FlowType::DecideGatewayError, &error_response)
                .details(serialize_details(&DecideGatewayParseFailureDetail {
                    request_id: &x_request_id,
                    raw_request: masking::Secret::new(String::from_utf8_lossy(&body).into_owned()),
                    response: &error_response,
                }))
                .stage("request_parse_failed")
                .emit();
            Err(error_response)
        }
    };

    // let connection = state.db.get_conn().await.unwrap();
    // println!("Starting Decision Gateway");
    // let res = crate::redis::feature::isFeatureEnabled("ENABLE_RESET_ON_SR_V3".to_string(), "jungleerummy".to_string(), "".to_string()).await;
    // println!("Decision Gateway expect true: {:?}", res);

    // let res = crate::redis::feature::isFeatureEnabled("ENABLE_RESET_ON_SR_V3".to_string(), "ClassicRummy".to_string(), "".to_string()).await;
    // println!("Decision Gateway expect false: {:?}", res);

    // let res = crate::redis::feature::isFeatureEnabled("ENABLE_RESET_ON_SR_V3".to_string(), "zeptomarketplace".to_string(), "".to_string()).await;
    // println!("Decision Gateway expect false: {:?}", res);

    result
}

// SELECT `merchant_iframe_preferences`.`id`, `merchant_iframe_preferences`.`merchant_id`, `merchant_iframe_preferences`.`dynamic_switching_enabled`, `merchant_iframe_preferences`.`isin_routing_enabled`, `merchant_iframe_preferences`.`issuer_routing_enabled`, `merchant_iframe_preferences`.`txn_failure_gateway_penality`, `merchant_iframe_preferences`.`card_brand_routing_enabled` FROM `merchant_iframe_preferences` WHERE (`merchant_iframe_preferences`.`merchant_id` = ?)

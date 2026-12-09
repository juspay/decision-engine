use crate::custom_extractors::{Json, RequestIds, ScopedJson, ScopedJsonRejection};
// use std::sync::Arc;
//
// use axum::{routing::post, Json};
//
// #[cfg(feature = "limit")]
// use axum::{error_handling::HandleErrorLayer, response::IntoResponse};
//
// use crate::{
//     crypto::{
//         hash_manager::managers::sha::Sha512,
//         keymanager::{self, KeyProvider},
//     },
//     custom_extractors::TenantStateResolver,
//     error::{self, ContainerError, ResultContainerExt},
//     logger,
//     storage::{FingerprintInterface, HashInterface, OpenRouterInterface},
//     tenant::GlobalAppState,
//     utils,
// };

use crate::decider::gatewaydecider::types::ErrorResponse;
use crate::feedback::gateway_scoring_service::{
    check_and_update_gateway_score_, load_scoring_context, OutcomeStamp, ScoreUpdate,
};
use crate::feedback::smart_retry::RetryConnectors;
use crate::feedback::types::{UpdateScoreGsmInfo, UpdateScorePayload, UpdateScoreResponse};
use crate::gsm::{GatewayIdentifier, Gsm};
use once_cell::sync::Lazy;
use serde::Serialize;
use tokio_util::task::TaskTracker;

// Tracks in-flight async score update tasks. Checked during graceful shutdown
// to ensure no feedback writes are dropped when the pod receives SIGTERM.
pub static FEEDBACK_TASK_TRACKER: Lazy<TaskTracker> = Lazy::new(TaskTracker::new);

#[derive(Debug, Serialize)]
struct UpdateGatewayScoreRequestDetail<'a> {
    merchant_id: &'a str,
    gateway: &'a str,
    payment_id: &'a str,
    status: &'a str,
    gateway_reference_id: Option<&'a str>,
    enforce_dynamic_routing_failure: Option<bool>,
    txn_latency: Option<&'a crate::types::txn_details::types::TransactionLatency>,
    error_info: Option<&'a crate::feedback::types::GsmErrorInfo>,
    is_smart_retry: Option<bool>,
}

#[derive(Debug, Serialize)]
struct UpdateGatewayScoreSelectionReason<'a> {
    transaction_status: &'a str,
    stage: &'static str,
}

#[derive(Debug, Serialize)]
struct UpdateGatewayScoreSuccessDetail<'a> {
    /// Top-level, where ClickHouse's materialized view reads it into the outcome's columns.
    #[serde(flatten)]
    stamp: &'a OutcomeStamp,
    request: UpdateGatewayScoreRequestDetail<'a>,
    response: &'a UpdateScoreResponse,
    selection_reason: UpdateGatewayScoreSelectionReason<'a>,
}

#[derive(Debug, Serialize)]
struct UpdateGatewayScoreSkippedDetail<'a> {
    request: UpdateGatewayScoreRequestDetail<'a>,
    selection_reason: UpdateGatewayScoreSelectionReason<'a>,
}

#[derive(Debug, Serialize)]
struct UpdateGatewayScoreFailureDetail<'a> {
    payment_id: &'a str,
    request_id: Option<&'a str>,
    /// The reported transaction status, so the payment's outcome still reaches the A/B
    /// experiment results when the score update itself failed.
    status: &'a str,
}

/// The failure reason the merchant reported, as the outcome event's `error_code` /
/// `error_message` columns. Analytics reads these columns instead of parsing `details`.
/// The issuer's code stands in when the connector sent none.
fn outcome_error_columns(
    error_info: Option<&crate::feedback::types::GsmErrorInfo>,
) -> (Option<String>, Option<String>) {
    let non_empty = |value: Option<&String>| value.filter(|value| !value.is_empty()).cloned();
    match error_info {
        Some(info) => (
            non_empty(info.error_code.as_ref())
                .or_else(|| non_empty(info.issuer_error_code.as_ref())),
            non_empty(info.error_message.as_ref()),
        ),
        None => (None, None),
    }
}

fn request_parse_error_response(error: &axum::extract::rejection::JsonRejection) -> ErrorResponse {
    ErrorResponse {
        status: "400".to_string(),
        error_code: "400".to_string(),
        error_message: "Error parsing request".to_string(),
        priority_logic_tag: None,
        routing_approach: None,
        filter_wise_gateways: None,
        error_info: crate::decider::gatewaydecider::types::UnifiedError {
            code: "INVALID_INPUT".to_string(),
            user_message: "Invalid request params. Please verify your input.".to_string(),
            developer_message: crate::custom_extractors::json_rejection_message(error),
        },
        priority_logic_output: None,
        is_dynamic_mga_enabled: false,
    }
}

#[axum::debug_handler]
pub async fn update_gateway_score(
    headers: axum::http::HeaderMap,
    request: Result<ScopedJson<UpdateScorePayload>, ScopedJsonRejection>,
) -> Result<Json<UpdateScoreResponse>, ErrorResponse> {
    let RequestIds {
        request_id: x_request_id,
        global_request_id,
        trace_id,
    } = RequestIds::from_headers(&headers);

    // Mask values by default and consolidate header diagnostics into one event.
    crate::logger::debug!(
        tag = "UpdateGatewayScore",
        headers = ?headers
            .keys()
            .map(|name| (name.as_str(), "**MASKED**"))
            .collect::<std::collections::BTreeMap<_, _>>(),
        "Incoming request headers"
    );
    let update_score_request = match request {
        Ok(ScopedJson { payload, body, .. }) => {
            crate::logger::debug!(tag = "UpdateGatewayScore", "Body: {:?}", body);
            Ok(payload)
        }
        Err(ScopedJsonRejection::Parse { body, error }) => {
            crate::logger::debug!(tag = "UpdateGatewayScore", "Body: {:?}", body);
            Err(error)
        }
        Err(ScopedJsonRejection::Scope(violation)) => {
            return Err(violation.into());
        }
        Err(ScopedJsonRejection::Read(e)) => {
            let (error_code, error_message) = e.analytics_code_and_message();
            crate::analytics::DomainAnalyticsEvent {
                global_request_id: global_request_id.clone(),
                trace_id: trace_id.clone(),
                details: Some("request body parse failure".to_string()),
                event_stage: Some(e.analytics_stage().to_string()),
                ..crate::analytics::DomainAnalyticsEvent::error(
                    crate::analytics::AnalyticsFlowContext::new(
                        crate::analytics::ApiFlow::DynamicRouting,
                        crate::analytics::FlowType::UpdateGatewayScoreError,
                    ),
                    crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                    error_code,
                    error_message.to_string(),
                )
            }
            .emit();
            return Err(e.into_error_response());
        }
    };

    match update_score_request {
        Ok(payload) => {
            let merchant_id = payload.merchant_id.clone();
            let gateway = payload.gateway.clone();
            let payment_id = payload.payment_id.clone();
            let span = tracing::Span::current();
            if !merchant_id.is_empty() {
                span.record("merchant_id", merchant_id.as_str());
            }
            if !payment_id.is_empty() {
                span.record("payment_id", payment_id.as_str());
            }
            crate::analytics::DomainAnalyticsEvent {
                merchant_id: Some(merchant_id.clone()),
                payment_id: Some(payment_id.clone()),
                request_id: x_request_id.clone(),
                global_request_id: global_request_id.clone(),
                trace_id: trace_id.clone(),
                ..crate::analytics::DomainAnalyticsEvent::request_hit(
                    crate::analytics::AnalyticsFlowContext::new(
                        crate::analytics::ApiFlow::DynamicRouting,
                        crate::analytics::FlowType::UpdateGatewayScoreRequestHit,
                    ),
                    crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                )
            }
            .emit();
            // The payment's scoring context, read once when a step before the response needs it and
            // handed to the score update, so every step works from the same decision.
            let mut context = match payload.attempted_connector {
                Some(_) => Some(load_scoring_context(&merchant_id, &payment_id).await),
                None => None,
            };
            // An update naming its attemptedConnector is only scored for a connector /decide offered.
            let checked = match context.as_ref() {
                Some(read) => crate::feedback::attempted_connector::check(&payload, read),
                None => Ok(()),
            };
            if let Err(refusal) = checked {
                let error_response = refusal.into_error_response(&payload);
                crate::analytics::DomainAnalyticsEvent {
                    merchant_id: Some(merchant_id.clone()),
                    payment_id: Some(payment_id.clone()),
                    gateway: Some(gateway.clone()),
                    request_id: x_request_id.clone(),
                    global_request_id: global_request_id.clone(),
                    trace_id: trace_id.clone(),
                    event_stage: Some("attempted_connector_refused".to_string()),
                    ..crate::analytics::DomainAnalyticsEvent::error(
                        crate::analytics::AnalyticsFlowContext::new(
                            crate::analytics::ApiFlow::DynamicRouting,
                            crate::analytics::FlowType::UpdateGatewayScoreError,
                        ),
                        crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                        error_response.error_code.clone(),
                        error_response.error_message.clone(),
                    )
                }
                .emit();
                return Err(error_response);
            }
            // GSM (pod rules or a Hyperswitch call) is looked up before responding, only with errorInfo.
            let rule = match payload.error_info.as_ref() {
                Some(error_info) => {
                    Gsm::source()
                        .find_rule(payload.gateway.connector_name(), error_info)
                        .await
                }
                None => None,
            };
            // A retryable failure gets the connectors to retry on, so the caller need not ask again.
            let gsm_info = match rule {
                Some(rule) if rule.decision == crate::gsm::GsmDecision::Retry.to_string() => {
                    let read = match context.take() {
                        Some(read) => read,
                        None => load_scoring_context(&merchant_id, &payment_id).await,
                    };
                    let retry_connectors = RetryConnectors::new(&payload).find(&read).await;
                    context = Some(read);
                    Some(UpdateScoreGsmInfo {
                        rule,
                        retry_connectors: Some(retry_connectors),
                    })
                }
                Some(rule) => Some(UpdateScoreGsmInfo {
                    rule,
                    retry_connectors: None,
                }),
                None => None,
            };
            // Marks a response enriched with a GSM rule, like `binEnrichmentFromCardInfo` for card info.
            if gsm_info.is_some() {
                crate::logger::debug!(
                    action = "ruleEnrichmentFromGsm",
                    tag = "ruleEnrichmentFromGsm",
                    "Enriched gsm_info from GSM rule"
                );
            }

            let analytics_gsm_info = gsm_info.clone();
            let response = UpdateScoreResponse {
                message: "Gateway score updated successfully".to_string(),
                merchant_id: merchant_id.clone(),
                gateway: gateway.clone(),
                payment_id: payment_id.clone(),
                gsm_info,
            };

            // Spawn the Redis score update so the caller is not blocked waiting for it.
            // Analytics and outcome metrics are recorded inside the task.
            let spawn_payment_id = payment_id.clone();
            let spawn_merchant_id = merchant_id.clone();
            let handle = FEEDBACK_TASK_TRACKER.spawn(async move {
                let transaction_status = serde_json::to_string(&payload.status)
                    .unwrap_or_else(|_| format!("{:?}", payload.status))
                    .trim_matches('"')
                    .to_string();

                let (outcome_error_code, outcome_error_message) =
                    outcome_error_columns(payload.error_info.as_ref());

                match check_and_update_gateway_score_(payload.clone(), context).await {
                    Ok(outcome) => {
                        // A payment without a scoring context had no score to update.
                        if let ScoreUpdate::Scored(scored) = outcome {
                            let decision = &scored.context;
                            let (payment_method, payment_method_type) =
                                decision.instrument.analytics_columns();
                            crate::analytics::DomainAnalyticsEvent {
                                merchant_id: Some(merchant_id.clone()),
                                gateway: Some(gateway.clone()),
                                status: Some(transaction_status.clone()),
                                // The decision's attributes, so the outcome filters and splits
                                // like the decision it belongs to.
                                payment_method,
                                payment_method_type,
                                card_network: decision.cardSwitchProvider.clone(),
                                currency: decision.currency.as_ref().map(ToString::to_string),
                                country: decision.country.as_ref().map(ToString::to_string),
                                auth_type: decision.authType.clone(),
                                routing_approach: decision.routingApproach.clone(),
                                details: crate::analytics::serialize_details(
                                    &UpdateGatewayScoreSuccessDetail {
                                        stamp: &scored.stamp,
                                        request: UpdateGatewayScoreRequestDetail {
                                            merchant_id: &merchant_id,
                                            gateway: &gateway,
                                            payment_id: &payment_id,
                                            status: &transaction_status,
                                            gateway_reference_id: payload
                                                .gateway_reference_id
                                                .as_deref(),
                                            enforce_dynamic_routing_failure: payload
                                                .enforce_dynamic_routing_failure,
                                            txn_latency: payload.txn_latency.as_ref(),
                                            error_info: payload.error_info.as_ref(),
                                            is_smart_retry: payload.is_smart_retry,
                                        },
                                        response: &UpdateScoreResponse {
                                            message: "Gateway score updated successfully"
                                                .to_string(),
                                            merchant_id: merchant_id.clone(),
                                            gateway: gateway.clone(),
                                            payment_id: payment_id.clone(),
                                            gsm_info: analytics_gsm_info.clone(),
                                        },
                                        selection_reason: UpdateGatewayScoreSelectionReason {
                                            transaction_status: &transaction_status,
                                            stage: "gateway score updated",
                                        },
                                    },
                                ),
                                payment_id: Some(payment_id.clone()),
                                request_id: x_request_id.clone(),
                                global_request_id: global_request_id.clone(),
                                trace_id: trace_id.clone(),
                                event_stage: Some("score_updated".to_string()),
                                error_code: outcome_error_code.clone(),
                                error_message: outcome_error_message.clone(),
                                ..crate::analytics::DomainAnalyticsEvent::new(
                                    crate::analytics::AnalyticsFlowContext::new(
                                        crate::analytics::ApiFlow::DynamicRouting,
                                        crate::analytics::FlowType::UpdateGatewayScoreUpdate,
                                    ),
                                    crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                                )
                            }
                            .emit();
                        } else {
                            crate::analytics::DomainAnalyticsEvent {
                                merchant_id: Some(merchant_id.clone()),
                                gateway: Some(gateway.clone()),
                                status: Some(transaction_status.clone()),
                                details: crate::analytics::serialize_details(
                                    &UpdateGatewayScoreSkippedDetail {
                                        request: UpdateGatewayScoreRequestDetail {
                                            merchant_id: &merchant_id,
                                            gateway: &gateway,
                                            payment_id: &payment_id,
                                            status: &transaction_status,
                                            gateway_reference_id: payload
                                                .gateway_reference_id
                                                .as_deref(),
                                            enforce_dynamic_routing_failure: payload
                                                .enforce_dynamic_routing_failure,
                                            txn_latency: payload.txn_latency.as_ref(),
                                            error_info: payload.error_info.as_ref(),
                                            is_smart_retry: payload.is_smart_retry,
                                        },
                                        selection_reason: UpdateGatewayScoreSelectionReason {
                                            transaction_status: &transaction_status,
                                            stage: "no scoring context, nothing to update",
                                        },
                                    },
                                ),
                                payment_id: Some(payment_id.clone()),
                                request_id: x_request_id.clone(),
                                global_request_id: global_request_id.clone(),
                                trace_id: trace_id.clone(),
                                event_stage: Some("score_skipped".to_string()),
                                error_code: outcome_error_code.clone(),
                                error_message: outcome_error_message.clone(),
                                ..crate::analytics::DomainAnalyticsEvent::new(
                                    crate::analytics::AnalyticsFlowContext::new(
                                        crate::analytics::ApiFlow::DynamicRouting,
                                        crate::analytics::FlowType::UpdateGatewayScoreSkipped,
                                    ),
                                    crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                                )
                            }
                            .emit();
                        }
                    }
                    Err(e) => {
                        crate::analytics::DomainAnalyticsEvent {
                            merchant_id: Some(merchant_id.clone()),
                            payment_id: Some(payment_id.clone()),
                            request_id: x_request_id,
                            global_request_id,
                            trace_id,
                            gateway: Some(gateway.clone()),
                            details: crate::analytics::serialize_details(
                                &UpdateGatewayScoreFailureDetail {
                                    payment_id: &payment_id,
                                    request_id: None,
                                    status: &transaction_status,
                                },
                            ),
                            event_stage: Some("score_update_failed".to_string()),
                            ..crate::analytics::DomainAnalyticsEvent::error(
                                crate::analytics::AnalyticsFlowContext::new(
                                    crate::analytics::ApiFlow::DynamicRouting,
                                    crate::analytics::FlowType::UpdateGatewayScoreError,
                                ),
                                crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                                e.error_code.clone(),
                                e.error_message.clone(),
                            )
                        }
                        .emit();
                        crate::logger::error!(
                            merchant_id = %merchant_id,
                            gateway = %gateway,
                            payment_id = %payment_id,
                            error = ?e,
                            "Async gateway score update failed"
                        );
                    }
                }
            });

            // Log if the spawned task panicked — otherwise panics are silently swallowed.
            tokio::spawn(async move {
                if let Err(e) = handle.await {
                    if e.is_panic() {
                        crate::logger::error!(
                            merchant_id = %spawn_merchant_id,
                            payment_id = %spawn_payment_id,
                            "Async gateway score update task panicked"
                        );
                    }
                }
            });

            Ok(Json(response))
        }
        Err(e) => {
            let error_response = request_parse_error_response(&e);
            crate::analytics::DomainAnalyticsEvent {
                global_request_id,
                trace_id,
                details: Some("request body parse failure".to_string()),
                event_stage: Some("request_parse_failed".to_string()),
                ..crate::analytics::DomainAnalyticsEvent::error(
                    crate::analytics::AnalyticsFlowContext::new(
                        crate::analytics::ApiFlow::DynamicRouting,
                        crate::analytics::FlowType::UpdateGatewayScoreError,
                    ),
                    crate::analytics::AnalyticsRoute::UpdateGatewayScore,
                    "400".to_string(),
                    "Error parsing request".to_string(),
                )
            }
            .emit();
            Err(error_response)
        }
    }
}

#[cfg(test)]
mod outcome_error_column_tests {
    use super::outcome_error_columns;
    use crate::feedback::types::GsmErrorInfo;

    fn info(code: Option<&str>, issuer: Option<&str>, message: Option<&str>) -> GsmErrorInfo {
        GsmErrorInfo {
            flow: String::new(),
            sub_flow: String::new(),
            error_code: code.map(str::to_string),
            error_message: message.map(str::to_string),
            issuer_error_code: issuer.map(str::to_string),
            card_network: None,
        }
    }

    #[test]
    fn the_connector_code_and_message_fill_the_columns() {
        let columns =
            outcome_error_columns(Some(&info(Some("05"), Some("14"), Some("Do not honor"))));
        assert_eq!(
            columns,
            (Some("05".to_string()), Some("Do not honor".to_string()))
        );
    }

    #[test]
    fn the_issuer_code_stands_in_and_empty_values_stay_null() {
        let columns = outcome_error_columns(Some(&info(Some(""), Some("14"), Some(""))));
        assert_eq!(columns, (Some("14".to_string()), None));
        assert_eq!(outcome_error_columns(None), (None, None));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use crate::custom_extractors::{ScopedJson, ScopedJsonRejection};
    use crate::feedback::types::UpdateScorePayload;
    use axum::{body::Body, extract::FromRequest, http::Request};

    // A body that does not parse is answered with the field that failed, never the value sent.
    #[tokio::test]
    async fn a_parse_failure_names_the_field_not_the_value() {
        let body = r#"{"merchantId":"m","gateway":"adyen","gatewayReferenceId":null,
            "status":"SUCCESS","paymentId":"p"}"#;
        let request = Request::builder().body(Body::from(body)).unwrap();
        let error = match ScopedJson::<UpdateScorePayload>::from_request(request, &()).await {
            Err(ScopedJsonRejection::Parse { error, .. }) => error,
            other => panic!("expected a parse failure, got {other:?}"),
        };
        let developer_message = super::request_parse_error_response(&error)
            .error_info
            .developer_message;
        assert_eq!(developer_message, "Invalid value for field `status`");
    }
}

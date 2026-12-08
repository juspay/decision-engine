use crate::analytics::payload::{masked_payload, omitted_payload};
use crate::custom_extractors::{RequestIds, ScopedJson, ScopedJsonRejection};
use crate::decider::gatewaydecider::types::{ErrorResponse, UnifiedError};
use crate::feedback::gateway_scoring_service::{
    check_and_update_gateway_score, invalid_request_error,
};
use crate::redis::feature::{
    check_redis_comp_merchant_flag, is_feature_enabled, RedisCompressionConfig,
    RedisCompressionConfigCombined,
};
use crate::routes::incoming_api_log::{CpuClock, IncomingApiLog};
use crate::types::card::txn_card_info::{convert_safe_to_txn_card_info, SafeTxnCardInfo};
use crate::types::txn_details::types::{
    convert_safe_txn_detail_to_txn_detail, SafeTxnDetail, TransactionLatency,
};
use cpu_time::ProcessTime;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Serialize, Deserialize, PartialEq, Clone, crate::auth::MerchantScoped)]
pub struct UpdateScoreRequest {
    #[merchant]
    txn_detail: SafeTxnDetail,
    txn_card_info: SafeTxnCardInfo,
    log_message: String,
    enforce_dynaic_routing_failure: Option<bool>,
    gateway_reference_id: Option<String>,
    txn_latency: Option<TransactionLatency>,
}

#[derive(Debug, Serialize)]
struct UpdateScoreReadFailureDetail<'a> {
    request_id: &'a str,
    query_params: &'a str,
}

#[derive(Debug, Serialize)]
struct UpdateScoreValidationFailureDetail<'a> {
    request_id: &'a str,
    reason: &'static str,
}

#[axum::debug_handler]
pub async fn update_score(
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
    request: Result<ScopedJson<UpdateScoreRequest>, ScopedJsonRejection>,
) -> Result<&'static str, ErrorResponse> {
    let ids = RequestIds::from_headers(&headers);
    let x_request_id = ids.request_id.as_deref().unwrap_or("unknown");
    let global_request_id = ids.global_request_id.clone();
    let trace_id = ids.trace_id.clone();
    let log = IncomingApiLog::start(
        &uri,
        &headers,
        x_request_id,
        CpuClock::Process(ProcessTime::now()),
    );
    tracing::Span::current().record("is_audit_trail_log", "true");
    let update_score_request = match request {
        Ok(ScopedJson { payload, .. }) => Ok(payload),
        Err(ScopedJsonRejection::Parse { error, .. }) => Err(error),
        Err(ScopedJsonRejection::Scope(violation)) => {
            return Err(violation.into());
        }
        Err(ScopedJsonRejection::Read(e)) => {
            let analytics_stage = e.analytics_stage().to_string();
            let error_response = e.into_error_response();

            crate::analytics::DomainAnalyticsEvent {
                global_request_id: global_request_id.clone(),
                trace_id: trace_id.clone(),
                details: crate::analytics::serialize_details(&UpdateScoreReadFailureDetail {
                    request_id: x_request_id,
                    query_params: log.query_params(),
                }),
                event_stage: Some(analytics_stage),
                ..crate::analytics::DomainAnalyticsEvent::error(
                    crate::analytics::AnalyticsFlowContext::new(
                        crate::analytics::ApiFlow::DynamicRouting,
                        crate::analytics::FlowType::UpdateScoreLegacyError,
                    ),
                    crate::analytics::AnalyticsRoute::UpdateScore,
                    error_response.error_code.clone(),
                    error_response.error_message.clone(),
                )
            }
            .emit();

            log.error(
                omitted_payload().to_string(),
                &error_response,
                None,
                "Error occurred while parsing request",
            );

            return Err(error_response);
        }
    };

    match update_score_request {
        Ok(payload) => {
            let merchant_id = payload.txn_detail.merchantId.clone();
            let merchant_id_txt = crate::types::merchant::id::merchant_id_to_text(merchant_id);
            tracing::Span::current().record("merchant_id", merchant_id_txt.clone());
            if payload.txn_detail.gateway.is_none() {
                let error_response = ErrorResponse::new(
                    "400",
                    "400",
                    "Gateway is empty",
                    UnifiedError::new(
                        "GATEWAY_NOT_FOUND",
                        "Request params does not have gateway, please provide the gateway to update score.",
                        "Gateway field is empty. Not able to update score.",
                    ),
                );

                crate::analytics::DomainAnalyticsEvent {
                    merchant_id: Some(merchant_id_txt.clone()),
                    global_request_id: global_request_id.clone(),
                    trace_id: trace_id.clone(),
                    details: crate::analytics::serialize_details(
                        &UpdateScoreValidationFailureDetail {
                            request_id: x_request_id,
                            reason: "gateway_missing",
                        },
                    ),
                    event_stage: Some("validation_failed".to_string()),
                    ..crate::analytics::DomainAnalyticsEvent::error(
                        crate::analytics::AnalyticsFlowContext::new(
                            crate::analytics::ApiFlow::DynamicRouting,
                            crate::analytics::FlowType::UpdateScoreLegacyError,
                        ),
                        crate::analytics::AnalyticsRoute::UpdateScore,
                        error_response.error_code.clone(),
                        error_response.error_message.clone(),
                    )
                }
                .emit();

                log.error(
                    masked_payload(&payload).to_string(),
                    &error_response,
                    None,
                    "Gateway field is empty",
                );

                return Err(error_response);
            }

            // Process the request
            let txn_detail = match convert_safe_txn_detail_to_txn_detail(payload.txn_detail.clone())
            {
                Ok(detail) => detail,
                Err(e) => {
                    return Err(invalid_request_error("transaction details", &e));
                }
            };
            let txn_card_info = match convert_safe_to_txn_card_info(payload.txn_card_info.clone()) {
                Ok(card_info) => card_info,
                Err(e) => {
                    return Err(invalid_request_error("transaction Card Info", &e));
                }
            };

            let log_message = payload.log_message.clone();
            let enforce_failure = payload.enforce_dynaic_routing_failure.unwrap_or(false);
            let gateway_reference_id = payload.gateway_reference_id.clone();
            let txn_latency = payload.txn_latency.clone();

            let _ = jemalloc_ctl::epoch::advance();
            let allocated_before = jemalloc_ctl::stats::allocated::read().unwrap_or(0);

            let redis_comp_config: Option<HashMap<String, RedisCompressionConfig>> =
                check_redis_comp_merchant_flag(merchant_id_txt.clone()).await;

            let redis_comp_enabled_de = is_feature_enabled(
                "REDIS_COMPRESSION_ENABLED_MERCHANT_DE".to_string(),
                merchant_id_txt.clone(),
                "kv_redis".to_string(),
            )
            .await;

            let redis_comp_config_final = Some(RedisCompressionConfigCombined {
                redisCompressionConfig: redis_comp_config,
                isRedisCompEnabled: redis_comp_enabled_de,
            });

            check_and_update_gateway_score(
                txn_detail,
                txn_card_info,
                log_message.as_str(),
                enforce_failure,
                gateway_reference_id,
                txn_latency,
                crate::analytics::AnalyticsRoute::UpdateScore,
                crate::analytics::AnalyticsFlowContext::new(
                    crate::analytics::ApiFlow::DynamicRouting,
                    crate::analytics::FlowType::UpdateScoreLegacyScoreSnapshot,
                ),
                redis_comp_config_final,
                None,
                None,
            )
            .await;

            let _ = jemalloc_ctl::epoch::advance();
            let allocated_after = jemalloc_ctl::stats::allocated::read().unwrap_or(0);
            let bytes_allocated = allocated_after.saturating_sub(allocated_before);

            log.success(
                masked_payload(&payload).to_string(),
                None,
                bytes_allocated,
                "Successfully updated score",
            );

            Ok("Success")
        }
        Err(e) => {
            let error_response = ErrorResponse::request_parse_error(
                "Error parsing request",
                crate::custom_extractors::json_rejection_message(&e),
            );
            log.error(
                omitted_payload().to_string(),
                &error_response,
                None,
                "Error occurred while parsing request payload",
            );

            Err(error_response)
        }
    }
}

// These requests name no payment.
crate::impl_api_event_payload!(UpdateScoreRequest);

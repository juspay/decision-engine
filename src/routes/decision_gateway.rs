use crate::custom_extractors::{Json, RequestIds, ScopedJson, ScopedJsonRejection};
use std::time::Instant;

use crate::analytics::payload::masked_payload;
use crate::decider::gatewaydecider::{
    flows::decider_full_payload_hs_function,
    types::{DecidedGateway, DomainDeciderRequest, ErrorResponse},
};
use crate::redis::feature::{
    check_redis_comp_merchant_flag, is_feature_enabled, RedisCompressionConfig,
    RedisCompressionConfigCombined,
};
use crate::routes::incoming_api_log::{CpuClock, IncomingApiLog};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

impl IntoResponse for DecidedGatewayResponse {
    fn into_response(self) -> axum::http::Response<axum::body::Body> {
        Json(self).into_response()
    }
}

impl IntoResponse for ErrorResponse {
    fn into_response(self) -> axum::http::Response<axum::body::Body> {
        crate::logger::error!(
            error_message = %self.error_message,
            error_code = %self.error_code,
            error_info = %serde_json::json!({
                "code": self.error_info.code,
                "user_message": self.error_info.user_message,
                "developer_message": self.error_info.developer_message,
            }),
            "Routing request failed"
        );
        // `status` is the HTTP code when it is a 4xx or 503 (scores unavailable); otherwise 400.
        let status = StatusCode::from_bytes(self.status.as_bytes())
            .ok()
            .filter(|status| status.is_client_error() || *status == StatusCode::SERVICE_UNAVAILABLE)
            .unwrap_or(StatusCode::BAD_REQUEST);
        (status, Json(self)).into_response()
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct DecidedGatewayResponse {
    pub decided_gateway: DecidedGateway,
    pub filter_list: Vec<(String, Vec<String>)>,
    pub latency: Option<u64>,
}

#[axum::debug_handler]
pub async fn decision_gateway(
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
    request: Result<ScopedJson<DomainDeciderRequest>, ScopedJsonRejection>,
) -> Result<DecidedGatewayResponse, ErrorResponse>
where
    DecidedGatewayResponse: IntoResponse,
    ErrorResponse: IntoResponse,
{
    let ids = RequestIds::from_headers(&headers);
    let x_request_id = ids.request_id.as_deref().unwrap_or("unknown");
    let log = IncomingApiLog::start(&uri, &headers, x_request_id, CpuClock::Wall(Instant::now()));

    let (body, api_decider_request) = match request {
        Ok(ScopedJson { payload, body, .. }) => (body, Ok(payload)),
        Err(ScopedJsonRejection::Parse { body, error }) => (body, Err(error)),
        Err(ScopedJsonRejection::Scope(violation)) => {
            return Err(violation.into());
        }
        Err(ScopedJsonRejection::Read(e)) => {
            let error_response = e.into_error_response();
            log.error(
                String::new(),
                &error_response,
                None,
                "Error occurred while parsing request body",
            );

            return Err(error_response);
        }
    };

    match api_decider_request {
        Ok(payload) => {
            let merchant_id = payload.orderReference.merchantId.clone();
            let merchant_id_string =
                crate::types::merchant::id::merchant_id_to_text(merchant_id.clone());

            let redis_comp_config: Option<HashMap<String, RedisCompressionConfig>> =
                check_redis_comp_merchant_flag(merchant_id_string.clone()).await;

            let redis_comp_enabled_de = is_feature_enabled(
                "REDIS_COMPRESSION_ENABLED_MERCHANT_DE".to_string(),
                merchant_id_string.clone(),
                "kv_redis".to_string(),
            )
            .await;

            let redis_comp_config_final = Some(RedisCompressionConfigCombined {
                redisCompressionConfig: redis_comp_config,
                isRedisCompEnabled: redis_comp_enabled_de,
            });

            let merchant_id_txt = crate::types::merchant::id::merchant_id_to_text(merchant_id);
            tracing::Span::current().record("merchant_id", merchant_id_txt.clone());
            let _ = jemalloc_ctl::epoch::advance();
            let allocated_before = jemalloc_ctl::stats::allocated::read().unwrap_or(0);

            // Boxed so the handler's future holds a pointer, not the decider's whole state.
            let result = Box::pin(decider_full_payload_hs_function(
                payload.clone(),
                redis_comp_config_final,
            ))
            .await;

            let _ = jemalloc_ctl::epoch::advance();
            let allocated_after = jemalloc_ctl::stats::allocated::read().unwrap_or(0);
            let bytes_allocated = allocated_after.saturating_sub(allocated_before);

            let final_result = match result {
                Ok((decided_gateway, filter_list)) => {
                    let response = DecidedGatewayResponse {
                        decided_gateway,
                        filter_list,
                        latency: Some(log.cpu_ms()),
                    };
                    log.success(
                        masked_payload(&payload).to_string(),
                        Some(masked_payload(&response).to_string()),
                        bytes_allocated,
                        "Successfully processed request",
                    );

                    Ok(response)
                }
                Err(e) => {
                    log.error(
                        format!("{:?}", masking::Secret::<_>::new(&body)),
                        &e,
                        Some(bytes_allocated),
                        "Error occurred while processing decider function",
                    );

                    Err(e)
                }
            };

            final_result
        }
        Err(e) => {
            let error_response = ErrorResponse::request_parse_error(
                "Error parsing request payload",
                crate::custom_extractors::json_rejection_message(&e),
            );
            log.error(
                format!("{:?}", masking::Secret::<_>::new(&body)),
                &error_response,
                None,
                "Error occurred while parsing request payload",
            );

            Err(error_response)
        }
    }
}

// SELECT `merchant_iframe_preferences`.`id`, `merchant_iframe_preferences`.`merchant_id`, `merchant_iframe_preferences`.`dynamic_switching_enabled`, `merchant_iframe_preferences`.`isin_routing_enabled`, `merchant_iframe_preferences`.`issuer_routing_enabled`, `merchant_iframe_preferences`.`txn_failure_gateway_penality`, `merchant_iframe_preferences`.`card_brand_routing_enabled` FROM `merchant_iframe_preferences` WHERE (`merchant_iframe_preferences`.`merchant_id` = ?)

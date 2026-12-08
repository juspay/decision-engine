use std::sync::OnceLock;
use std::time::Duration;

use masking::PeekInterface;
use once_cell::sync::Lazy;
use serde::Deserialize;

use crate::app::get_tenant_app_state;
use crate::config::HyperswitchServiceConfig;
use crate::logger;
use crate::redis::mem_cache::TypedCache;
use crate::types::card::card_info::CardInfo;
use crate::types::card::card_type::to_card_type;
use crate::types::card::isin::to_isin;

/// Subset of the Hyperswitch `GET /api/cards/{bin}` response (upstream `CardInfoResponse`)
/// that we consume for BIN enrichment.
#[derive(Debug, Deserialize)]
struct CardInfoResponse {
    #[serde(rename = "card_iin")]
    card_bin: String,
    /// Card network / switch provider, e.g. "Mastercard".
    #[serde(default)]
    card_network: Option<String>,
    /// Funding type, e.g. "DEBIT" / "CREDIT".
    #[serde(default)]
    card_type: Option<String>,
    /// Card sub-type / product, e.g. "DEBIT STANDARD".
    #[serde(default)]
    card_sub_type: Option<String>,
    /// Card segment, e.g. "Consumer" / "Commercial".
    #[serde(default)]
    card_segment_type: Option<String>,
    /// ISO alpha-2 issuing country code, e.g. "CN".
    #[serde(default)]
    country_code: Option<String>,
    /// Numeric ISO country code, e.g. "528".
    #[serde(default)]
    numeric_country_code: Option<String>,
}

pub(crate) const HYPERSWITCH_OUTGOING_CALL_TAG: &str = "HYPERSWITCH_OUTGOING_CALL";
const HYPERSWITCH_SERVICE: &str = "hyperswitch";
pub(crate) const CARD_INFO_API: &str = "card_info";
pub(crate) const GSM_LOOKUP_API: &str = "gsm_lookup";

/// The HTTP client for Hyperswitch lookups, shared by the cards-info and GSM lookups.
pub(crate) fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Some(Duration::from_secs(30)))
            .build()
            .expect("failed to build card-info reqwest client")
    })
}

const RESPONSE_BODY_SNIPPET_MAX_BYTES: usize = 2048;

/// Card info per tenant and BIN, as the cards API answered it: `None` for a BIN it does not know.
/// A BIN's card info does not change between payments, so a payment for a BIN seen within the
/// last hour is enriched without a call to Hyperswitch.
static CARD_INFO_CACHE: Lazy<TypedCache<Option<CardInfo>>> =
    Lazy::new(|| TypedCache::new(60 * 60 * 1000, 50_000));

/// The cards API's answer for a BIN.
enum CardInfoLookup {
    /// The API answered: the BIN's card info, or `None` for a BIN it does not know (404).
    Answered(Option<CardInfo>),
    /// No answer: a request error, a timeout, an error status or an unreadable body.
    Unavailable,
}

pub(crate) async fn read_body_snippet(mut response: reqwest::Response) -> Option<String> {
    let mut buf: Vec<u8> = Vec::new();
    while buf.len() < RESPONSE_BODY_SNIPPET_MAX_BYTES {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                let remaining = RESPONSE_BODY_SNIPPET_MAX_BYTES - buf.len();
                buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            }
            Ok(None) | Err(_) => break,
        }
    }
    if buf.is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(&buf).into_owned())
    }
}

/// The upstream's `x-request-id` response header, for correlating a failure with the
/// upstream service's own logs. The decision engine's request id is already on the log line via
/// the request span (see `utils::record_fields_from_header`), so a WARN carries both.
pub(crate) fn upstream_request_id(headers: &reqwest::header::HeaderMap) -> String {
    headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

const ERROR_MESSAGE_LABEL_MAX_CHARS: usize = 120;

pub(crate) fn upstream_error(body: Option<&str>) -> (String, String) {
    let parsed = body.and_then(|body| serde_json::from_str::<serde_json::Value>(body).ok());
    let field = |pointer: &str| {
        parsed
            .as_ref()
            .and_then(|value| value.pointer(pointer))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    (field("/error/code"), field("/error/message"))
}

fn sanitize_error_message(message: &str) -> String {
    let message = message
        .split_once(" at line ")
        .map(|(head, _)| head)
        .unwrap_or(message);
    message
        .chars()
        .take(ERROR_MESSAGE_LABEL_MAX_CHARS)
        .collect()
}

/// Counts one failed Hyperswitch call in `outgoing_call_failures_total`. `error_message` is cut
/// to a bounded label (serde position suffix dropped, 120 chars) to keep cardinality in check.
pub(crate) fn record_hyperswitch_call_failure(
    api: &str,
    error_code: &str,
    upstream_code: &str,
    error_message: &str,
) {
    crate::metrics::OUTGOING_CALL_FAILURE_COUNTER
        .with_label_values(&[
            HYPERSWITCH_SERVICE,
            api,
            error_code,
            upstream_code,
            sanitize_error_message(error_message).as_str(),
        ])
        .inc();
}

/// Normalizes a raw card BIN for the cards API, which supports IIN lookups from 6 up to 8
fn normalize_bin(bin: &str) -> String {
    let digits: String = bin.chars().filter(char::is_ascii_digit).collect();
    if digits.len() > 8 {
        digits[..8].to_string()
    } else {
        digits
    }
}

/// Fetches card metadata for a BIN from the Hyperswitch cards API and maps it into the decision-engine [`CardInfo`].
pub async fn get_card_info_by_bin(card_bin: Option<String>) -> Option<CardInfo> {
    logger::debug!(
        tag = HYPERSWITCH_OUTGOING_CALL_TAG,
        api = CARD_INFO_API,
        "get_card_info_by_bin (cards API) cardBin: {:?}",
        card_bin
    );

    let raw_bin = card_bin
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty())?;
    let bin = normalize_bin(&raw_bin);
    if bin.len() < 6 {
        logger::warn!(
            tag = HYPERSWITCH_OUTGOING_CALL_TAG,
            api = CARD_INFO_API,
            "card BIN {:?} too short after normalization; skipping lookup",
            raw_bin
        );
        return None;
    }

    let app_state = get_tenant_app_state().await;
    let cfg = &app_state.config.hyperswitch_service;
    if cfg.api_key.peek().is_empty() {
        logger::warn!(
            tag = HYPERSWITCH_OUTGOING_CALL_TAG,
            api = CARD_INFO_API,
            "hyperswitch_service.api_key not configured; skipping BIN enrichment"
        );
        return None;
    }

    let cache_key = format!("{}:{}", cfg.tenant_id, bin);
    if let Some(card_info) = CARD_INFO_CACHE.get(&cache_key) {
        return card_info;
    }
    match fetch_card_info(cfg, &bin).await {
        CardInfoLookup::Answered(card_info) => {
            CARD_INFO_CACHE.store(cache_key, card_info.clone());
            card_info
        }
        CardInfoLookup::Unavailable => None,
    }
}

async fn fetch_card_info(cfg: &HyperswitchServiceConfig, bin: &str) -> CardInfoLookup {
    let cards_url = cfg.cards_url();
    let endpoint = cards_url.as_str();
    let url = format!("{}/{}", endpoint, bin);
    let fut = client()
        .get(&url)
        .header("api-key", cfg.api_key.peek().as_str())
        .header("x-tenant-id", cfg.tenant_id.as_str())
        .send();

    let response = match tokio::time::timeout(Duration::from_millis(cfg.timeout_ms), fut).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            // without_url: reqwest embeds the full URL (and thus the BIN) in messages.
            let error_message = e.without_url().to_string();
            logger::warn!(
                tag = HYPERSWITCH_OUTGOING_CALL_TAG,
                api = CARD_INFO_API,
                endpoint,
                error = %error_message,
                "request error for bin {}",
                bin,
            );
            record_hyperswitch_call_failure(CARD_INFO_API, "REQUEST_ERROR", "", &error_message);
            return CardInfoLookup::Unavailable;
        }
        Err(_) => {
            logger::warn!(
                tag = HYPERSWITCH_OUTGOING_CALL_TAG,
                api = CARD_INFO_API,
                endpoint,
                "timeout after {}ms for bin {}",
                cfg.timeout_ms,
                bin
            );
            record_hyperswitch_call_failure(
                CARD_INFO_API,
                "TIMEOUT",
                "",
                &format!("no response within {}ms", cfg.timeout_ms),
            );
            return CardInfoLookup::Unavailable;
        }
    };

    let status = response.status();
    let upstream_request_id = upstream_request_id(response.headers());

    if !status.is_success() {
        let body_snippet = read_body_snippet(response).await;
        let (upstream_code, upstream_message) = upstream_error(body_snippet.as_deref());
        logger::warn!(
            tag = HYPERSWITCH_OUTGOING_CALL_TAG,
            api = CARD_INFO_API,
            endpoint,
            upstream_request_id,
            upstream_code,
            upstream_message,
            upstream_response_body = body_snippet.as_deref().unwrap_or(""),
            "non-2xx for bin {}: {}",
            bin,
            status,
        );
        record_hyperswitch_call_failure(
            CARD_INFO_API,
            &status.as_u16().to_string(),
            &upstream_code,
            &upstream_message,
        );
        return if status == reqwest::StatusCode::NOT_FOUND {
            CardInfoLookup::Answered(None)
        } else {
            CardInfoLookup::Unavailable
        };
    }

    match response.json::<CardInfoResponse>().await {
        // An unparsable card_bin is an upstream fault, not an unknown BIN: retry it next time.
        Ok(body) => map_response_to_card_info(body).map_or(CardInfoLookup::Unavailable, |info| {
            CardInfoLookup::Answered(Some(info))
        }),
        Err(e) => {
            let error_message = e.without_url().to_string();
            logger::warn!(
                tag = HYPERSWITCH_OUTGOING_CALL_TAG,
                api = CARD_INFO_API,
                endpoint,
                upstream_request_id,
                error = %error_message,
                "parse error for bin {}",
                bin,
            );
            record_hyperswitch_call_failure(CARD_INFO_API, "PARSE_ERROR", "", &error_message);
            CardInfoLookup::Unavailable
        }
    }
}

fn map_response_to_card_info(res: CardInfoResponse) -> Option<CardInfo> {
    let card_isin = match to_isin(res.card_bin.clone()) {
        Ok(isin) => isin,
        Err(_) => {
            logger::warn!(
                tag = HYPERSWITCH_OUTGOING_CALL_TAG,
                api = CARD_INFO_API,
                "unparsable card_bin {:?} from cards API",
                res.card_bin
            );
            return None;
        }
    };

    // Soft-fail to None on an unrecognized card_type rather than dropping the whole enrichment.
    let card_type = res
        .card_type
        .as_deref()
        .and_then(|ct| to_card_type(ct).ok());

    let card_issuer_country = res.country_code;

    Some(CardInfo {
        card_isin,
        card_switch_provider: res.card_network.unwrap_or_default(),
        card_type,
        card_sub_type: res.card_sub_type,
        card_sub_type_category: res.card_segment_type,
        card_issuer_country,
        country_code: res.numeric_country_code,
        extended_card_type: None,
    })
}

// Automatically converted from Haskell to Rust
// Generated on 2025-03-23 11:38:31

use crate::app::get_tenant_app_state;
use crate::error::StorageError;
use crate::feedback::types::{
    InternalMetadata, InternalTrackingInfo, MandateTxnInfo, MandateTxnType, UpdateScorePayload,
};
use crate::types::money::internal::Money;
use crate::types::order as ETO;
use crate::types::transaction::id as ETId;
use fred::prelude::{KeysInterface, ListInterface};
use masking::{PeekInterface, Secret};
// use sequelize::{ModelMeta, OrderBy, Set, Where};
use crate::decider::gatewaydecider::types::{
    DetailedGatewayScoringType, GatewayReferenceIdMap, GatewayScoringData,
    GatewayScoringTypeLogData, RoutingFlowType, ScoreKeyType,
};
use crate::decider::gatewaydecider::utils::get_unified_key;
use crate::logger;
use crate::redis::feature::{RedisCompressionConfigCombined, RedisDataStruct};
use crate::types::card as ETCa;
use crate::types::merchant as ETM;
use crate::types::money::internal as ETMo;
use crate::types::txn_details::types::{self as ETTD, TxnDetail, TxnObjectType};
use crate::utils as EU;
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Iso8601;
use time::PrimitiveDateTime;
// Converted data types
// Original Haskell data type: GatewayScoringType
#[derive(Debug, Serialize, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GatewayScoringType {
    Penalise,
    PenaliseSrv3,
    Reward,
}

// Original Haskell data type: JuspayBankCode
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct JuspayBankCode {
    #[serde(rename = "juspayBankCode")]
    pub juspayBankCode: String,
}

// Converted functions
// Original Haskell function: convertMerchantGwAccountIdFlip
pub fn convertMerchantGwAccountIdFlip(x: i32) -> ETM::merchant_gateway_account::MerchantGwAccId {
    ETM::merchant_gateway_account::MerchantGwAccId {
        merchantGwAccId: x as i64,
    }
}

// Original Haskell function: amountConvertToMoney
pub fn amountConvertToMoney(money: Option<f64>) -> Option<Money> {
    money.map(Money::from_double)
}

// Original Haskell function: convertSuccessResponseIdFlip
pub fn convertSuccessResponseIdFlip(x: i32) -> ETTD::SuccessResponseId {
    ETTD::SuccessResponseId(x as i64)
}

pub fn get_txn_detail_from_api_payload(
    api_payload: UpdateScorePayload,
    gateway_scoring_data: GatewayScoringData,
) -> Result<ETTD::TxnDetail, crate::error::ApiError> {
    let txn_detail = ETTD::TxnDetail {
        id: ETTD::to_txn_detail_id(1),
        dateCreated: gateway_scoring_data.dateCreated,
        orderId: ETO::id::to_order_id(api_payload.payment_id.clone()),
        status: api_payload.status.clone(),
        txnId: ETId::to_transaction_id(api_payload.payment_id.clone()),
        txnType: Some("NOT_DEFINED".to_string()),
        addToLocker: Some(false),
        merchantId: ETM::id::to_merchant_id(api_payload.merchant_id.clone()),
        gateway: Some(api_payload.gateway),
        expressCheckout: Some(false),
        isEmi: Some(false),
        emiBank: None,
        emiTenure: None,
        txnUuid: api_payload.payment_id.clone(),
        merchantGatewayAccountId: None,
        txnAmount: Some(ETMo::Money::from_double(0.0)),
        txnObjectType: Some(
            ETTD::TxnObjectType::from_text(gateway_scoring_data.orderType.clone())
                .unwrap_or(ETTD::TxnObjectType::OrderPayment),
        ),
        sourceObject: Some(
            gateway_scoring_data
                .instrument
                .method_type_code()
                .into_owned(),
        ),
        sourceObjectId: None,
        currency: gateway_scoring_data
            .currency
            .clone()
            .ok_or(crate::error::ApiError::MissingRequiredField("currency"))?,
        country: gateway_scoring_data.country,
        surchargeAmount: None,
        taxAmount: None,
        internalMetadata: Some(Secret::new(
            serde_json::to_string(&InternalMetadata {
                internal_tracking_info: InternalTrackingInfo {
                    routing_approach: gateway_scoring_data.routingApproach.unwrap_or_default(),
                },
            })
            .unwrap(),
        )),
        netAmount: Some(ETMo::Money::from_double(0.0)),
        metadata: None,
        offerDeductionAmount: None,
        internalTrackingInfo: None,
        partitionKey: None,
        txnAmountBreakup: None,
    };
    Ok(txn_detail)
}

pub fn get_txn_card_info_from_api_payload(
    _api_payload: UpdateScorePayload,
    gateway_scoring_data: GatewayScoringData,
) -> ETCa::txn_card_info::TxnCardInfo {
    ETCa::txn_card_info::TxnCardInfo {
        id: ETCa::txn_card_info::to_txn_card_info_pid(1),
        card_isin: gateway_scoring_data.cardIsIn.clone(),
        cardIssuerBankName: None,
        cardSwitchProvider: gateway_scoring_data.cardSwitchProvider.clone(),
        card_type: None,
        card_program: None,
        card_issuer_country: None,
        channel: None,
        nameOnCard: None,
        dateCreated: gateway_scoring_data.dateCreated,
        instrument: gateway_scoring_data.instrument.clone(),
        paymentSource: gateway_scoring_data.paymentSource.clone(),
        authType: gateway_scoring_data
            .authType
            .clone()
            .and_then(|auth_type_text| {
                ETCa::txn_card_info::text_to_auth_type(&auth_type_text).ok()
            }),
        partitionKey: None,
    }
}

// Original Haskell function: updateScore
pub async fn updateScore(_redis: String, key: String, should_score_increase: bool) -> () {
    let app_state = get_tenant_app_state().await;
    let either_res = if should_score_increase {
        app_state.redis_conn.increment_key(&key).await
    } else {
        app_state.redis_conn.decrement_key(&key).await
    };

    match either_res {
        Ok(_int_val) => (),
        Err(err) => {
            logger::error!(
                action = "updateScore",
                tag = "updateScore",
                "Error while updating score in redis - returning Nothing {}",
                err
            );
        }
    }
}

// Original Haskell function: isKeyExistsRedis
pub async fn isKeyExistsRedis(key: String) -> bool {
    let app_state = get_tenant_app_state().await;
    let either_is_in_redis: Result<bool, error_stack::Report<redis_interface::errors::RedisError>> =
        app_state.redis_conn.exists(&key).await;
    match either_is_in_redis {
        Ok(val) => val,
        Err(err) => {
            logger::error!(
                action = "isKeyExistsRedis",
                tag = "isKeyExistsRedis",
                "Error while checking key exists in redis - returning False {}",
                err
            );
            false
        }
    }
}
// Original Haskell function: updateQueue
pub async fn updateQueue(
    _redis_name: String,
    queue_key: String,
    score_key: String,
    value: String,
    bucket_size: i32,
) -> Result<(), error_stack::Report<redis_interface::errors::RedisError>> {
    let app_state = get_tenant_app_state().await;
    // Keep only the newest `bucket_size` outcomes. LTRIM (instead of a single RPOP) makes the
    // window resize-in-place: on a bucket *shrink* it drops the oldest down to the new size in
    // one shot; on a *grow* it stops trimming so the window fills organically as new outcomes
    // arrive — no delete-and-refill, so accumulated history is never wiped. The read path
    // (`get_score_from_redis`) already bounds reads to `bucket_size`, so a resize is correct
    // even before the next feedback physically trims the list.
    let last_index = i64::from(bucket_size.max(1) - 1);
    let r: Result<Vec<String>, error_stack::Report<redis_interface::errors::RedisError>> =
        app_state
            .redis_conn
            .multi(false, |transaction| {
                Box::pin(async move {
                    // Append value to the start of the list
                    transaction
                        .lpush::<(), _, _>(
                            &fred::types::RedisKey::from(queue_key.clone()),
                            vec![&value],
                        )
                        .await?;

                    // Trim to the newest `bucket_size` entries (indices 0..=last_index).
                    transaction
                        .ltrim::<(), _>(
                            &fred::types::RedisKey::from(queue_key.clone()),
                            0,
                            last_index,
                        )
                        .await?;

                    // Set expiration for queue_key and score_key
                    transaction.expire::<(), _>(&queue_key, 10000000).await?;
                    transaction.expire::<(), _>(&score_key, 10000000).await?;

                    Ok(())
                })
            })
            .await;

    match r {
        Ok(result) => {
            logger::debug!(
                action = "updateQueue",
                tag = "updateQueue",
                "Successfully updated queue in Redis: {:?}",
                result
            );
            Ok(())
        }
        Err(e) => {
            logger::error!(
                action = "updateQueue",
                tag = "updateQueue",
                "Error while updating queue in Redis: {:?}",
                e
            );
            Err(e)
        }
    }
}

// Original Haskell function: updateMovingWindow
pub async fn updateMovingWindow(
    redis_name: String,
    queue_key: String,
    score_key: String,
    value: String,
    bucket_size: i32,
) {
    if let Err(err) = updateQueue(redis_name, queue_key, score_key, value, bucket_size).await {
        logger::error!(
            action = "updateMovingWindow",
            tag = "updateMovingWindow",
            "Error while updating queue in redis: {:?}",
            err
        );
    }
}

// Original Haskell function: getTrueString
pub fn getTrueString(val: Option<String>) -> Option<String> {
    match val {
        Some(ref value) if value.is_empty() => None,
        Some(value) => Some(value),
        None => None,
    }
}

// Original Haskell function: isTrueString
pub fn isTrueString(val: Option<String>) -> bool {
    match val.map(|v| v.trim().to_string()) {
        Some(ref v) if v.is_empty() => false,
        Some(_) => true,
        None => false,
    }
}

// Original Haskell function: dateInIST
pub fn dateInIST(db_date: String, format: String) -> Option<String> {
    // Parse input date using primitivedatetime
    let format_description = match time::format_description::parse(&format) {
        Ok(desc) => desc,
        Err(_) => return None,
    };
    let date = PrimitiveDateTime::parse(&db_date, &format_description);
    let utc_time = match date {
        Ok(d) => d,
        Err(_) => return None,
    };

    // Convert to UTC then to IST (+5:30)
    let result = utc_time + time::Duration::hours(5) + time::Duration::minutes(30);
    match time::format_description::parse(&format) {
        Ok(parsed_format) => Some(
            result
                .format(&parsed_format)
                .unwrap_or_else(|_| "Invalid format".to_string()),
        ),
        Err(_) => None,
    }
}

// Original Haskell function: fetchJuspayBankCodeFromPaymentSource

// Original Haskell function: getDateTimeFormat
pub fn getDateTimeFormat(format: &str) -> &str {
    match format {
        "YYYY-MM-DD HH:mm:ss" => "%F %T",
        "YYYY/MM/DD" => "%Y/%m/%d",
        "YYYY/MM/DD HH:MM:SS" => "%Y/%m/%d %H:%M:%S",
        "YYYY-MM-DD" => "%F",
        "DD-MM-YYYY HH:mm:ss" => "%d-%m-%Y %H:%M:%S",
        "DD-MM-YYYY HH:mm" => "%d-%m-%Y %R",
        "YYYYMMDDHHMMSS" => "%Y%m%d%H%M%S",
        "DDMMYYYYHHMMSS" => "%d%m%Y%H%M%S",
        "YYYYMMDD" => "%Y%m%d",
        "DD-MM-YYYY" => "%d-%m-%Y",
        "DD/MM/YYYY hh:mm A" => "%d/%m/%Y %I:%M %p",
        "YYYY-MM-DD HH:mm:ss.ms Z" => "%Y-%m-%d %H:%M:%S %z",
        "X" => "%s",
        "DDMMYYYY" => "%d%m%Y",
        "YYYY:MM:DD HH:mm:ssZ" => "%Y:%m:%d %H:%M:%S %z",
        "YYYY-MM-DD HH:mm:ss.SZ" => "%F %H:%M:%S %z",
        "YYYYDDMMHHmmssZ" => "%Y%d%m%H%M%S%z",
        "DD/MM/YYYY" => "%d/%m/%Y",
        "DD/MM/YYYY HH:mm" => "%d/%m/%Y %H:%M",
        "DD/MM/YYYY HH:MM:SS" => "%d/%m/%Y %H:%M:%S",
        "yyyy:MM:DD-HH:mm:ss" => "%Y:%m:%d-%H:%M:%S",
        "ddd, DD MMM YYYY hh:mm:ss [GMT]" => "%a, %d %b %Y %H:%M:%S GMT",
        "MMM DD, YYYY HH:MM:SS A" => "%b %d, %Y %H:%M:%S %p",
        "YYYY-MM-DD HH:mm:SS.sss" => "%Y-%m-%d %H:%M:%S.%q",
        "DD-MM-YYYY hh:mm A" => "%d-%m-%Y %I:%M %p",
        _ => "%F %T",
    }
}

// Original Haskell function: getCurrentIstDateWithFormat
pub fn getCurrentIstDateWithFormat(format: String) -> String {
    let current_time = time::OffsetDateTime::now_utc();
    let format_description = match time::format_description::parse(&format) {
        Ok(desc) => desc,
        Err(_) => return "Invalid format".to_string(),
    };

    current_time
        .format(&format_description)
        .unwrap_or_else(|_| "Invalid format".to_string())
}

// Original Haskell function: getProducerKey
pub async fn getProducerKey(
    txn_detail: TxnDetail,
    redis_gateway_score_data: Option<GatewayScoringData>,
    score_key_type: ScoreKeyType,
    enforce1d: bool,
    gateway_reference_id: Option<String>,
) -> Option<String> {
    match redis_gateway_score_data {
        Some(gateway_score_data) => {
            let is_gri_enabled = if [ScoreKeyType::EliminationMerchantKey].contains(&score_key_type)
            {
                gateway_score_data.isGriEnabledForElimination
            } else if [ScoreKeyType::SrV2Key, ScoreKeyType::SrV3Key].contains(&score_key_type) {
                gateway_score_data.isGriEnabledForSrRouting
            } else {
                false
            };

            let gateway = txn_detail.gateway.unwrap_or_default();

            let gateway_and_reference_id = if is_gri_enabled {
                let mut map = GatewayReferenceIdMap::new();
                map.insert(
                    gateway.clone(),
                    Some(gateway_reference_id.unwrap_or_else(|| "NULL".to_string())),
                );
                map
            } else {
                let mut map = GatewayReferenceIdMap::new();
                map.insert(gateway.clone(), None);
                map
            };

            let gateway_key = get_unified_key(
                gateway_score_data,
                None,
                score_key_type,
                enforce1d,
                gateway_and_reference_id,
            )
            .await;

            let (_, key) = gateway_key.into_iter().next().unwrap();
            logger::debug!(tag = "getProducerKey", "UNIFIED_KEY {}", key);
            Some(key)
        }
        None => {
            logger::error!(
                action = "GATEWAY_SCORING_DATA_NOT_FOUND",
                tag = "GATEWAY_SCORING_DATA_NOT_FOUND",
                "Gateway scoring data is not found in redis"
            );
            None
        }
    }
}

// Original Haskell function: logGatewayScoreType
pub fn log_gateway_score_type(
    gateway_score_type: GatewayScoringType,
    routing_flow_type: RoutingFlowType,
    _txn_detail: TxnDetail,
) {
    let detailed_gateway_score_type = match routing_flow_type {
        RoutingFlowType::EliminationFlow => match gateway_score_type {
            GatewayScoringType::Reward => DetailedGatewayScoringType::EliminationReward,
            _ => DetailedGatewayScoringType::EliminationPenalise,
        },
        RoutingFlowType::Srv2Flow => match gateway_score_type {
            GatewayScoringType::Reward => DetailedGatewayScoringType::Srv2Reward,
            _ => DetailedGatewayScoringType::Srv2Penalise,
        },
        _ => match gateway_score_type {
            GatewayScoringType::Reward => DetailedGatewayScoringType::Srv3Reward,
            _ => DetailedGatewayScoringType::Srv3Penalise,
        },
    };

    let txn_creation_time = match &time::OffsetDateTime::now_utc().format(&Iso8601::DEFAULT) {
        Ok(dt) => dt.to_string(),
        Err(_) => "Invalid format".to_string(),
    };

    let log_data = GatewayScoringTypeLogData {
        dateCreated: txn_creation_time,
        score_type: detailed_gateway_score_type,
    };

    let log_json = serde_json::json!({
        "data": log_data,
    });

    logger::info!(
        action = "GATEWAY_SCORE_UPDATED",
        tag = "GATEWAY_SCORE_UPDATED",
        "{}",
        log_json.to_string()
    );
}

/// Writes a gateway score to Redis as JSON, expiring after `ttl` seconds. Returns `Ok(0)` once written.
pub async fn writeToCacheWithTTL<T: serde::Serialize>(
    key: String,
    cached_gateway_score: T,
    ttl: i64,
    redis_compression_config: Option<RedisCompressionConfigCombined>,
) -> Result<i32, StorageError> {
    let encoded_score =
        serde_json::to_string(&cached_gateway_score).unwrap_or_else(|_| "".to_string());
    let app_state = get_tenant_app_state().await;
    app_state
        .redis_conn
        .setx(
            &key,
            &encoded_score,
            ttl,
            redis_compression_config,
            RedisDataStruct::STRING,
        )
        .await
        .map(|_| 0)
        .map_err(|_| StorageError::InsertError)
}

// Original Haskell function: deleteFromCache
pub async fn deleteFromCache(redis_name: String, key: String) -> Result<i32, StorageError> {
    let either_res = delCache(redis_name, key).await;
    // return either_res
    either_res
}

// Original Haskell function: delCache
pub async fn delCache(_dbName: String, key: String) -> Result<i32, StorageError> {
    let app_state = get_tenant_app_state().await;
    let data = app_state
        .redis_conn
        .commands()
        .delete_key(&key.into())
        .await;
    // convert data to Result<StorageError, i32>
    match data {
        Ok(res) => Ok(res as i32),
        Err(err) => {
            logger::error!(
                action = "delCache",
                tag = "delCache",
                "Error while deleting score key in redis: {}",
                err
            );
            Err(StorageError::DeleteError)
        }
    }
}

//             None

// Original Haskell function: recurringTxnObjectTypes
pub fn recurringTxnObjectTypes() -> Vec<TxnObjectType> {
    vec![
        TxnObjectType::MandatePayment,
        TxnObjectType::EmandatePayment,
        TxnObjectType::TpvMandatePayment,
        TxnObjectType::TpvEmandatePayment,
    ]
}

// Original Haskell function: mandateRegisterTxnObjectTypes
pub fn mandateRegisterTxnObjectTypes() -> Vec<TxnObjectType> {
    vec![
        TxnObjectType::MandateRegister,
        TxnObjectType::EmandateRegister,
        TxnObjectType::TpvEmandateRegister,
        TxnObjectType::TpvMandateRegister,
    ]
}

pub fn isPennyMandateRegTxn(txn_detail: TxnDetail) -> bool {
    if let Some(txn_object_type) = txn_detail.clone().txnObjectType {
        if isMandateRegTxn(txn_object_type) {
            isPennyTxnType(txn_detail.clone())
        } else {
            false
        }
    } else {
        false
    }
}

// Original Haskell function: getTxnTypeFromInternalMetadata
pub fn getTxnTypeFromInternalMetadata(internal_metadata: Option<Secret<String>>) -> MandateTxnType {
    match internal_metadata {
        None => {
            logger::debug!(
                action = "APP_DEBUG",
                tag = "APP_DEBUG",
                "FETCH_TXN_TYPE_FROM_IM_FLOW"
            );
            MandateTxnType::Default
        }
        Some(internal_metadata) => {
            match serde_json::from_str::<MandateTxnInfo>(internal_metadata.peek()) {
                Ok(txn_info) => txn_info.mandateTxnInfo.txnType,
                Err(_) => MandateTxnType::Default,
            }
        }
    }
}

// Original Haskell function: isMandateRegTxn
pub fn isMandateRegTxn(txn_object_type: TxnObjectType) -> bool {
    mandateRegisterTxnObjectTypes().contains(&txn_object_type)
}

// Original Haskell function: isPennyTxnType
pub fn isPennyTxnType(txn_detail: TxnDetail) -> bool {
    let mandate = getTxnTypeFromInternalMetadata(txn_detail.internalMetadata);
    match mandate {
        MandateTxnType::Register => true,
        _ => false,
    }
}

// Original Haskell function: isRecurringTxn
pub fn isRecurringTxn(txn_object_type: Option<TxnObjectType>) -> bool {
    match txn_object_type {
        Some(t) => recurringTxnObjectTypes().contains(&t),
        None => false,
    }
}

// Original Haskell function: getTimeFromTxnCreatedInMills
pub fn get_time_from_txn_created_in_mills(txn: TxnDetail) -> u128 {
    let date_created = txn.dateCreated.unix_timestamp_nanos() as u128 / 1_000_000;
    let current_time = EU::get_current_date_in_millis();
    current_time.saturating_sub(date_created)
}

// Original Haskell function: dateToMilliSeconds
// pub fn dateToMilliSeconds(date: Date) -> f64 {
//     1000.0 * DTC::nominalDiffTimeToSeconds(DTP::utcTimeToPOSIXSeconds(date.getDate())) as f64
// }

#[cfg(test)]
mod card_network_feedback_tests {
    use super::get_txn_card_info_from_api_payload;
    use crate::decider::gatewaydecider::types::{
        SrRoutingDimensions, SrV3InputConfig, SrV3SubLevelInputConfig,
    };
    use crate::decider::gatewaydecider::utils::{
        get_default_gateway_scoring_data, get_sr_v3_bucket_size,
    };
    use crate::types::payment_instrument::PaymentInstrument;

    /// Feedback must size the SR v3 window the same as `/decide` for a per-network override.
    /// Feedback trims the score queue to its bucket size and `/decide` reads at most that many
    /// outcomes, so a VISA override above the default (225 > 200) is capped at 200 unless
    /// feedback carries the card network `/decide` saved.
    #[test]
    fn feedback_uses_the_card_network_bucket_size_decide_uses() {
        // Default bucket 200; VISA cards overridden to 225 (as Autopilot sets it).
        let config = SrV3InputConfig {
            defaultLatencyThreshold: None,
            defaultBucketSize: Some(200),
            defaultHedgingPercent: None,
            defaultLowerResetFactor: None,
            defaultUpperResetFactor: None,
            defaultGatewayExtraScore: None,
            subLevelInputConfig: Some(vec![SrV3SubLevelInputConfig {
                paymentMethodType: None,
                paymentMethod: Some("CARD".to_string()),
                cardNetwork: Some("VISA".to_string()),
                cardIsIn: None,
                currency: None,
                country: None,
                authType: None,
                latencyThreshold: None,
                bucketSize: Some(225),
                hedgingPercent: None,
                lowerResetFactor: None,
                upperResetFactor: None,
                gatewayExtraScore: None,
                source: None,
            }]),
        };
        let dimensions = |card_network: Option<String>| SrRoutingDimensions {
            card_network,
            card_isin: None,
            currency: None,
            country: None,
            auth_type: None,
        };

        // The scoring context `/decide` saves for a VISA card payment.
        let context = get_default_gateway_scoring_data(
            "merchant_1".to_string(),
            "ORDER_PAYMENT".to_string(),
            PaymentInstrument::parse("card", Some("debit")).expect("valid instrument"),
            false,
            false,
            time::OffsetDateTime::now_utc(),
            None,
            Some("VISA".to_string()),
            None,
            None,
            None,
            false,
            None,
            None,
            false,
        );
        let decide_bucket = get_sr_v3_bucket_size(
            Some(config.clone()),
            "CARD",
            "DEBIT",
            &dimensions(context.cardSwitchProvider.clone()),
            true,
        );

        // `/update-gateway-score` rebuilds the card info from that context.
        let payload = serde_json::from_value(serde_json::json!({
            "merchantId": "merchant_1",
            "gateway": "stripe",
            "status": "CHARGED",
            "paymentId": "pay_1",
        }))
        .expect("valid update-gateway-score body");
        let card_info = get_txn_card_info_from_api_payload(payload, context);
        let feedback_bucket = get_sr_v3_bucket_size(
            Some(config),
            "CARD",
            "DEBIT",
            &dimensions(card_info.cardSwitchProvider),
            true,
        );

        assert_eq!(decide_bucket, Some(225));
        assert_eq!(feedback_bucket, decide_bucket);
    }
}

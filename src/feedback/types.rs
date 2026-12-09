// Automatically converted from Haskell to Rust
// Generated on 2025-03-23 12:53:45

// Converted imports
// use eulerhs::prelude::*;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;
// use database::beam as B;
// use chrono::{Local, Utc};
use crate::decider::gatewaydecider::utils::mask_secret_option;
use crate::types::txn_details::types::{TransactionLatency, TxnStatus};
use masking::Secret;
use std::string::String;
// use eulerhs::types::MeshError;

// // Converted type synonyms
// // Original Haskell type: TxnDetail
// pub type TxnDetail = TxnDetailT<Identity>;

// // Original Haskell type: TxnCardInfo
// pub type TxnCardInfo = TxnCardInfoT<Identity>;

// // Original Haskell type: MerchantGatewayAccount
// pub type MerchantGatewayAccount = MerchantGatewayAccountT<Identity>;

// Converted data types
// Original Haskell data type: MandateTxnInfo
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct MandateTxnInfo {
    #[serde(rename = "mandateTxnInfo")]
    pub mandateTxnInfo: TxnInfo,
}

// Original Haskell data type: TxnInfo
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct TxnInfo {
    #[serde(rename = "debitAmount")]
    pub debitAmount: f64,
    #[serde(rename = "txnType")]
    pub txnType: MandateTxnType,
}

// Original Haskell data type: MandateTxnType
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MandateTxnType {
    Register,
    RegisterAndDebit,
    Default,
}

// Original Haskell data type: MerchantScoringDetails
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, PartialOrd)]
pub struct MerchantScoringDetails {
    #[serde(rename = "merchantId")]
    pub merchantId: String,

    #[serde(rename = "transactionCount")]
    pub transactionCount: i32,

    #[serde(rename = "score")]
    pub score: f64,

    #[serde(rename = "lastResetTimestamp")]
    pub lastResetTimestamp: i32,
}

// Original Haskell data type: GatewayScoringKeyType
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct GatewayScoringKeyType {
    #[serde(rename = "key")]
    pub key: Option<String>,

    #[serde(rename = "ttl")]
    pub ttl: Option<i32>,

    #[serde(rename = "downThreshold")]
    pub downThreshold: Option<f64>,

    #[serde(rename = "eliminationMaxCount")]
    pub eliminationMaxCount: Option<i32>,

    #[serde(rename = "dimension")]
    pub dimension: Option<ScoringDimension>,

    #[serde(rename = "merchantId")]
    pub merchantId: String,

    #[serde(rename = "gateway")]
    pub gateway: String,

    #[serde(rename = "authType")]
    pub authType: Option<String>,

    #[serde(rename = "cardBin")]
    pub cardBin: Option<String>,

    #[serde(rename = "cardIssuerBankName")]
    pub cardIssuerBankName: Option<String>,

    #[serde(rename = "paymentMethodType")]
    pub paymentMethodType: Option<String>,

    #[serde(rename = "paymentMethod")]
    pub paymentMethod: Option<String>,

    #[serde(rename = "sourceObject")]
    pub sourceObject: Option<String>,

    #[serde(rename = "paymentSource")]
    #[serde(serialize_with = "mask_secret_option")]
    pub paymentSource: Option<Secret<String>>,

    #[serde(rename = "cardType")]
    pub cardType: Option<String>,

    #[serde(rename = "keyType")]
    pub keyType: KeyType,

    #[serde(rename = "scoreType")]
    pub scoreType: ScoreType,

    #[serde(rename = "softTTL")]
    pub softTTL: Option<i32>,

    #[serde(rename = "gatewayReferenceId")]
    pub gatewayReferenceId: Option<String>,
}

// Original Haskell data type: TxnDetailT
// #[derive(Debug, Serialize, Deserialize, PartialEq)]
// pub struct TxnDetailT<F> {
//     #[serde(rename = "_id")]
//     pub _id: Option<String>,

//     #[serde(rename = "orderId")]
//     pub orderId: BC<F, String>,

//     #[serde(rename = "status")]
//     pub status: BC<F, TxnStatus>,

//     #[serde(rename = "dateCreated")]
//     pub dateCreated: BC<F, Option<Date>>,

//     #[serde(rename = "txnId")]
//     pub txnId: BC<F, String>,

//     #[serde(rename = "_type")]
//     pub _type: BC<F, String>,

//     #[serde(rename = "addToLocker")]
//     pub addToLocker: BC<F, Option<bool>>,

//     #[serde(rename = "merchantId")]
//     pub merchantId: BC<F, Option<String>>,

//     #[serde(rename = "gateway")]
//     pub gateway: BC<F, Option<String>>,

//     #[serde(rename = "expressCheckout")]
//     pub expressCheckout: BC<F, Option<bool>>,

//     #[serde(rename = "isEmi")]
//     pub isEmi: BC<F, Option<bool>>,

//     #[serde(rename = "emiBank")]
//     pub emiBank: BC<F, Option<String>>,

//     #[serde(rename = "emiTenure")]
//     pub emiTenure: BC<F, Option<i32>>,

//     #[serde(rename = "txnUuid")]
//     pub txnUuid: BC<F, Option<String>>,

//     #[serde(rename = "merchantGatewayAccountId")]
//     pub merchantGatewayAccountId: BC<F, Option<i32>>,

//     #[serde(rename = "txnAmount")]
//     pub txnAmount: BC<F, Option<f64>>,

//     #[serde(rename = "txnObjectType")]
//     pub txnObjectType: BC<F, Option<TxnObjectType>>,

//     #[serde(rename = "sourceObject")]
//     pub sourceObject: BC<F, Option<String>>,

//     #[serde(rename = "sourceObjectId")]
//     pub sourceObjectId: BC<F, Option<String>>,

//     #[serde(rename = "currency")]
//     pub currency: BC<F, Option<String>>,

//     #[serde(rename = "netAmount")]
//     pub netAmount: BC<F, Option<f64>>,

//     #[serde(rename = "surchargeAmount")]
//     pub surchargeAmount: BC<F, Option<f64>>,

//     #[serde(rename = "taxAmount")]
//     pub taxAmount: BC<F, Option<f64>>,

//     #[serde(rename = "offerDeductionAmount")]
//     pub offerDeductionAmount: BC<F, Option<f64>>,

//     #[serde(rename = "metadata")]
//     pub metadata: BC<F, Option<String>>,

//     #[serde(rename = "internalMetadata")]
//     pub internalMetadata: BC<F, Option<String>>,

//     #[serde(rename = "txnLinkUuid")]
//     pub txnLinkUuid: BC<F, Option<String>>,

//     #[serde(rename = "internalTrackingInfo")]
//     pub internalTrackingInfo: BC<F, Option<String>>,

//     #[serde(rename = "partitionKey")]
//     pub partitionKey: BC<F, Option<LocalTime>>,
// }

// Original Haskell data type: TxnObjectType
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TxnObjectType {
    MandateRegister,
    MandatePayment,
    OrderPayment,
    EmandateRegister,
    EmandatePayment,
    TpvPayment,
    PartialCapture,
    PartialVoid,
    TpvEmandateRegister,
    TpvMandateRegister,
    TpvEmandatePayment,
    TpvMandatePayment,
    VanPayment,
    MotoPayment,
}

pub use gsm::{GsmErrorInfo, GsmInfo};

#[derive(Debug, Serialize, Deserialize, Clone, crate::auth::MerchantScoped)]
#[serde(rename_all = "camelCase", try_from = "UpdateScoreRequest")]
pub struct UpdateScorePayload {
    #[merchant]
    pub merchant_id: String,
    /// The connector the outcome is for, as the decider scores it: `name:merchant_connector_id`,
    /// or the bare name for a connector without an account. Sent as `gateway`, or derived from
    /// `attemptedConnector`.
    pub gateway: String,
    /// The connector account the payment was attempted on, as `/decide` returned it. When sent,
    /// the update is checked against the connectors `/decide` offered for the payment, and a
    /// `gateway` sent with it must name the same connector.
    pub attempted_connector: Option<crate::types::decide::DecideConnector>,
    pub gateway_reference_id: Option<String>,
    pub status: TxnStatus,
    pub payment_id: String,
    /// Scores the update as the connector's failure whatever `status` says.
    pub enforce_dynamic_routing_failure: Option<bool>,
    pub txn_latency: Option<TransactionLatency>,
    /// Optional gateway error details used for GSM-based scoring filter.
    /// When present and the per-merchant flag is enabled, user/issuer-originated
    /// failures are skipped so the gateway is not penalized for non-gateway errors.
    pub error_info: Option<crate::gsm::GsmErrorInfo>,
    /// Set to true by the orchestrator when this call is a smart-retry attempt
    /// (i.e. a fallback gateway chosen after a GSM-guided retry decision).
    /// When present, the engine emits a SmartRetryDecision analytics event capturing
    /// which gateway was retried and whether it recovered the payment.
    pub is_smart_retry: Option<bool>,
}

/// The `/update-gateway-score` body as sent: `gateway` may be left out when `attemptedConnector`
/// names the connector.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateScoreRequest {
    merchant_id: String,
    gateway: Option<String>,
    attempted_connector: Option<crate::types::decide::DecideConnector>,
    gateway_reference_id: Option<String>,
    status: TxnStatus,
    payment_id: String,
    enforce_dynamic_routing_failure: Option<bool>,
    txn_latency: Option<TransactionLatency>,
    error_info: Option<crate::gsm::GsmErrorInfo>,
    is_smart_retry: Option<bool>,
}

impl TryFrom<UpdateScoreRequest> for UpdateScorePayload {
    type Error = String;

    fn try_from(request: UpdateScoreRequest) -> Result<Self, Self::Error> {
        let UpdateScoreRequest {
            merchant_id,
            gateway,
            attempted_connector,
            gateway_reference_id,
            status,
            payment_id,
            enforce_dynamic_routing_failure,
            txn_latency,
            error_info,
            is_smart_retry,
        } = request;
        // Whether a `gateway` sent with `attemptedConnector` agrees is checked with the update, so
        // the answer can say why it was refused.
        let gateway = match (gateway, attempted_connector.as_ref()) {
            (Some(gateway), _) => gateway,
            (None, Some(attempted)) => attempted.identifier(),
            (None, None) => return Err("missing field `gateway`".to_string()),
        };
        Ok(Self {
            merchant_id,
            gateway,
            attempted_connector,
            gateway_reference_id,
            status,
            payment_id,
            enforce_dynamic_routing_failure,
            txn_latency,
            error_info,
            is_smart_retry,
        })
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct UpdateScoreResponse {
    pub message: String,
    pub merchant_id: String,
    pub gateway: String,
    pub payment_id: String,
    /// GSM lookup result. Present only when `errorInfo` was supplied in the request
    /// and a matching rule was found in the GSM store.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gsm_info: Option<UpdateScoreGsmInfo>,
}

/// `gsm_info` on `/update-gateway-score`: the matched GSM rule plus the connectors to retry on.
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateScoreGsmInfo {
    #[serde(flatten)]
    pub rule: GsmInfo,
    /// `null` for `do_default`; for `retry`, the connectors to retry on, best first (`[]` when all
    /// were tried), in the shape `attemptedConnector` takes.
    #[serde(default)]
    pub retry_connectors: Option<Vec<crate::types::decide::DecideConnector>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct InternalMetadata {
    #[serde(rename = "internal_tracking_info")]
    pub internal_tracking_info: InternalTrackingInfo,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct InternalTrackingInfo {
    #[serde(rename = "routing_approach")]
    pub routing_approach: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TransactionLatencyThreshold {
    #[serde(rename = "gatewayLatency")]
    pub gatewayLatency: Option<f64>,
}

// Original Haskell data type: Error
// #[derive(Debug, Serialize, Deserialize, PartialEq)]
// #[serde(tag = "type", content = "value")]
// pub enum Error {
//     #[serde(rename = "ErrorText")]
//     ErrorText(String),

//     #[serde(rename = "ShimException")]
//     ShimException(String, String),

//     #[serde(rename = "DB_Error")]
//     DB_Error(EulerHSMeshError),

//     #[serde(rename = "MissingFieldException")]
//     MissingFieldException(String),

//     #[serde(rename = "NumberConversionFailed")]
//     NumberConversionFailed(String),
// }

// Original Haskell data type: ScoringDimension
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub enum ScoringDimension {
    #[serde(rename = "FIRST")]
    FIRST,

    #[serde(rename = "SECOND")]
    SECOND,

    #[serde(rename = "THIRD")]
    THIRD,

    #[serde(rename = "FOURTH")]
    FOURTH,
}

// Original Haskell data type: KeyType
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub enum KeyType {
    #[serde(rename = "GLOBAL")]
    Global,

    #[serde(rename = "MERCHANT")]
    Merchant,
}

// Original Haskell data type: ScoreType
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub enum ScoreType {
    #[serde(rename = "GATEWAY")]
    Gateway,

    #[serde(rename = "OUTAGE")]
    Outage,
}

// Original Haskell data type: CachedGatewayScore
#[derive(Debug, Serialize, Clone, Deserialize, PartialEq)]
pub struct CachedGatewayScore {
    #[serde(rename = "merchants")]
    pub merchants: Option<Vec<MerchantScoringDetails>>,

    #[serde(rename = "score")]
    pub score: Option<f64>,

    #[serde(rename = "timestamp")]
    pub timestamp: u128,

    #[serde(rename = "lastResetTimestamp")]
    pub lastResetTimestamp: Option<u128>,

    #[serde(rename = "transactionCount")]
    pub transactionCount: Option<i32>,
}

// Original Haskell data type: SrV3DebugBlock
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct SrV3DebugBlock {
    #[serde(rename = "txn_uuid")]
    pub txn_uuid: String,

    #[serde(rename = "order_id")]
    pub order_id: String,

    #[serde(rename = "date_created")]
    pub date_created: String,

    #[serde(rename = "current_time")]
    pub current_time: String,

    #[serde(rename = "txn_status")]
    pub txn_status: String,
}

// Original Haskell data type: TxnCardInfoT
// #[derive(Debug, Serialize, Deserialize, PartialEq)]
// pub struct TxnCardInfoT<F> {
//     #[serde(rename = "_id")]
//     pub _id: BC<F, Option<String>>,

//     #[serde(rename = "txnId")]
//     pub txnId: BC<F, String>,

//     #[serde(rename = "cardIsin")]
//     pub cardIsin: BC<F, Option<String>>,

//     #[serde(rename = "cardIssuerBankName")]
//     pub cardIssuerBankName: BC<F, Option<String>>,

//     #[serde(rename = "cardExpYear")]
//     pub cardExpYear: BC<F, Option<String>>,

//     #[serde(rename = "cardExpMonth")]
//     pub cardExpMonth: BC<F, Option<String>>,

//     #[serde(rename = "cardSwitchProvider")]
//     pub cardSwitchProvider: BC<F, Option<String>>,

//     #[serde(rename = "cardType")]
//     pub cardType: BC<F, Option<String>>,

//     #[serde(rename = "cardLastFourDigits")]
//     pub cardLastFourDigits: BC<F, Option<String>>,

//     #[serde(rename = "nameOnCard")]
//     pub nameOnCard: BC<F, Option<String>>,

//     #[serde(rename = "cardFingerprint")]
//     pub cardFingerprint: BC<F, Option<String>>,

//     #[serde(rename = "cardReferenceId")]
//     pub cardReferenceId: BC<F, Option<String>>,

//     #[serde(rename = "txnDetailId")]
//     pub txnDetailId: BC<F, Option<String>>,

//     #[serde(rename = "dateCreated")]
//     pub dateCreated: BC<F, Option<Date>>,

//     #[serde(rename = "paymentMethodType")]
//     pub paymentMethodType: BC<F, Option<PaymentMethodType>>,

//     #[serde(rename = "paymentMethod")]
//     pub paymentMethod: BC<F, Option<String>>,

//     #[serde(rename = "cardGlobalFingerprint")]
//     pub cardGlobalFingerprint: BC<F, Option<String>>,

//     #[serde(rename = "paymentSource")]
//     pub paymentSource: BC<F, Option<String>>,

//     #[serde(rename = "authType")]
//     pub authType: BC<F, Option<String>>,

//     #[serde(rename = "partitionKey")]
//     pub partitionKey: BC<F, Option<LocalTime>>,
// }

// Original Haskell data type: PaymentMethodType
// #[derive(Debug, Serialize, Deserialize)]
// #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
// pub enum PaymentMethodType {
//     WALLET,
//     UPI,
//     NB,
//     CARD,
//     PAYLATER,
//     CONSUMER_FINANCE,
//     REWARD,
//     CASH,
//     AADHAAR,
//     PAPERNACH,
//     PAN,
//     MerchantContainer,
//     Virtual_Account,
//     OTC,
//     RTP,
//     CRYPTO,
//     CARD_QR,
//     #[serde(rename = "UNKNOWN")]
//     UNKNOWN(String),
// }

// Original Haskell data type: MerchantGatewayAccountT
// #[derive(Debug, Serialize, Deserialize, PartialEq)]
// pub struct MerchantGatewayAccountT<F> {
//     #[serde(rename = "_id")]
//     pub _id: BC<F, Option<i32>>,

//     #[serde(rename = "version")]
//     pub version: BC<F, i32>,

//     #[serde(rename = "gateway")]
//     pub gateway: BC<F, String>,

//     #[serde(rename = "merchantId")]
//     pub merchantId: BC<F, String>,

//     #[serde(rename = "paymentMethods")]
//     pub paymentMethods: BC<F, Option<String>>,

//     #[serde(rename = "testMode")]
//     pub testMode: BC<F, Option<bool>>,

//     #[serde(rename = "disabled")]
//     pub disabled: BC<F, Option<bool>>,

//     #[serde(rename = "disabledBy")]
//     pub disabledBy: BC<F, Option<String>>,

//     #[serde(rename = "disabledAt")]
//     pub disabledAt: BC<F, Option<Date>>,

//     #[serde(rename = "isJuspayAccount")]
//     pub isJuspayAccount: BC<F, Option<bool>>,

//     #[serde(rename = "enforcePaymentMethodAcceptance")]
//     pub enforcePaymentMethodAcceptance: BC<F, Option<bool>>,

//     #[serde(rename = "referenceId")]
//     pub referenceId: BC<F, Option<String>>,

//     #[serde(rename = "supportedCurrencies")]
//     pub supportedCurrencies: BC<F, Option<String>>,

//     #[serde(rename = "gatewayIdentifier")]
//     pub gatewayIdentifier: BC<F, Option<String>>,

//     #[serde(rename = "gatewayType")]
//     pub gatewayType: BC<F, Option<String>>,

//     #[serde(rename = "lastModified")]
//     pub lastModified: BC<F, Option<Date>>,

//     #[serde(rename = "dateCreated")]
//     pub dateCreated: BC<F, Option<Date>>,

//     #[serde(rename = "masterAccountDetailId")]
//     pub masterAccountDetailId: BC<F, Option<String>>,

//     #[serde(rename = "merchantIdentifier")]
//     pub merchantIdentifier: BC<F, Option<String>>,

//     #[serde(rename = "supportedTxnType")]
//     pub supportedTxnType: BC<F, Option<String>>,
// }

// Converted newtypes
// Original Haskell newtype: Milliseconds
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, PartialOrd)]
pub struct Milliseconds {
    #[serde(rename = "milliseconds")]
    pub milliseconds: f64,
}

// Original Haskell newtype: Date
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Date {
    #[serde(rename = "getDate")]
    pub getDate: PrimitiveDateTime,
}

// Converted functions
// Original Haskell function: defaultEnumEncodeT
// pub fn defaultEnumEncodeT(str: PaymentMethodType) -> Text {
//     match str {
//         PaymentMethodType::WALLET => "WALLET".into(),
//         PaymentMethodType::UPI => "UPI".into(),
//         PaymentMethodType::NB => "NB".into(),
//         PaymentMethodType::CARD => "CARD".into(),
//         PaymentMethodType::PAYLATER => "PAYLATER".into(),
//         PaymentMethodType::CONSUMER_FINANCE => "CONSUMER_FINANCE".into(),
//         PaymentMethodType::REWARD => "REWARD".into(),
//         PaymentMethodType::CASH => "CASH".into(),
//         PaymentMethodType::AADHAAR => "AADHAAR".into(),
//         PaymentMethodType::PAPERNACH => "PAPERNACH".into(),
//         PaymentMethodType::PAN => "PAN".into(),
//         PaymentMethodType::MerchantContainer => "MERCHANT_CONTAINER".into(),
//         PaymentMethodType::Virtual_Account => "VIRTUAL_ACCOUNT".into(),
//         PaymentMethodType::OTC => "OTC".into(),
//         PaymentMethodType::RTP => "RTP".into(),
//         PaymentMethodType::CRYPTO => "CRYPTO".into(),
//         PaymentMethodType::CARD_QR => "CARD_QR".into(),
//         PaymentMethodType::UNKNOWN(txt) => txt,
//     }
// }

// Original Haskell function: defaultEnumDecodeT
// pub fn defaultEnumDecodeT(str: &str) -> PaymentMethodType {
//     match str.to_uppercase().as_str() {
//         "WALLET" => PaymentMethodType::WALLET,
//         "UPI" => PaymentMethodType::UPI,
//         "NB" => PaymentMethodType::NB,
//         "CARD" => PaymentMethodType::CARD,
//         "PAYLATER" => PaymentMethodType::PAYLATER,
//         "CONSUMER_FINANCE" => PaymentMethodType::CONSUMER_FINANCE,
//         "REWARD" => PaymentMethodType::REWARD,
//         "CASH" => PaymentMethodType::CASH,
//         "AADHAAR" => PaymentMethodType::AADHAAR,
//         "PAPERNACH" => PaymentMethodType::PAPERNACH,
//         "PAN" => PaymentMethodType::PAN,
//         "MERCHANT_CONTAINER" => PaymentMethodType::MerchantContainer,
//         "VIRTUAL_ACCOUNT" => PaymentMethodType::Virtual_Account,
//         "OTC" => PaymentMethodType::OTC,
//         "RTP" => PaymentMethodType::RTP,
//         "CRYPTO" => PaymentMethodType::CRYPTO,
//         "CARD_QR" => PaymentMethodType::CARD_QR,
//         x => PaymentMethodType::UNKNOWN(x.to_string()),
//     }
// }

impl crate::analytics::payload::ApiEventPayload for UpdateScorePayload {
    fn payment_id(&self) -> Option<&str> {
        Some(&self.payment_id)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{GsmInfo, UpdateScoreGsmInfo, UpdateScorePayload};
    use crate::types::decide::DecideConnector;

    // `errorInfo` no longer carries the connector; one older callers still send is ignored.
    #[test]
    fn an_error_info_connector_is_ignored() {
        let payload: UpdateScorePayload = serde_json::from_value(serde_json::json!({
            "merchantId": "m", "gateway": "adyen:mca_ad", "gatewayReferenceId": null,
            "status": "AUTHORIZATION_FAILED", "paymentId": "p",
            "enforceDynamicRoutingFailure": null, "txnLatency": null,
            "errorInfo": {"connector": "stripe", "flow": "Payment", "subFlow": "Authorize",
                "errorCode": "14", "errorMessage": "Acquirer Fraud",
                "issuerErrorCode": null, "cardNetwork": null}
        }))
        .expect("an update with an old-style errorInfo");
        let error_info = payload.error_info.expect("errorInfo");
        assert_eq!(error_info.error_code.as_deref(), Some("14"));
        assert!(!serde_json::to_value(&error_info)
            .expect("serialisable")
            .as_object()
            .is_some_and(|fields| fields.contains_key("connector")));
    }

    fn update(fields: serde_json::Value) -> Result<UpdateScorePayload, serde_json::Error> {
        let mut body =
            serde_json::json!({"merchantId": "m", "status": "CHARGED", "paymentId": "p"});
        if let (Some(body), Some(fields)) = (body.as_object_mut(), fields.as_object()) {
            body.extend(fields.clone());
        }
        serde_json::from_value(body)
    }

    #[test]
    fn gateway_alone_is_used_as_sent() {
        for gateway in ["stripe:mca_s", "stripe", ""] {
            let payload =
                update(serde_json::json!({"gateway": gateway})).expect("a gateway update");
            assert_eq!(payload.gateway, gateway);
            assert!(payload.attempted_connector.is_none());
        }
    }

    #[test]
    fn an_attempted_connector_names_the_gateway() {
        let payload = update(serde_json::json!({
            "attemptedConnector": {"connector": "stripe", "merchant_connector_id": "mca_s"}
        }))
        .expect("an attemptedConnector update");
        assert_eq!(payload.gateway, "stripe:mca_s");
        assert!(payload.attempted_connector.is_some());

        let without_account = update(serde_json::json!({
            "attemptedConnector": {"connector": "stripe", "merchant_connector_id": null}
        }))
        .expect("an attemptedConnector without an account");
        assert_eq!(without_account.gateway, "stripe");
    }

    #[test]
    fn a_gateway_sent_with_an_attempted_connector_is_kept_for_the_check() {
        let payload = update(serde_json::json!({
            "gateway": "stripe",
            "attemptedConnector": {"connector": "stripe", "merchant_connector_id": "mca_s"}
        }))
        .expect("both fields");
        assert_eq!(payload.gateway, "stripe");
        assert!(payload.attempted_connector.is_some());
    }

    #[test]
    fn a_connector_is_required() {
        let error = update(serde_json::json!({})).expect_err("no connector");
        assert!(error.to_string().contains("missing field `gateway`"));
        let error = update(serde_json::json!({
            "attemptedConnector": {"connector": "stripe", "account": "mca_s"}
        }))
        .expect_err("an unknown attemptedConnector field");
        assert!(error.to_string().contains("unknown field"));
    }

    // `gsm_info` keeps the rule's fields at its top level, with retry connectors as `/decide` connectors.
    #[test]
    fn gsm_info_lists_retry_connectors_as_decide_connectors() {
        let info = UpdateScoreGsmInfo {
            rule: GsmInfo {
                decision: "retry".to_string(),
                step_up_possible: false,
                clear_pan_possible: false,
                alternate_network_possible: false,
                unified_code: Some("UE_3000".to_string()),
                unified_message: None,
                error_category: None,
                standardised_code: None,
                description: None,
                user_guidance_message: None,
            },
            retry_connectors: Some(vec![
                DecideConnector::from_identifier("worldpay:mca_wp"),
                DecideConnector::from_identifier("adyen"),
            ]),
        };
        let json = serde_json::to_value(&info).expect("gsm_info serializes");
        assert_eq!(json["decision"], "retry");
        assert_eq!(json["unifiedCode"], "UE_3000");
        assert_eq!(
            json["retryConnectors"],
            serde_json::json!([
                { "connector": "worldpay", "merchant_connector_id": "mca_wp" },
                { "connector": "adyen", "merchant_connector_id": null },
            ])
        );
    }
}

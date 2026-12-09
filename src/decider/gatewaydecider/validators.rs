use super::types as T;
use crate::error;
use crate::types::card::card_type as Ca;
use crate::types::card::txn_card_info as ETCa;
use crate::types::country::country_iso::CountryISO2;
use crate::types::currency::Currency;
use crate::types::customer as ETC;
use crate::types::merchant::id::to_merchant_id;
use crate::types::merchant::merchant_gateway_account as ETMGA;
use crate::types::money::internal::Money;
use crate::types::order as ETO;
use crate::types::order::id as ETOID;
use crate::types::order::id::to_order_id;
use crate::types::order::udfs::UDFs;
use crate::types::order_metadata_v2 as ETOMV2;
use crate::types::source_object_id as SO;
use crate::types::transaction::id as ETTID;
use crate::types::txn_details::types as ETTD;
use masking::Secret;
use serde_json::Value as AValue;
use std::collections::HashMap;
use std::iter::FromIterator;
use std::option::Option;
use std::string::String;
use std::vec::Vec;

// pub fn parseFromApiOrderReference(apiType: T::ApiOrderReference) -> Option<String>{
pub fn parse_from_api_order_reference(apiType: T::ApiOrderReference) -> Option<ETO::Order> {
    let udfs = parse_udfs(&apiType)?;

    Some(ETO::Order {
        id: apiType
            .id
            .and_then(|id_str| id_str.parse::<i64>().ok())
            .map(ETOID::to_order_prim_id)?,
        amount: apiType.amount.map(Money::from_double)?,
        currency: apiType
            .currency
            .as_deref()
            .map(Currency::text_to_curr)?
            .ok()?,
        dateCreated: apiType.dateCreated,
        merchantId: apiType.merchantId.map(to_merchant_id)?,
        orderId: apiType.orderId.map(to_order_id)?,
        status: ETO::OrderStatus::from_text(apiType.status)?,
        customerId: apiType.customerId.map(ETC::customer_id_text),
        description: apiType.description,
        udfs,
        preferredGateway: apiType.preferredGateway,
        productId: apiType.productId.map(ETOID::to_product_id),
        orderType: ETO::OrderType::from_text(apiType.orderType?)?,
        internalMetadata: apiType.internalMetadata,
        metadata: apiType.metadata,
    })
}

impl FromIterator<(i32, String)> for UDFs {
    fn from_iter<T: IntoIterator<Item = (i32, String)>>(iter: T) -> Self {
        let mut udfs = Self(HashMap::new());
        for (key, value) in iter {
            udfs.0.insert(key, value); // Assuming UDFs has an insert method
        }
        udfs
    }
}

fn parse_udfs(apiType: &T::ApiOrderReference) -> Option<UDFs> {
    Some(UDFs::from_iter(
        udfLine(apiType)
            .into_iter()
            .enumerate()
            .filter_map(|(i, parsed)| parsed.map(|p| (i as i32 + 1, p))),
    ))
}

fn udfLine(api_type: &T::ApiOrderReference) -> Vec<Option<String>> {
    vec![
        api_type.udf1.clone(),
        api_type.udf2.clone(),
        api_type.udf3.clone(),
        api_type.udf4.clone(),
        api_type.udf5.clone(),
        api_type.udf6.clone(),
        api_type.udf7.clone(),
        api_type.udf8.clone(),
        api_type.udf9.clone(),
        api_type.udf10.clone(),
    ]
}

fn convert_metadata_to_string(metadata: Option<HashMap<String, AValue>>) -> Option<String> {
    metadata.map(|map| {
        map.into_iter()
            .map(|(key, value)| format!("{}: {}", key, value))
            .collect::<Vec<String>>()
            .join(", ")
    })
}

pub fn parse_from_api_order_metadata_v2(
    apiType: T::ApiOrderMetadataV2,
) -> Option<ETOMV2::OrderMetadataV2> {
    Some(ETOMV2::OrderMetadataV2 {
        id: apiType
            .id
            .and_then(|id_str| id_str.parse::<i64>().ok())
            .map(ETOMV2::to_order_metadata_v2_pid)?,
        date_created: apiType.dateCreated,
        last_updated: apiType.lastUpdated,
        metadata: convert_metadata_to_string(apiType.metadata),
        order_reference_id: apiType.orderReferenceId.parse::<i64>().ok()?,
        ip_address: apiType.ipAddress,
        partition_key: apiType.partitionKey,
    })
}

pub fn parse_from_api_txn_detail(apiType: T::ApiTxnDetail) -> Option<ETTD::TxnDetail> {
    Some(ETTD::TxnDetail {
        id: apiType
            .id
            .and_then(|id_str| id_str.parse::<i64>().ok())
            .map(ETTD::to_txn_detail_id)?,
        dateCreated: apiType.dateCreated?,
        orderId: ETOID::to_order_id(apiType.orderId),
        status: ETTD::TxnStatus::from_text(apiType.status)?,
        txnId: ETTID::to_transaction_id(apiType.txnId),
        txnType: Some(apiType.txnType),
        addToLocker: Some(apiType.addToLocker.unwrap_or(false)),
        merchantId: apiType.merchantId.map(to_merchant_id)?,
        gateway: apiType.gateway,
        expressCheckout: Some(apiType.expressCheckout.unwrap_or(false)),
        isEmi: Some(apiType.isEmi.unwrap_or(false)),
        emiBank: apiType.emiBank,
        emiTenure: apiType.emiTenure,
        txnUuid: apiType.txnUuid.unwrap_or_default(),
        merchantGatewayAccountId: apiType
            .merchantGatewayAccountId
            .map(ETMGA::to_merchant_gw_acc_id),
        netAmount: apiType.netAmount.map(Money::from_double),
        txnAmount: apiType.txnAmount.map(Money::from_double),
        txnObjectType: apiType
            .txnObjectType
            .and_then(ETTD::TxnObjectType::from_text),
        sourceObject: apiType.sourceObject,
        sourceObjectId: apiType.sourceObjectId.map(SO::to_source_object_id),
        currency: apiType
            .currency
            .as_deref()
            .map(Currency::text_to_curr)?
            .ok()?,
        country: apiType
            .country
            .as_deref()
            .map(CountryISO2::text_to_country)?
            .ok(),
        surchargeAmount: apiType.surchargeAmount.map(Money::from_double),
        taxAmount: apiType.taxAmount.map(Money::from_double),
        internalMetadata: apiType.internalMetadata.map(Secret::new),
        metadata: apiType.metadata.map(Secret::new),
        offerDeductionAmount: apiType.offerDeductionAmount.map(Money::from_double),
        internalTrackingInfo: apiType.internalTrackingInfo,
        partitionKey: apiType.partitionKey,
        txnAmountBreakup: apiType.txnAmountBreakup.as_deref().and_then(|breakup_str| {
            serde_json::from_str::<Vec<ETTD::TransactionCharge>>(breakup_str).ok()
        }),
    })
}

pub fn parse_from_api_txn_card_info(apiType: T::ApiTxnCardInfo) -> Option<ETCa::TxnCardInfo> {
    Some(ETCa::TxnCardInfo {
        id: apiType
            .id
            .and_then(|id_str| id_str.parse::<i64>().ok())
            .map(ETCa::to_txn_card_info_pid)?,
        // txnId: ETTID::to_transaction_id(apiType.txnId),
        card_isin: apiType.cardIsin,
        cardIssuerBankName: apiType.cardIssuerBankName,
        cardSwitchProvider: apiType.cardSwitchProvider,
        card_type: apiType.cardType.as_deref().map(Ca::to_card_type)?.ok(),
        card_program: None,
        card_issuer_country: None,
        channel: None,
        // cardLastFourDigits: apiType.cardLastFourDigits,
        nameOnCard: apiType.nameOnCard.map(Secret::new),
        dateCreated: apiType.dateCreated?,
        // The legacy API sends the legacy transaction fields.
        instrument: crate::types::payment_instrument::PaymentInstrument::from_legacy_txn(
            &apiType.paymentMethodType?,
            &apiType.paymentMethod?,
        ),
        // cardGlobalFingerprint: apiType.cardGlobalFingerprint,
        paymentSource: apiType.paymentSource,
        authType: apiType
            .authType
            .as_deref()
            .map(ETCa::text_to_auth_type)?
            .ok(),
        partitionKey: apiType.partitionKey,
    })
}

pub fn parse_api_decider_request(
    apiType: T::ApiDeciderRequest,
) -> Result<T::DomainDeciderRequestForApiCall, error::ApiError> {
    match parse_api_decider_request_o(apiType) {
        Some(domainDeciderRequest) => Ok(domainDeciderRequest),
        None => Err(error::ApiError::ParsingError(
            "Failed to parse ApiDeciderRequest",
        )),
    }
}

pub fn parse_api_decider_request_o(
    apiType: T::ApiDeciderRequest,
) -> Option<T::DomainDeciderRequestForApiCall> {
    Some(T::DomainDeciderRequestForApiCall {
        orderReference: parse_from_api_order_reference(apiType.orderReference)?,
        orderMetadata: parse_from_api_order_metadata_v2(apiType.orderMetadata)?,
        txnDetail: parse_from_api_txn_detail(apiType.txnDetail)?,
        txnCardInfo: parse_from_api_txn_card_info(apiType.txnCardInfo)?,
        card_token: apiType.card_token,
        txn_type: apiType.txn_type,
        should_create_mandate: apiType.should_create_mandate,
        enforce_gateway_list: apiType.enforce_gateway_list,
        priority_logic_script: apiType.priority_logic_script,
    })
}

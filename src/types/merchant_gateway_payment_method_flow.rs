use crate::app::get_tenant_app_state;
use crate::generics::Repository;
use crate::storage::backend::schema::merchant_gateway_payment_method_flow::dsl;
use diesel::*;
use serde::{Deserialize, Serialize};
use std::option::Option;
use std::string::String;
use std::vec::Vec;
use time::PrimitiveDateTime;
// use db::euler_mesh_impl::mesh_config;
// use db::mesh::internal::*;
use crate::storage::types::{
    BitBool, MerchantGatewayPaymentMethodFlow as DBMerchantGatewayPaymentMethodFlow,
};
use crate::types::gateway_payment_method_flow::{
    gateway_payment_method_flow_id_text, to_gateway_payment_method_flow_id,
    GatewayPaymentMethodFlowId,
};
// use sequelize::{Clause::{Is, And}, Term::{Eq, In}};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MerchantGatewayPaymentMethodFlow {
    #[serde(rename = "id")]
    pub id: Option<i64>,
    #[serde(rename = "gatewayPaymentMethodFlowId")]
    pub gatewayPaymentMethodFlowId: GatewayPaymentMethodFlowId,
    #[serde(rename = "merchantGatewayAccountId")]
    pub merchantGatewayAccountId: i64,
    #[serde(rename = "currencyConfigs")]
    pub currencyConfigs: Option<String>,
    #[serde(rename = "dateCreated")]
    pub dateCreated: PrimitiveDateTime,
    #[serde(rename = "lastUpdated")]
    pub lastUpdated: PrimitiveDateTime,
    #[serde(rename = "disabled")]
    pub disabled: Option<bool>,
    #[serde(rename = "gatewayBankCode")]
    pub gatewayBankCode: Option<String>,
}

impl From<DBMerchantGatewayPaymentMethodFlow> for MerchantGatewayPaymentMethodFlow {
    fn from(db_mgpmf: DBMerchantGatewayPaymentMethodFlow) -> Self {
        Self {
            id: Some(db_mgpmf.id),
            gatewayPaymentMethodFlowId: to_gateway_payment_method_flow_id(
                db_mgpmf.gateway_payment_method_flow_id,
            ),
            merchantGatewayAccountId: db_mgpmf.merchant_gateway_account_id,
            currencyConfigs: db_mgpmf.currency_configs,
            dateCreated: db_mgpmf.date_created,
            lastUpdated: db_mgpmf.last_updated,
            disabled: db_mgpmf.disabled.map(|f| f.0),
            gatewayBankCode: db_mgpmf.gateway_bank_code,
        }
    }
}

// #TOD Implement DB Calls (Only last function required)

pub async fn get_all_mgpmf_by_mga_id_and_gpmf_ids(
    mga_ids: Vec<i64>,
    gpmf_ids: Vec<GatewayPaymentMethodFlowId>,
) -> Vec<MerchantGatewayPaymentMethodFlow> {
    // Convert GatewayPaymentMethodFlowId to Strings for query
    let gpmf_id_strings: Vec<String> = gpmf_ids
        .into_iter()
        .map(gateway_payment_method_flow_id_text)
        .collect();
    let app_state = get_tenant_app_state().await;
    // Query using Diesel and find_all
    match DBMerchantGatewayPaymentMethodFlow::find_all(
        &app_state.db,
        dsl::merchant_gateway_account_id
            .eq_any(mga_ids)
            .and(dsl::gateway_payment_method_flow_id.eq_any(gpmf_id_strings))
            .and(dsl::disabled.eq(BitBool(false))),
    )
    .await
    {
        Ok(db_results) => db_results.into_iter().map(From::from).collect(),
        Err(_) => Vec::new(), // Silently handle any errors by returning empty vec
    }
}

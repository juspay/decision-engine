use crate::app::get_tenant_app_state;
use crate::generics::Repository;
use crate::logger;
use crate::storage::types::MerchantIframePreferences as DBMerchantIframePreferences;
use serde::{Deserialize, Serialize};
// use types::utils::dbconfig::get_euler_db_conf;
use crate::types::merchant::id::{to_merchant_id, MerchantId};
use std::option::Option;
use std::string::String;
// use named::Named;
// use optics_core::review;
use crate::storage::backend::schema::merchant_iframe_preferences::dsl;
use crate::storage::types::BitBool;
use diesel::*;
use std::fmt::Debug;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MerchantIFramePrefsPId {
    pub merchantIFramePrefsPId: i64,
}

pub fn to_merchant_iframe_prefs_pid(id: i64) -> MerchantIFramePrefsPId {
    MerchantIFramePrefsPId {
        merchantIFramePrefsPId: id,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MerchantIframePreferences {
    pub id: MerchantIFramePrefsPId,
    pub merchantId: MerchantId,
    pub dynamicSwitchingEnabled: bool,
    pub isinRoutingEnabled: bool,
    pub issuerRoutingEnabled: bool,
    pub txnFailureGatewayPenality: bool,
    pub cardBrandRoutingEnabled: bool,
}

impl From<DBMerchantIframePreferences> for MerchantIframePreferences {
    fn from(value: DBMerchantIframePreferences) -> Self {
        Self {
            id: to_merchant_iframe_prefs_pid(value.id),
            merchantId: to_merchant_id(value.merchant_id),
            dynamicSwitchingEnabled: value.dynamic_switching_enabled.unwrap_or(BitBool(false)).0,
            isinRoutingEnabled: value.isin_routing_enabled.unwrap_or(BitBool(false)).0,
            issuerRoutingEnabled: value.issuer_routing_enabled.unwrap_or(BitBool(false)).0,
            txnFailureGatewayPenality: value
                .txn_failure_gateway_penality
                .unwrap_or(BitBool(false))
                .0,
            cardBrandRoutingEnabled: value.card_brand_routing_enabled.unwrap_or(BitBool(false)).0,
        }
    }
}

//  #TOD implement db calls

pub async fn getMerchantIPrefsByMId(m_id: String) -> Option<MerchantIframePreferences> {
    // Query the database using find_optional with Diesel
    let app_state = get_tenant_app_state().await;
    logger::debug!("merchant id: {:?}", m_id);
    match DBMerchantIframePreferences::find_optional(&app_state.db, dsl::merchant_id.eq(m_id)).await
    {
        Ok(Some(db_prefs)) => Some(MerchantIframePreferences::from(db_prefs)),
        Ok(None) => {
            logger::debug!("merchant iframe preferences not found");
            None
        }
        Err(err) => {
            logger::debug!(
                "Error getting merchant iframe preferences: {:?}",
                err.to_string()
            );
            None
        } // Silently handle any errors by returning None
    }
}

use crate::app::get_tenant_app_state;
use crate::generics::Repository;
use crate::storage::types::{BitBool, MerchantGatewayCardInfo as DBMerchantGatewayCardInfo};
use serde::{Deserialize, Serialize};
// use types::utils::dbconfig::get_euler_db_conf;
use crate::storage::backend::schema::merchant_gateway_card_info::dsl;
use crate::types::gateway_card_info::{to_gci_pid, GciPId};
use crate::types::merchant::id::{to_merchant_pid, MerchantPId};
use crate::types::merchant::merchant_gateway_account::{to_merchant_gw_acc_id, MerchantGwAccId};
use crate::types::money::internal::Money;
use diesel::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MgciPId {
    pub mgciPId: i64,
}

pub fn to_mgci_pid(id: i64) -> MgciPId {
    MgciPId { mgciPId: id }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MerchantGatewayCardInfo {
    pub id: MgciPId,
    pub disabled: bool,
    pub gatewayCardInfoId: GciPId,
    pub merchantAccountId: MerchantPId,
    pub emandateRegisterMaxAmount: Option<Money>,
    pub merchantGatewayAccountId: Option<MerchantGwAccId>,
}

impl From<DBMerchantGatewayCardInfo> for MerchantGatewayCardInfo {
    fn from(db_type: DBMerchantGatewayCardInfo) -> Self {
        Self {
            id: to_mgci_pid(db_type.id),
            disabled: db_type.disabled.0,
            gatewayCardInfoId: to_gci_pid(db_type.gateway_card_info_id),
            merchantAccountId: to_merchant_pid(db_type.merchant_account_id),
            emandateRegisterMaxAmount: db_type.emandate_register_max_amount.map(Money::from_double),
            merchantGatewayAccountId: db_type
                .merchant_gateway_account_id
                .map(to_merchant_gw_acc_id),
        }
    }
}

pub async fn find_all_mgcis_by_macc_and_gci_p_id_db(
    m_pid: &MerchantPId,
    gci_ids: &[GciPId],
) -> Result<Vec<DBMerchantGatewayCardInfo>, crate::generics::MeshError> {
    // Extract IDs from GciPId objects
    let gci_id_values: Vec<i64> = gci_ids.iter().map(|gci| gci.gciPId).collect();
    let app_state = get_tenant_app_state().await;
    // Use Diesel's query builder with multiple conditions
    DBMerchantGatewayCardInfo::find_all(
        &app_state.db,
        dsl::gateway_card_info_id
            .eq_any(gci_id_values)
            .and(dsl::merchant_account_id.eq(m_pid.0))
            .and(dsl::disabled.eq(BitBool(false))),
    )
    .await
}

pub async fn find_all_mgcis_by_macc_and_gci_p_id(
    m_pid: MerchantPId,
    gci_ids: Vec<GciPId>,
) -> Vec<MerchantGatewayCardInfo> {
    // Call the database function and handle results
    match find_all_mgcis_by_macc_and_gci_p_id_db(&m_pid, &gci_ids).await {
        Ok(db_results) => db_results.into_iter().map(From::from).collect(),
        Err(_) => Vec::new(), // Silently handle any errors by returning empty vec
    }
}

// #TOD implement db calls

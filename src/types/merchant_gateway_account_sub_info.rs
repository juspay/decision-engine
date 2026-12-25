use crate::app::get_tenant_app_state;
use crate::error::ApiError;
use crate::generics::Repository;
use crate::storage::types::MerchantGatewayAccountSubInfo as DBMerchantGatewayAccountSubInfo;
// use types::utils::dbconfig::get_euler_db_conf;
use crate::storage::backend::schema::merchant_gateway_account_sub_info::dsl;
use crate::types::merchant::merchant_gateway_account::{to_merchant_gw_acc_id, MerchantGwAccId};
use diesel::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct MerchantGatewayAccountSubInfo {
    pub id: MgasiPId,
    pub merchantGatewayAccountId: MerchantGwAccId,
    pub subInfoType: SubInfoType,
    pub subIdType: SubIdType,
    pub juspaySubAccountId: String,
    pub gatewaySubAccountId: String,
    pub disabled: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Ord, PartialOrd)]
pub struct MgasiPId {
    pub mgasiPId: i64,
}

pub fn to_mgasi_pid(id: i64) -> MgasiPId {
    MgasiPId { mgasiPId: id }
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubInfoType {
    SplitSettlement,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum SubIdType {
    MARKETPLACE,
    VENDOR,
}

pub fn text_to_sub_info_type(ctx: String) -> Result<SubInfoType, ApiError> {
    match ctx.as_str() {
        "SPLIT_SETTLEMENT" => Ok(SubInfoType::SplitSettlement),
        _ => Err(ApiError::ParsingError("Invalid Sub Info Type")),
    }
}

pub fn text_to_sub_id_type(ctx: String) -> Result<SubIdType, ApiError> {
    match ctx.as_str() {
        "MARKETPLACE" => Ok(SubIdType::MARKETPLACE),
        "VENDOR" => Ok(SubIdType::VENDOR),
        _ => Err(ApiError::ParsingError("Invalid Sub Id Type")),
    }
}

impl TryFrom<DBMerchantGatewayAccountSubInfo> for MerchantGatewayAccountSubInfo {
    type Error = ApiError;

    fn try_from(db_type: DBMerchantGatewayAccountSubInfo) -> Result<Self, ApiError> {
        Ok(Self {
            id: to_mgasi_pid(db_type.id),
            merchantGatewayAccountId: to_merchant_gw_acc_id(db_type.merchant_gateway_account_id),
            subInfoType: text_to_sub_info_type(db_type.sub_info_type)?,
            subIdType: text_to_sub_id_type(db_type.sub_id_type)?,
            juspaySubAccountId: db_type.juspay_sub_account_id,
            gatewaySubAccountId: db_type.gateway_sub_account_id,
            disabled: db_type.disabled.0,
        })
    }
}

pub async fn find_all_mgasi_by_maga_ids_db(
    mga_ids: &[MerchantGwAccId],
) -> Result<Vec<DBMerchantGatewayAccountSubInfo>, crate::generics::MeshError> {
    // Extract IDs from MerchantGwAccId objects
    let mga_id_values: Vec<i64> = mga_ids.iter().map(|id| id.merchantGwAccId).collect();
    let app_state = get_tenant_app_state().await;
    // Use Diesel's query builder to find all matching records
    DBMerchantGatewayAccountSubInfo::find_all(
        &app_state.db,
        dsl::merchant_gateway_account_id.eq_any(mga_id_values),
    )
    .await
}

pub async fn find_all_mgasi_by_maga_ids(
    mga_ids: &[MerchantGwAccId],
) -> Vec<MerchantGatewayAccountSubInfo> {
    // Call the database function and handle results
    match find_all_mgasi_by_maga_ids_db(mga_ids).await {
        Ok(db_results) => db_results
            .into_iter()
            .filter_map(|db_record| MerchantGatewayAccountSubInfo::try_from(db_record).ok())
            .collect(),
        Err(_) => Vec::new(), // Silently handle any errors by returning empty vec
    }
}

// #TOD Implement db calls

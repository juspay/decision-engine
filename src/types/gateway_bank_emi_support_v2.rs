use crate::app::get_tenant_app_state;
use crate::error::ApiError;
use crate::generics::Repository;
use crate::storage::types::GatewayBankEmiSupportV2 as DBGatewayBankEmiSupportV2;
use serde::{Deserialize, Serialize};
use std::string::String;
use std::vec::Vec;

use crate::storage::backend::schema::gateway_bank_emi_support_v2::dsl;
use diesel::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GbesPId {
    pub gbesPId: i64,
}

pub fn to_gbes_pid(id: i64) -> GbesPId {
    GbesPId { gbesPId: id }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatewayBankEmiSupportV2 {
    pub id: GbesPId,
    pub gateway: String,
    pub juspayBankCodeId: i64,
    pub scope: String,
    pub cardType: String,
    pub tenure: i32,
    pub metadata: Option<String>,
}

impl TryFrom<DBGatewayBankEmiSupportV2> for GatewayBankEmiSupportV2 {
    type Error = ApiError;

    fn try_from(db_gbes: DBGatewayBankEmiSupportV2) -> Result<Self, ApiError> {
        Ok(Self {
            id: to_gbes_pid(db_gbes.id),
            gateway: db_gbes.gateway,
            juspayBankCodeId: db_gbes.juspay_bank_code_id,
            scope: db_gbes.scope,
            cardType: db_gbes.card_type,
            tenure: db_gbes.tenure,
            metadata: db_gbes.metadata,
        })
    }
}

pub async fn get_gateway_bank_emi_support_v2_db(
    jbc_id: i64,
    gateway_strings: Vec<String>,
    scp: String,
    ct: String,
    ten: i32,
) -> Result<Vec<DBGatewayBankEmiSupportV2>, crate::generics::MeshError> {
    let app_state = get_tenant_app_state().await;

    // Use Diesel's query builder with multiple conditions
    DBGatewayBankEmiSupportV2::find_all(
        &app_state.db,
        dsl::juspay_bank_code_id
            .eq(jbc_id)
            .and(dsl::gateway.eq_any(gateway_strings))
            .and(dsl::scope.eq(scp))
            .and(dsl::card_type.eq(ct))
            .and(dsl::tenure.eq(ten)),
    )
    .await
}

// Domain-level function with error handling and conversion
pub async fn get_gateway_bank_emi_support_v2(
    jbc_id: i64,
    gws: Vec<String>,
    scp: String,
    ct: String,
    ten: i32,
) -> Vec<GatewayBankEmiSupportV2> {
    // Call the DB function and handle results
    match get_gateway_bank_emi_support_v2_db(jbc_id, gws, scp, ct, ten).await {
        Ok(db_results) => db_results
            .into_iter()
            .filter_map(|db_record| GatewayBankEmiSupportV2::try_from(db_record).ok())
            .collect(),
        Err(_) => Vec::new(), // Silently handle any errors by returning empty vec
    }
}

// #TOD implement db calls

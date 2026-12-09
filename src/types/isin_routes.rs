// use db::euler_mesh_impl::mesh_config;
// use db::mesh::internal::*;
use crate::app::get_tenant_app_state;
use crate::error::ApiError;
use crate::generics::Repository;
use crate::storage::backend::schema::isin_routes::dsl;
use crate::storage::types::IsinRoutes as DBIsinRoutes;
use crate::types::merchant::id::{merchant_id_to_text, to_merchant_id, MerchantId};
use diesel::*;
use serde::{Deserialize, Serialize};
use std::string::String;
use std::vec::Vec;
use time::PrimitiveDateTime;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsinRoutesPId {
    pub isinRoutesPId: i64,
}

pub fn to_isin_routes_pid(id: i64) -> IsinRoutesPId {
    IsinRoutesPId { isinRoutesPId: id }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IsinRoutes {
    pub id: IsinRoutesPId,
    pub isin: String,
    pub merchantId: MerchantId,
    pub preferredGateway: String,
    pub preferenceScore: f64,
    pub dateCreated: PrimitiveDateTime,
    pub lastUpdated: PrimitiveDateTime,
}

impl TryFrom<DBIsinRoutes> for IsinRoutes {
    type Error = ApiError;

    fn try_from(db_isin_routes: DBIsinRoutes) -> Result<Self, ApiError> {
        Ok(Self {
            id: to_isin_routes_pid(db_isin_routes.id),
            isin: db_isin_routes.isin,
            merchantId: to_merchant_id(db_isin_routes.merchant_id),
            preferredGateway: db_isin_routes.preferred_gateway,
            preferenceScore: db_isin_routes.preference_score,
            dateCreated: db_isin_routes.date_created,
            lastUpdated: db_isin_routes.last_updated,
        })
    }
}

pub async fn find_all_by_isin_and_merchant_id_db(
    isin_list: Vec<String>,
    mid: &MerchantId,
) -> Result<Vec<DBIsinRoutes>, crate::generics::MeshError> {
    // Convert MerchantId to String for database query
    let merchant_id_str = merchant_id_to_text(mid.clone());
    let app_state = get_tenant_app_state().await;
    // Use Diesel's query builder with multiple conditions
    DBIsinRoutes::find_all(
        &app_state.db,
        dsl::merchant_id
            .eq(merchant_id_str)
            .and(dsl::isin.eq_any(isin_list)),
    )
    .await
}

pub async fn find_all_by_isin_and_merchant_id(
    isin_list: Vec<String>,
    mid: &MerchantId,
) -> Vec<IsinRoutes> {
    // Call the database function and handle results
    match find_all_by_isin_and_merchant_id_db(isin_list, mid).await {
        Ok(db_results) => db_results
            .into_iter()
            .filter_map(|db_record| IsinRoutes::try_from(db_record).ok())
            .collect(),
        Err(_) => Vec::new(), // Silently handle any errors by returning empty vec
    }
}

// #TOD implement db calls

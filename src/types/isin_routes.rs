// use db::euler_mesh_impl::mesh_config;
// use db::mesh::internal::*;
use crate::error::ApiError;
use crate::storage::types::IsinRoutes as DBIsinRoutes;
use crate::types::merchant::id::{to_merchant_id, MerchantId};
use serde::{Deserialize, Serialize};
use std::string::String;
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

// #TOD implement db calls

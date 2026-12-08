use crate::app::get_tenant_app_state;
// use db::eulermeshimpl::mesh_config;
// use db::mesh::internal::*;
use crate::generics::Repository;
use crate::storage::types::Feature as DBFeature;
// use types::utils::dbconfig::get_euler_db_conf;
use crate::types::merchant::id::{merchant_id_to_text, to_merchant_id, MerchantId};
use diesel::dsl::sql;
use diesel::sql_types::Bool;

use crate::storage::backend::schema::feature::dsl;
use diesel::*;
use serde::{Deserialize, Serialize};
use std::clone::Clone;
use std::convert::From;
use std::fmt::Debug;
use std::option::Option;
use std::result::Result;
use std::string::String;

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct FeaturePId {
    #[cfg(feature = "mysql")]
    pub featurePId: i64,
    #[cfg(feature = "postgres")]
    pub featurePId: i32,
}

#[cfg(feature = "mysql")]
pub fn to_feature_pid(other_id: i64) -> FeaturePId {
    FeaturePId {
        featurePId: other_id,
    }
}

#[cfg(feature = "postgres")]
pub fn to_feature_pid(other_id: i32) -> FeaturePId {
    FeaturePId {
        featurePId: other_id,
    }
}

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct Feature {
    pub id: FeaturePId,
    pub enabled: bool,
    pub name: String,
    pub merchantId: Option<MerchantId>,
}

impl From<DBFeature> for Feature {
    fn from(value: DBFeature) -> Self {
        Self {
            id: to_feature_pid(value.id),
            enabled: value.enabled.0,
            name: value.name,
            merchantId: value.merchant_id.map(to_merchant_id),
        }
    }
}

// Generic Diesel Implementation
pub async fn get_feature_by_name(feature_name: &str) -> Option<Feature> {
    // Try to find the feature using diesel
    let app_state = get_tenant_app_state().await;
    match DBFeature::find_optional(&app_state.db, dsl::name.eq(feature_name.to_owned())).await {
        Ok(Some(db_feature)) => Some(db_feature.into()),
        Ok(None) => None,
        Err(_) => None, // Silently handle any errors by returning None
    }
}

pub async fn get_db_feature_enabled(
    feature_name: &str,
    mid: &MerchantId,
    enabled: bool,
) -> Result<Option<DBFeature>, crate::generics::MeshError> {
    // Convert MerchantId to String for database query
    let merchant_id_str = merchant_id_to_text(mid.clone());
    let app_state = get_tenant_app_state().await;
    // Use find_optional for diesel query
    DBFeature::find_optional(
        &app_state.db,
        dsl::name
            .eq(feature_name.to_owned())
            .and(dsl::merchant_id.eq(merchant_id_str))
            .and(sql::<Bool>(&format!("enabled = {}", enabled))),
    )
    .await
}

pub async fn get_feature_enabled(
    feature_name: &str,
    mid: &MerchantId,
    enabled: bool,
) -> Option<Feature> {
    match get_db_feature_enabled(feature_name, mid, enabled).await {
        Ok(Some(db_feature)) => Some(db_feature.into()),
        Ok(None) => None,
        Err(_) => None, // Silently handle any errors by returning None
    }
}

// #TOD implement db calls --done

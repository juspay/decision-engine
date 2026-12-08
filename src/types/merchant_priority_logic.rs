use crate::app::get_tenant_app_state;
use crate::generics::Repository;
use crate::storage::backend::schema::merchant_priority_logic::dsl;
use crate::storage::types::MerchantPriorityLogic as DBMerchantPriorityLogic;
use diesel::*;
use serde::{Deserialize, Serialize};
use std::option::Option;
use std::string::String;
use std::vec::Vec;
use time::PrimitiveDateTime;
// use types::utils::dbconfig as DBConf;
use crate::types::merchant::id::{to_merchant_pid, MerchantPId};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MerchantPriorityLogic {
    #[serde(rename = "version")]
    pub version: i64,
    #[serde(rename = "dateCreated")]
    pub dateCreated: PrimitiveDateTime,
    #[serde(rename = "lastUpdated")]
    pub lastUpdated: PrimitiveDateTime,
    #[serde(rename = "merchantAccountId")]
    pub merchantAccountId: MerchantPId,
    #[serde(rename = "status")]
    pub status: String,
    #[serde(rename = "priorityLogic")]
    pub priorityLogic: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: Option<String>,
    #[serde(rename = "description")]
    pub description: Option<String>,
    #[serde(rename = "priorityLogicRules")]
    pub priorityLogicRules: Option<String>,
    #[serde(rename = "isActiveLogic")]
    pub isActiveLogic: bool,
}

impl From<DBMerchantPriorityLogic> for MerchantPriorityLogic {
    fn from(db_type: DBMerchantPriorityLogic) -> Self {
        Self {
            version: db_type.version,
            dateCreated: db_type.date_created,
            lastUpdated: db_type.last_updated,
            merchantAccountId: to_merchant_pid(db_type.merchant_account_id),
            status: db_type.status,
            priorityLogic: db_type.priority_logic,
            id: db_type.id,
            name: db_type.name,
            description: db_type.description,
            priorityLogicRules: db_type.priority_logic_rules,
            isActiveLogic: db_type.is_active_logic.0,
        }
    }
}

// #TOD implement db calls

pub async fn find_all_priority_logic_by_merchant_pid(mpid: i64) -> Vec<MerchantPriorityLogic> {
    // Call the DB using Diesel's generic find all function
    let app_state = get_tenant_app_state().await;
    match DBMerchantPriorityLogic::find_all(&app_state.db, dsl::merchant_account_id.eq(mpid)).await
    {
        Ok(db_results) => db_results.into_iter().map(From::from).collect(),
        Err(_) => Vec::new(), // Silently handle any errors by returning an empty vector
    }
}

pub async fn find_priority_logic_by_id(mpl_id: String) -> Option<MerchantPriorityLogic> {
    // Perform the database query using Diesel
    let app_state = get_tenant_app_state().await;
    match DBMerchantPriorityLogic::find_optional(&app_state.db, dsl::id.eq(mpl_id)).await {
        Ok(Some(db_record)) => Some(MerchantPriorityLogic::from(db_record)),
        Ok(None) => None,
        Err(_) => None, // Silently handle any errors by returning None
    }
}

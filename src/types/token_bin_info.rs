use crate::app::get_tenant_app_state;
use crate::generics::Repository;
use crate::storage::backend::schema::token_bin_info::dsl;
use crate::storage::types::TokenBinInfo as DBTokenBinInfo;
use diesel::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TokenBinInfo {
    #[serde(rename = "tokenBin")]
    pub tokenBin: String,
    #[serde(rename = "cardBin")]
    pub cardBin: String,
    #[serde(rename = "provider")]
    pub provider: String,
}

impl From<DBTokenBinInfo> for TokenBinInfo {
    fn from(dbType: DBTokenBinInfo) -> Self {
        Self {
            tokenBin: dbType.token_bin,
            cardBin: dbType.card_bin,
            provider: dbType.provider,
        }
    }
}

// #TOD implement db calls

/// The rows for `token_bins`; `Err` when the database did not answer.
pub async fn find_all_by_token_bins(
    token_bins: Vec<String>,
) -> Result<Vec<TokenBinInfo>, crate::generics::MeshError> {
    let app_state = get_tenant_app_state().await;
    DBTokenBinInfo::find_all(&app_state.db, dsl::token_bin.eq_any(token_bins))
        .await
        .map(|db_results| db_results.into_iter().map(From::from).collect())
}

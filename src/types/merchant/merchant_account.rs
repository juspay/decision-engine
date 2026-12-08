use crate::generics::Repository;
use crate::utils::date_time;
use serde::{Deserialize, Serialize};
// use db::eulermeshimpl::{mesh_config, throw_missing_tenant_error, throw_tenant_mismatch_error, default_tenant_account_id};
// use db::mesh::internal::*;
use crate::error::ApiError;
use crate::storage::types::{
    BitBoolWrite, MerchantAccount as DBMerchantAccount, MerchantAccountNew, MerchantAccountUpdate,
};
// use types::utils::dbconfig::get_euler_db_conf;
// use types::locker::id::{LockerId, to_locker_id};
use crate::app::get_tenant_app_state;
use crate::redis::mem_cache::{service_config_ttl_ms, TypedCache};
use crate::types::merchant::id::{to_merchant_id, to_merchant_pid, MerchantId, MerchantPId};
// use juspay::extra::parsing::{Parsed, Step, around, defaulting, lift_pure, mandated, non_negative, parse_field, project};
// use juspay::extra::secret::SecretContext;
// use juspay::extra::nonemptytext::non_empty;
// use eulerhs::extra::combinators::to_domain_all;
// use eulerhs::language::{MonadFlow, log_error, throw_exception, get_option_local, TenantConfigObj, TenantConfig};
// use eulerhs::prelude::{bool, from_maybe, when};
use crate::storage::backend::schema::merchant_account::dsl;
use diesel::associations::HasTable;
use diesel::*;
use masking::Secret;
use std::cmp::PartialEq;
use std::fmt::Debug;
use std::option::Option;
use std::string::String;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnableTokenization {
    #[serde(rename = "enable_network_tokenization")]
    pub enable_network_tokenization: bool,
    #[serde(rename = "enable_issuer_tokenization")]
    pub enable_issuer_tokenization: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, crate::auth::MerchantScoped)]
pub struct MerchantAccount {
    // #[serde(rename = "id")]
    pub id: MerchantPId,
    // #[serde(rename = "merchantId")]
    #[merchant]
    pub merchantId: MerchantId,
    // #[serde(rename = "country")]
    pub country: Option<String>,
    // #[serde(rename = "gatewayDecidedByHealthEnabled")]
    pub gatewayDecidedByHealthEnabled: Option<bool>,
    // #[serde(rename = "gatewayPriority")]
    pub gatewayPriority: Option<String>,
    // #[serde(rename = "gatewayPriorityLogic")]
    pub gatewayPriorityLogic: String,
    // #[serde(rename = "useCodeForGatewayPriority")]
    pub useCodeForGatewayPriority: bool,
    // #[serde(rename = "internalHashKey")]
    pub internalHashKey: Option<Secret<String>>,
    // #[serde(rename = "lockerId")]
    // pub lockerId: Option<LockerId>,
    // #[serde(rename = "tokenLockerId")]
    // pub tokenLockerId: Option<String>,
    // #[serde(rename = "userId")]
    pub userId: Option<i64>,
    // #[serde(rename = "secondaryMerchantAccountId")]
    pub secondaryMerchantAccountId: Option<MerchantPId>,
    // #[serde(rename = "enableGatewayReferenceIdBasedRouting")]
    pub enableGatewayReferenceIdBasedRouting: Option<bool>,
    // #[serde(rename = "gatewaySuccessRateBasedDeciderInput")]
    pub gatewaySuccessRateBasedDeciderInput: String,
    // #[serde(rename = "internalMetadata")]
    pub internalMetadata: Option<String>,
    // #[serde(rename = "installmentEnabled")]
    pub installmentEnabled: Option<bool>,
    // #[serde(rename = "tenantAccountId")]
    pub tenantAccountId: Option<String>,
    // #[serde(rename = "priorityLogicConfig")]
    pub priorityLogicConfig: Option<String>,
    // #[serde(rename = "merchantCategoryCode")]
    pub merchantCategoryCode: Option<String>,
    /// The merchant this account is a sub-merchant of. `None` for a merchant, which is every account
    /// created before sub-merchants existed and every one synced from Hyperswitch.
    #[serde(default)]
    pub parentMerchantId: Option<String>,
}

impl Debug for MerchantAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MerchantAccount")
            .field("id", &self.id)
            .field("merchantId", &self.merchantId)
            .field("country", &self.country)
            .field(
                "gatewayDecidedByHealthEnabled",
                &self.gatewayDecidedByHealthEnabled,
            )
            .field("gatewayPriority", &self.gatewayPriority)
            .field("gatewayPriorityLogic", &self.gatewayPriorityLogic)
            .field("useCodeForGatewayPriority", &self.useCodeForGatewayPriority)
            .field("internalHashKey", &"[REDACTED]")
            .field("userId", &self.userId)
            .field("secondaryMerchantAccountId", &"[REDACTED]")
            .field(
                "enableGatewayReferenceIdBasedRouting",
                &self.enableGatewayReferenceIdBasedRouting,
            )
            .field(
                "gatewaySuccessRateBasedDeciderInput",
                &self.gatewaySuccessRateBasedDeciderInput,
            )
            .field("internalMetadata", &"[REDACTED]")
            .field("installmentEnabled", &self.installmentEnabled)
            .field("tenantAccountId", &"[REDACTED]")
            .field("priorityLogicConfig", &self.priorityLogicConfig)
            .field("merchantCategoryCode", &self.merchantCategoryCode)
            .field("parentMerchantId", &self.parentMerchantId)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, crate::auth::MerchantScoped)]
pub struct MerchantAccountCreateRequest {
    #[merchant]
    pub merchant_id: String,
    pub gateway_success_rate_based_decider_input: Option<String>,
    /// Creates the account as a sub-merchant of this merchant. Its members and API keys then reach it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_merchant_id: Option<String>,
}

impl TryFrom<MerchantAccountCreateRequest> for MerchantAccountNew {
    type Error = ApiError;

    fn try_from(value: MerchantAccountCreateRequest) -> Result<Self, ApiError> {
        Ok(Self {
            merchant_id: Some(value.merchant_id),
            merchant_name: None,
            date_created: date_time::now(),
            use_code_for_gateway_priority: BitBoolWrite(true),
            gateway_success_rate_based_decider_input: value
                .gateway_success_rate_based_decider_input,
            internal_metadata: None,
            enabled: BitBoolWrite(true),
            parent_merchant_id: value.parent_merchant_id,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MerchantAccountResponse {
    pub merchant_id: String,
    pub gateway_success_rate_based_decider_input: Option<String>,
    /// Where this scope sits in the Hyperswitch account tree, when it came from one. Absent for
    /// scopes created directly in Decision Engine, and for Hyperswitch profiles that have not
    /// been synced yet — so consumers must treat it as optional rather than assume a parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy: Option<super::hierarchy::Hierarchy>,
}

impl From<MerchantAccount> for MerchantAccountResponse {
    fn from(value: MerchantAccount) -> Self {
        Self {
            merchant_id: value.merchantId.0.clone(),
            gateway_success_rate_based_decider_input: Some(
                value.gatewaySuccessRateBasedDeciderInput.clone(),
            ),
            hierarchy: super::hierarchy::of_account(&value),
        }
    }
}
// The following functions are placeholders for the Haskell functions.
// They should be implemented as per the Rust project requirements.

impl TryFrom<DBMerchantAccount> for MerchantAccount {
    type Error = ApiError;

    fn try_from(value: DBMerchantAccount) -> Result<Self, ApiError> {
        Ok(Self {
            id: to_merchant_pid(value.id),
            merchantId: value
                .merchant_id
                .map(to_merchant_id)
                .ok_or(ApiError::ParsingError("Merchant Id Not Found"))?,
            country: value.country,
            gatewayDecidedByHealthEnabled: value.gateway_decided_by_health_enabled.map(|x| x.0),
            gatewayPriority: value.gateway_priority,
            gatewayPriorityLogic: value.gateway_priority_logic.unwrap_or("".to_string()),
            useCodeForGatewayPriority: value.use_code_for_gateway_priority.0,
            internalHashKey: value.internal_hash_key.map(Secret::new),
            userId: value.user_id,
            secondaryMerchantAccountId: value.secondary_merchant_account_id.map(to_merchant_pid),
            enableGatewayReferenceIdBasedRouting: value
                .enable_gateway_reference_id_based_routing
                .map(|f| f.0),
            gatewaySuccessRateBasedDeciderInput: value
                .gateway_success_rate_based_decider_input
                .unwrap_or("".to_string()),
            internalMetadata: value.internal_metadata,
            installmentEnabled: value.installment_enabled.map(|f| f.0),
            tenantAccountId: value.tenant_account_id,
            priorityLogicConfig: value.priority_logic_config,
            merchantCategoryCode: value.merchant_category_code,
            parentMerchantId: value.parent_merchant_id,
        })
    }
}

// pub fn compare_tenant_ids<T: MonadFlow>(
//     tenant_acct_id_from_req: String,
//     m_tenant_account_id_from_db: Option<String>,
//     m_id: String,
// ) -> T {
//     // Placeholder implementation
//     unimplemented!()
// }

// pub fn check_if_tenant_id_in_context_m<T: MonadFlow>(
//     either_macc_m: Result<Option<DB::MerchantAccount>, MeshError>,
// ) -> T {
//     // Placeholder implementation
//     unimplemented!()
// }

// pub fn get_tenant_account_id<T: MonadFlow>() -> T {
//     // Placeholder implementation
//     unimplemented!()
// }

// #TOD implement db calls

// pub fn get_by_merchant_id_db<T: MonadFlow>(
//     merchant_id: MerchantId,
// ) -> Result<Option<DB::MerchantAccount>, MeshError> {
//     // Placeholder implementation
//     unimplemented!()
// }

// pub fn load_merchant_by_merchant_id<T: MonadFlow>(
//     merchant_id: MerchantId,
// ) -> Option<MerchantAccount> {
//     // Placeholder implementation
//     unimplemented!()
// }

/// The account of a merchant the request is authorized for. `None` for one that was never created:
/// a service caller may name any merchant.
pub async fn load_authorized(
    merchant: &crate::auth::AuthorizedMerchant,
) -> Option<MerchantAccount> {
    load_merchant_by_merchant_id(merchant.as_str().to_string()).await
}

/// Merchant accounts this process loaded, by merchant id. Only found accounts are kept.
static MERCHANT_ACCOUNT_MEMORY: once_cell::sync::Lazy<TypedCache<MerchantAccount>> =
    once_cell::sync::Lazy::new(|| TypedCache::new(service_config_ttl_ms(), 50_000));

/// Drop this process's cached copy of a merchant account.
pub(crate) fn evict_cached(merchant_id: &str) {
    MERCHANT_ACCOUNT_MEMORY.remove(merchant_id);
}

/// Drop every merchant account this process holds.
pub(crate) fn clear_cached() {
    MERCHANT_ACCOUNT_MEMORY.clear();
}

/// Drop the cached account here and on every other pod.
async fn invalidate_cached(merchant_id: &str) {
    evict_cached(merchant_id);
    crate::redis::invalidation::publish(crate::redis::invalidation::CacheKind::MerchantAccount(
        merchant_id.to_string(),
    ))
    .await;
}

pub async fn load_merchant_by_merchant_id(merchant_id: String) -> Option<MerchantAccount> {
    MERCHANT_ACCOUNT_MEMORY
        .get_or_load(&merchant_id, || async {
            let app_state = get_tenant_app_state().await;
            DBMerchantAccount::find_optional(
                &app_state.db,
                dsl::merchant_id.eq(merchant_id.clone()),
            )
            .await
            .ok()
            .flatten()
            .and_then(|db_merchant| MerchantAccount::try_from(db_merchant).ok())
            .ok_or(())
        })
        .await
        .ok()
}

pub async fn insert_merchant_account<T>(
    value: T,
) -> error_stack::Result<(), crate::generics::MeshError>
where
    MerchantAccountNew: TryFrom<T>,
{
    // Perform the query using Diesel's find_all
    let app_state = get_tenant_app_state().await;

    let config =
        MerchantAccountNew::try_from(value).map_err(|_| crate::generics::MeshError::Others)?;

    crate::generics::generic_insert(&app_state.db, config).await?;

    Ok(())
}

pub async fn delete_merchant_account(
    merchant_id: String,
) -> Result<(), crate::generics::MeshError> {
    let app_state = get_tenant_app_state().await;

    let conn = &app_state.db.get_conn().await?;
    // Use Diesel's query builder with multiple conditions
    crate::generics::generic_delete::<<DBMerchantAccount as HasTable>::Table, _>(
        conn,
        dsl::merchant_id.eq(merchant_id.clone()),
    )
    .await?;

    invalidate_cached(&merchant_id).await;
    Ok(())
}

/// Every merchant account in the tenant. Used by the hierarchy reconcile report, which must
/// classify existing rows — including ones HS has never heard of — before any sync writes.
/// Not for request paths: this is a full read of the table.
pub async fn load_all_merchant_accounts() -> Result<Vec<MerchantAccount>, crate::generics::MeshError>
{
    let app_state = get_tenant_app_state().await;

    let db_results =
        DBMerchantAccount::find_all(&app_state.db, dsl::merchant_id.is_not_null()).await?;

    Ok(db_results
        .into_iter()
        .filter_map(|db_merchant| MerchantAccount::try_from(db_merchant).ok())
        .collect())
}

/// Writes ancestry onto a scope, preserving any other `internal_metadata` keys and evicting the
/// cached row so the next read serves the new tree. Touches no routing configuration.
pub async fn update_merchant_hierarchy(
    merchant_id: String,
    hierarchy: &super::hierarchy::Hierarchy,
) -> error_stack::Result<(), crate::generics::MeshError> {
    let app_state = get_tenant_app_state().await;

    // Read-modify-write so a sibling key written by another consumer survives the write.
    let existing =
        DBMerchantAccount::find_all(&app_state.db, dsl::merchant_id.eq(merchant_id.clone()))
            .await?
            .pop();

    let existing_metadata = existing.and_then(|account| account.internal_metadata);

    let internal_metadata =
        super::hierarchy::merge_into_metadata(existing_metadata.as_deref(), hierarchy)
            .map_err(|_| crate::generics::MeshError::Others)?;

    let values = crate::storage::types::MerchantAccountHierarchyUpdate {
        internal_metadata: Some(internal_metadata),
        merchant_name: hierarchy.profile_name.clone(),
    };

    let conn = &app_state.db.get_conn().await?;
    crate::generics::generic_update::<
        <DBMerchantAccount as HasTable>::Table,
        crate::storage::types::MerchantAccountHierarchyUpdate,
        _,
    >(conn, dsl::merchant_id.eq(merchant_id.clone()), values)
    .await?;

    invalidate_cached(&merchant_id).await;
    Ok(())
}

pub async fn update_merchant_account(
    merchant_id: String,
    value: Option<String>,
) -> error_stack::Result<(), crate::generics::MeshError> {
    let app_state = get_tenant_app_state().await;
    let values = MerchantAccountUpdate {
        gateway_success_rate_based_decider_input: value,
    };
    let conn = &app_state.db.get_conn().await?;
    crate::generics::generic_update::<
        <DBMerchantAccount as HasTable>::Table,
        MerchantAccountUpdate,
        _,
    >(conn, dsl::merchant_id.eq(merchant_id.clone()), values)
    .await?;
    invalidate_cached(&merchant_id).await;
    Ok(())
}

// These requests name no payment.
crate::impl_api_event_payload!(MerchantAccountCreateRequest);

//! Manual per-connector blended-fee overrides.
//!
//! When a merchant sets a blended fee for a connector, that flat `{pct_bps, fixed}` replaces the
//! learned PAR model for *every* EV calculation on that connector (see [`serving::lookup`], which
//! checks overrides first). This is the "contract-terms overlay" path from the architecture doc
//! §3.3/§6.1 — the way a connector with no ingested settlement report (e.g. Stripe) still gets a
//! cost so EV can rank it.
//!
//! Like connector credentials ([`super::creds`]), overrides live in the generic
//! `service_configuration` key-value store rather than a dedicated table. Two small indices make
//! listing cheap without scanning: a per-merchant list of connectors, and a global list of
//! merchants that have any override (so the periodic serving refresh can hydrate them all).

use serde::{Deserialize, Serialize};

use super::connector_records::{read_json, write_json, ConnectorRecords};
use super::types::IngestError;

/// A merchant-authored blended fee for one connector. `pct_bps` is the percentage rate in basis
/// points; `fixed` is the per-transaction flat fee (report currency units).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeeOverride {
    pub pct_bps: f64,
    pub fixed: f64,
    /// RFC3339 timestamp of the last edit (for the dashboard "edited …" line).
    pub updated_at: String,
}

/// The seven dimensions that identify one fitted cost segment (the display part of `cost_model`'s
/// cluster key, and the serving `fine_key`). Includes `variant` (card program/tier) so an override
/// targets exactly the product a merchant picked — two products in the same category are distinct
/// override targets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClusterDims {
    pub connector: String,
    pub card_network: String,
    pub variant: String,
    pub funding: String,
    pub issuer_country: String,
    pub currency: String,
    pub ic_category: String,
}

impl ClusterDims {
    /// Parse the `connector|network|variant|funding|issuer|currency|ic_category` key used on the wire
    /// (URL path). `ic_category` may legitimately be empty (flat-fee clusters), so we split on exactly
    /// the seven fields and allow a trailing empty last segment.
    pub fn from_key(key: &str) -> Option<Self> {
        let p: Vec<&str> = key.split('|').collect();
        if p.len() != 7 {
            return None;
        }
        Some(Self {
            connector: p[0].to_lowercase(),
            card_network: p[1].to_lowercase(),
            variant: p[2].to_lowercase(),
            funding: p[3].to_lowercase(),
            issuer_country: p[4].to_lowercase(),
            currency: p[5].to_lowercase(),
            ic_category: p[6].to_lowercase(),
        })
    }
}

/// A merchant-authored fee for one specific fitted cluster. Highest precedence at lookup (see
/// `serving::lookup`): cluster override > connector override > learned model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterOverride {
    #[serde(flatten)]
    pub dims: ClusterDims,
    pub pct_bps: f64,
    pub fixed: f64,
    pub updated_at: String,
}

/// Where connector overrides and their indices are stored.
pub(super) const FEE_OVERRIDES: ConnectorRecords = ConnectorRecords {
    record: "cost_fee_override",
    index: "cost_fee_override_index",
    // Also lists merchants with only cluster overrides, so the periodic (all-merchant) serving
    // refresh hydrates override-only merchants that never appear in ClickHouse.
    merchants: "cost_fee_override_merchants",
};

/// Per-merchant cluster overrides live in one JSON array (capped small — the dashboard only exposes
/// the top clusters), keyed by the cluster dims, so no per-cluster config key or index is needed.
fn cluster_overrides_name(merchant_id: &str) -> String {
    format!("cost_cluster_overrides::{merchant_id}")
}

/// The connectors a merchant has overrides for (from its index).
pub async fn list_connectors(
    merchant: &crate::auth::AuthorizedMerchant,
) -> Result<Vec<String>, IngestError> {
    FEE_OVERRIDES.connectors(merchant).await
}

/// All `(connector, override)` a merchant has configured.
pub async fn list(
    merchant: &crate::auth::AuthorizedMerchant,
) -> Result<Vec<(String, FeeOverride)>, IngestError> {
    FEE_OVERRIDES.list(merchant).await
}

/// Merchants that currently have at least one override (global index).
pub async fn list_merchants() -> Result<Vec<String>, IngestError> {
    FEE_OVERRIDES.merchants().await
}

/// The override for one `(merchant, connector)`, if set.
pub async fn get(
    merchant: &crate::auth::AuthorizedMerchant,
    connector: &str,
) -> Result<Option<FeeOverride>, IngestError> {
    FEE_OVERRIDES.get(merchant, connector).await
}

/// Upsert a merchant's blended-fee override for a connector, and record it in both indices.
pub async fn put(
    merchant: &crate::auth::AuthorizedMerchant,
    connector: &str,
    ov: &FeeOverride,
) -> Result<(), IngestError> {
    FEE_OVERRIDES.put(merchant, connector, ov).await
}

/// Remove a merchant's override for a connector; drops the merchant from the global index once it
/// has no overrides of *either* kind left, so the periodic refresh stops hydrating it.
pub async fn delete(
    merchant: &crate::auth::AuthorizedMerchant,
    connector: &str,
) -> Result<(), IngestError> {
    FEE_OVERRIDES.delete(merchant, connector).await?;
    prune_global_index(merchant).await
}

/// Drop a merchant from the global override index once it has neither a connector nor a cluster
/// override remaining.
async fn prune_global_index(merchant: &crate::auth::AuthorizedMerchant) -> Result<(), IngestError> {
    let merchant_id = merchant.as_str();
    let connectors = list_connectors(merchant).await?;
    let clusters = list_clusters(merchant).await?;
    if connectors.is_empty() && clusters.is_empty() {
        FEE_OVERRIDES.remove_merchant(merchant_id).await?;
    }
    Ok(())
}

// ── cluster overrides ─────────────────────────────────────────────────────────────────────────

/// A merchant's cluster overrides (identity is the dims).
pub async fn list_clusters(
    merchant: &crate::auth::AuthorizedMerchant,
) -> Result<Vec<ClusterOverride>, IngestError> {
    let merchant_id = merchant.as_str();
    Ok(
        read_json::<Vec<ClusterOverride>>(cluster_overrides_name(merchant_id))
            .await?
            .unwrap_or_default(),
    )
}

/// Upsert a cluster override (replaces any existing one with the same dims).
pub async fn put_cluster(
    merchant: &crate::auth::AuthorizedMerchant,
    ov: &ClusterOverride,
) -> Result<(), IngestError> {
    let merchant_id = merchant.as_str();
    let mut list = list_clusters(merchant).await?;
    list.retain(|c| c.dims != ov.dims);
    list.push(ov.clone());
    write_json(cluster_overrides_name(merchant_id), &list).await?;
    FEE_OVERRIDES.add_merchant(merchant_id).await?;
    Ok(())
}

/// Remove the cluster override matching `dims`; prunes the global index when nothing is left.
pub async fn delete_cluster(
    merchant: &crate::auth::AuthorizedMerchant,
    dims: &ClusterDims,
) -> Result<(), IngestError> {
    let merchant_id = merchant.as_str();
    let mut list = list_clusters(merchant).await?;
    let before = list.len();
    list.retain(|c| &c.dims != dims);
    if list.len() != before {
        write_json(cluster_overrides_name(merchant_id), &list).await?;
    }
    prune_global_index(merchant).await
}

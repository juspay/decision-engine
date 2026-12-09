//! Persistence for the invoice-derived cost add-on.
//!
//! Like the manual fee overrides ([`crate::cost_ingestion::overrides`]) — and for the same reasons
//! (it is one tiny row per `(merchant, connector)`, computed in Rust, layered at serving time) — the
//! add-on lives in the generic `service_configuration` key-value store, not a dedicated ClickHouse
//! table. Two indices keep listing cheap: a per-merchant connector list, and a global merchant list
//! so the periodic serving refresh can hydrate every merchant that has an add-on.
//!
//! The stored record keeps the invoice provenance (ref, subtotal, volume, period) alongside the
//! two served parameters so reconciliation ([`super::reconcile`]) and the dashboard can show *why*
//! the add-on is what it is, without re-parsing the invoice.

use serde::{Deserialize, Serialize};

use crate::cost_ingestion::connector_records::ConnectorRecords;
use crate::cost_ingestion::types::IngestError;

use super::types::{CostAddon, InvoiceSummary};

/// A stored invoice add-on: the two served parameters plus the provenance to reconcile/display it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredAddon {
    /// Amortized periodic-fee rate (bps) added to each learned cluster's `pct_bps`.
    pub pct_addon_bps: f64,
    /// Flat per-transaction fee (invoice currency) added to each learned cluster's `fixed`.
    pub fixed_addon: f64,
    /// Invoice number this add-on was derived from (idempotency / audit).
    pub invoice_ref: String,
    /// Invoice subtotal excluding taxes — the "true all-in cost" reconciliation ties back to.
    pub subtotal_ex_tax: Option<f64>,
    /// Card turnover the periodic fees were amortized over.
    pub card_volume: Option<f64>,
    /// Settled transaction count the flat fees were blended over.
    pub txn_count: Option<u64>,
    pub currency: String,
    pub period_start: Option<String>,
    pub period_end: Option<String>,
    /// RFC3339 timestamp of the last ingest (for the dashboard "updated …" line).
    pub updated_at: String,
}

impl StoredAddon {
    /// The served two-parameter view (what the serving overlay actually adds).
    pub fn addon(&self) -> CostAddon {
        CostAddon {
            pct_addon_bps: self.pct_addon_bps,
            fixed_addon: self.fixed_addon,
        }
    }

    /// Build from a computed add-on + the invoice summary + a timestamp (RFC3339, passed in because
    /// the wall clock is sourced by the caller).
    pub fn new(addon: CostAddon, summary: &InvoiceSummary, updated_at: String) -> Self {
        Self {
            pct_addon_bps: addon.pct_addon_bps,
            fixed_addon: addon.fixed_addon,
            invoice_ref: summary.invoice_ref.clone(),
            subtotal_ex_tax: summary.subtotal_ex_tax,
            card_volume: summary.card_volume,
            txn_count: summary.txn_count,
            currency: summary.currency.clone(),
            period_start: summary.period_start.map(|d| d.to_string()),
            period_end: summary.period_end.map(|d| d.to_string()),
            updated_at,
        }
    }
}

/// Where invoice add-ons and their indices are stored. The merchant list lets the periodic
/// (all-merchant) serving refresh hydrate add-on-only merchants (ones with no ClickHouse cost data yet).
pub(crate) const INVOICE_ADDONS: ConnectorRecords = ConnectorRecords {
    record: "cost_invoice_addon",
    index: "cost_invoice_addon_index",
    merchants: "cost_invoice_addon_merchants",
};

/// The connectors a merchant has an invoice add-on for.
pub async fn list_connectors(
    merchant: &crate::auth::AuthorizedMerchant,
) -> Result<Vec<String>, IngestError> {
    INVOICE_ADDONS.connectors(merchant).await
}

/// The add-on for one `(merchant, connector)`, if set.
pub async fn get(
    merchant: &crate::auth::AuthorizedMerchant,
    connector: &str,
) -> Result<Option<StoredAddon>, IngestError> {
    INVOICE_ADDONS.get(merchant, connector).await
}

/// All `(connector, add-on)` a merchant has.
pub async fn list(
    merchant: &crate::auth::AuthorizedMerchant,
) -> Result<Vec<(String, StoredAddon)>, IngestError> {
    INVOICE_ADDONS.list(merchant).await
}

/// Merchants that currently have at least one invoice add-on (global index).
pub async fn list_merchants() -> Result<Vec<String>, IngestError> {
    INVOICE_ADDONS.merchants().await
}

/// Upsert a merchant's invoice add-on for a connector, recording it in both indices.
pub async fn put(
    merchant: &crate::auth::AuthorizedMerchant,
    connector: &str,
    addon: &StoredAddon,
) -> Result<(), IngestError> {
    INVOICE_ADDONS
        .put(merchant, &connector.to_lowercase(), addon)
        .await
}

/// Remove a merchant's add-on for a connector; drops it from the global index once none remain.
pub async fn delete(
    merchant: &crate::auth::AuthorizedMerchant,
    connector: &str,
) -> Result<(), IngestError> {
    let remaining = INVOICE_ADDONS
        .delete(merchant, &connector.to_lowercase())
        .await?;
    if remaining == 0 {
        INVOICE_ADDONS.remove_merchant(merchant.as_str()).await?;
    }
    Ok(())
}

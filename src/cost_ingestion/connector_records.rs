//! Per-connector JSON records kept in the generic `service_configuration` key-value store, for the
//! manual fee overrides ([`super::overrides`]) and the invoice add-ons ([`super::invoice::store`]).
//!
//! Two indices make listing cheap without a scan: the connectors one merchant has a record for, and
//! the merchants that have any record, so the periodic serving refresh can hydrate every one of them.

use serde::{de::DeserializeOwned, Serialize};

use crate::types::service_configuration;

use super::types::IngestError;

/// One kind of per-connector record and its two indices, named by prefix.
pub(crate) struct ConnectorRecords {
    /// A record is stored as `<record>::<merchant>::<connector>`.
    pub record: &'static str,
    /// A merchant's connector index is stored as `<index>::<merchant>`.
    pub index: &'static str,
    /// The name of the list of merchants with at least one record.
    pub merchants: &'static str,
}

impl ConnectorRecords {
    fn record_name(&self, merchant_id: &str, connector: &str) -> String {
        format!("{}::{merchant_id}::{connector}", self.record)
    }

    fn index_name(&self, merchant_id: &str) -> String {
        format!("{}::{merchant_id}", self.index)
    }

    /// The connectors a merchant has a record for.
    pub async fn connectors(
        &self,
        merchant: &crate::auth::AuthorizedMerchant,
    ) -> Result<Vec<String>, IngestError> {
        read_list(self.index_name(merchant.as_str())).await
    }

    /// The record for one `(merchant, connector)`, if set.
    pub async fn get<T: DeserializeOwned>(
        &self,
        merchant: &crate::auth::AuthorizedMerchant,
        connector: &str,
    ) -> Result<Option<T>, IngestError> {
        read_json(self.record_name(merchant.as_str(), connector)).await
    }

    /// Every `(connector, record)` a merchant has.
    pub async fn list<T: DeserializeOwned>(
        &self,
        merchant: &crate::auth::AuthorizedMerchant,
    ) -> Result<Vec<(String, T)>, IngestError> {
        let connectors = self.connectors(merchant).await?;
        let mut out = Vec::with_capacity(connectors.len());
        for connector in connectors {
            if let Some(record) = self.get(merchant, &connector).await? {
                out.push((connector, record));
            }
        }
        Ok(out)
    }

    /// Merchants that currently have at least one record.
    pub async fn merchants(&self) -> Result<Vec<String>, IngestError> {
        read_list(self.merchants.to_string()).await
    }

    /// Upsert the record for a connector, and record it in both indices.
    pub async fn put<T: Serialize>(
        &self,
        merchant: &crate::auth::AuthorizedMerchant,
        connector: &str,
        record: &T,
    ) -> Result<(), IngestError> {
        let merchant_id = merchant.as_str();
        write_json(self.record_name(merchant_id, connector), record).await?;
        index_add(self.index_name(merchant_id), connector).await?;
        self.add_merchant(merchant_id).await
    }

    /// Remove the record for a connector and drop it from the merchant's index. Returns how many
    /// connectors the merchant still has a record for; the merchant list is left to the caller.
    pub async fn delete(
        &self,
        merchant: &crate::auth::AuthorizedMerchant,
        connector: &str,
    ) -> Result<usize, IngestError> {
        let merchant_id = merchant.as_str();
        service_configuration::delete_config(self.record_name(merchant_id, connector))
            .await
            .map_err(|e| IngestError::Storage(e.to_string()))?;
        index_remove(self.index_name(merchant_id), connector).await
    }

    /// Add a merchant to the merchant list (idempotent).
    pub async fn add_merchant(&self, merchant_id: &str) -> Result<(), IngestError> {
        index_add(self.merchants.to_string(), merchant_id).await
    }

    /// Drop a merchant from the merchant list.
    pub async fn remove_merchant(&self, merchant_id: &str) -> Result<(), IngestError> {
        index_remove(self.merchants.to_string(), merchant_id)
            .await
            .map(|_| ())
    }
}

pub(crate) async fn read_json<T: DeserializeOwned>(name: String) -> Result<Option<T>, IngestError> {
    let stored = service_configuration::find_config_by_name(name)
        .await
        .map_err(|e| IngestError::Storage(e.to_string()))?;
    match stored.and_then(|c| c.value) {
        Some(v) => serde_json::from_str(&v)
            .map(Some)
            .map_err(|e| IngestError::Storage(e.to_string())),
        None => Ok(None),
    }
}

pub(crate) async fn write_json<T: Serialize>(name: String, value: &T) -> Result<(), IngestError> {
    let serialized =
        serde_json::to_string(value).map_err(|e| IngestError::Storage(e.to_string()))?;
    service_configuration::upsert_config(name, Some(serialized))
        .await
        .map_err(|e| IngestError::Storage(e.to_string()))
}

async fn read_list(name: String) -> Result<Vec<String>, IngestError> {
    Ok(read_json::<Vec<String>>(name).await?.unwrap_or_default())
}

/// Add `item` to the JSON string-list at `name` (idempotent).
async fn index_add(name: String, item: &str) -> Result<(), IngestError> {
    let mut list = read_list(name.clone()).await?;
    if list.iter().any(|c| c == item) {
        return Ok(());
    }
    list.push(item.to_string());
    write_json(name, &list).await
}

/// Remove `item` from the JSON string-list at `name`; returns the remaining length.
async fn index_remove(name: String, item: &str) -> Result<usize, IngestError> {
    let mut list = read_list(name.clone()).await?;
    list.retain(|c| c != item);
    let remaining = list.len();
    write_json(name, &list).await?;
    Ok(remaining)
}

#[cfg(test)]
mod tests {
    /// The names are where existing records are stored, so they must never change.
    #[test]
    fn records_and_indices_keep_their_stored_names() {
        let fees = super::super::overrides::FEE_OVERRIDES;
        assert_eq!(
            fees.record_name("m1", "adyen"),
            "cost_fee_override::m1::adyen"
        );
        assert_eq!(fees.index_name("m1"), "cost_fee_override_index::m1");
        assert_eq!(fees.merchants, "cost_fee_override_merchants");

        let addons = super::super::invoice::store::INVOICE_ADDONS;
        assert_eq!(
            addons.record_name("m1", "adyen"),
            "cost_invoice_addon::m1::adyen"
        );
        assert_eq!(addons.index_name("m1"), "cost_invoice_addon_index::m1");
        assert_eq!(addons.merchants, "cost_invoice_addon_merchants");
    }
}

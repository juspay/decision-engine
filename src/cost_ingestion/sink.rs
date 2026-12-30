//! ClickHouse sink for aggregated settlement statistics.
//!
//! The app's analytics ClickHouse client is read-only (writes go via Kafka), so for this
//! once-daily batch we bulk-insert directly over HTTP with `FORMAT JSONEachRow`. The column list
//! omits `ingested_at` so its `DEFAULT now()` applies, and dates are plain "YYYY-MM-DD" strings —
//! sidestepping RowBinary/time-serde friction. Individual transactions are never written: the
//! pipeline aggregates a report into per-day sufficient statistics (see [`super::rollup`]) and this
//! sink writes those `cost_daily_stats` buckets. See `scratch/inhouse-cost-architecture.md` §7 and
//! `scratch/settlement-table-removal-worked-example.md`.

use std::sync::OnceLock;
use std::time::Duration;

use masking::PeekInterface;
use serde_json::json;

use crate::config::ClickHouseAnalyticsConfig;

use std::collections::HashMap;

use super::rollup::{BinProductMap, BinProductRow, DailyStatRow};
use super::types::IngestError;

const INSERT_TIMEOUT: Duration = Duration::from_secs(60);

/// Max buckets per INSERT request. A large or high-cardinality report (e.g. Braintree's free-text
/// `Interchange Description` → `ic_category`) can roll up into far more buckets than fit comfortably
/// in one HTTP body. Sending them all at once produced multi-MB requests that could exceed the ~30s
/// proxy timeout in front of ClickHouse and get the connection reset mid-send — surfacing as an
/// opaque transport error (`error sending request`) rather than a ClickHouse error. Chunking bounds
/// each request's size and duration; ~25k JSONEachRow rows is a few MB. Because `cost_daily_stats`
/// is a `ReplacingMergeTree` keyed by the bucket identity, splitting the buckets across requests is
/// safe: each bucket is still written exactly once.
const INSERT_CHUNK_ROWS: usize = 25_000;

/// Every column of the table. It has no DEFAULTs and ClickHouse fills a left-out column with the
/// type's zero value, so each one is written explicitly.
const COLUMNS: &str =
    "connector,account,merchant_id,transaction_date,ingestion_id,card_network,variant,funding,\
issuer_country,currency,interchange_category,payment_method,payment_method_type,bank,\
payment_method_product,channel,amount_band,transaction_count,gross_amount_sum,fee_amount_sum,\
gross_amount_squared_sum,gross_times_fee_sum,fee_amount_squared_sum,inverse_gross_sum,\
inverse_gross_squared_sum,fee_rate_sum,fee_over_gross_squared_sum,fee_rate_squared_sum,ingested_at";

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| super::ch_http::client(INSERT_TIMEOUT))
}

/// Bulk-insert one report's aggregated per-day buckets into `cost_daily_stats`, stamped with the
/// ingestion context. Each bucket's `transaction_date` is a transaction (booking) day.
/// `ingestion_id` ties every bucket to its `cost_ingestion` job so an ingestion can later be
/// deleted. A day re-delivered by a later report collapses onto the same key — the latest
/// `ingested_at` wins (see the table's `ReplacingMergeTree` in `035_cost_model.sh`). The buckets
/// are sent in bounded chunks (see [`INSERT_CHUNK_ROWS`]) so a large report stays within the
/// request budget. Returns the number of buckets written.
pub async fn insert_daily_stats(
    cfg: &ClickHouseAnalyticsConfig,
    connector: &str,
    account: &str,
    merchant_id: &str,
    ingestion_id: &str,
    rows: &[DailyStatRow],
) -> Result<usize, IngestError> {
    if rows.is_empty() {
        return Ok(0);
    }

    // Split into bounded requests so one big report can't exceed the proxy/ClickHouse request budget
    // (see [`INSERT_CHUNK_ROWS`]). Any chunk failing aborts the whole insert; the buckets already
    // written are harmless — a re-run overwrites them via the `ReplacingMergeTree` key.
    // One version stamp for the whole report, as unix seconds so the server timezone can't shift it
    let ingested_at = chrono::Utc::now().timestamp();
    for chunk in rows.chunks(INSERT_CHUNK_ROWS) {
        insert_chunk(
            cfg,
            connector,
            account,
            merchant_id,
            ingestion_id,
            ingested_at,
            chunk,
        )
        .await?;
    }
    Ok(rows.len())
}

/// Insert one bounded batch of buckets in a single `FORMAT JSONEachRow` request. Caller chunks.
async fn insert_chunk(
    cfg: &ClickHouseAnalyticsConfig,
    connector: &str,
    account: &str,
    merchant_id: &str,
    ingestion_id: &str,
    ingested_at: i64,
    rows: &[DailyStatRow],
) -> Result<(), IngestError> {
    let mut body = String::with_capacity(rows.len() * 256);
    for r in rows {
        let obj = json!({
            "connector": connector,
            "account": account,
            "merchant_id": merchant_id,
            "transaction_date": r.transaction_date.to_string(),
            "ingestion_id": ingestion_id,
            "card_network": r.card_network,
            "variant": r.variant,
            "funding": r.funding,
            "issuer_country": r.issuer_country,
            "currency": r.currency,
            "interchange_category": r.interchange_category,
            "payment_method": r.payment_method,
            "payment_method_type": r.payment_method_type,
            "bank": r.bank,
            "payment_method_product": r.payment_method_product,
            "channel": r.channel,
            "amount_band": r.amount_band,
            "transaction_count": r.transaction_count,
            "gross_amount_sum": r.gross_amount_sum,
            "fee_amount_sum": r.fee_amount_sum,
            "gross_amount_squared_sum": r.gross_amount_squared_sum,
            "gross_times_fee_sum": r.gross_times_fee_sum,
            "fee_amount_squared_sum": r.fee_amount_squared_sum,
            "inverse_gross_sum": r.inverse_gross_sum,
            "inverse_gross_squared_sum": r.inverse_gross_squared_sum,
            "fee_rate_sum": r.fee_rate_sum,
            "fee_over_gross_squared_sum": r.fee_over_gross_squared_sum,
            "fee_rate_squared_sum": r.fee_rate_squared_sum,
            "ingested_at": ingested_at,
        });
        body.push_str(
            &serde_json::to_string(&obj).map_err(|e| IngestError::Storage(e.to_string()))?,
        );
        body.push('\n');
    }

    let query = format!(
        "INSERT INTO {}.cost_daily_stats ({COLUMNS}) FORMAT JSONEachRow",
        cfg.database
    );
    let mut req = super::ch_http::post(client(), &cfg.url)
        .query(&[("query", query.as_str())])
        .body(body);
    if !cfg.user.is_empty() {
        req = req.basic_auth(&cfg.user, cfg.password.as_ref().map(|p| p.peek().clone()));
    }

    let resp = req
        .send()
        .await
        .map_err(|e| IngestError::Storage(e.to_string()))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(IngestError::Storage(format!(
            "clickhouse insert failed ({status}): {text}"
        )));
    }
    Ok(())
}

/// Column list for the global BIN → card-product table.
const BIN_COLUMNS: &str =
    "bin,card_network,issuer_country,funding,payment_method_product,transaction_count";

/// Insert this report's per-BIN card-product observations into the GLOBAL `cost_bin_product` map.
/// Unlike `cost_daily_stats`, this carries no (connector, account, merchant): a card's product is
/// universal (architecture §7), so every report's BINs merge into one global aggregate. The table
/// is a `SummingMergeTree(transaction_count)`, so re-inserting the same (bin, network, country,
/// funding) key simply accumulates support — there is no delete/replace to reconcile per ingestion.
pub async fn insert_bin_product(
    cfg: &ClickHouseAnalyticsConfig,
    rows: &[BinProductRow],
) -> Result<usize, IngestError> {
    if rows.is_empty() {
        return Ok(0);
    }
    for chunk in rows.chunks(INSERT_CHUNK_ROWS) {
        insert_bin_chunk(cfg, chunk).await?;
    }
    Ok(rows.len())
}

async fn insert_bin_chunk(
    cfg: &ClickHouseAnalyticsConfig,
    rows: &[BinProductRow],
) -> Result<(), IngestError> {
    let mut body = String::with_capacity(rows.len() * 96);
    for r in rows {
        let obj = json!({
            "bin": r.bin,
            "card_network": r.card_network,
            "issuer_country": r.issuer_country,
            "funding": r.funding,
            "payment_method_product": r.payment_method_product,
            "transaction_count": r.transaction_count,
        });
        body.push_str(
            &serde_json::to_string(&obj).map_err(|e| IngestError::Storage(e.to_string()))?,
        );
        body.push('\n');
    }

    let query = format!(
        "INSERT INTO {}.cost_bin_product ({BIN_COLUMNS}) FORMAT JSONEachRow",
        cfg.database
    );
    let mut req = super::ch_http::post(client(), &cfg.url)
        .query(&[("query", query.as_str())])
        .body(body);
    if !cfg.user.is_empty() {
        req = req.basic_auth(&cfg.user, cfg.password.as_ref().map(|p| p.peek().clone()));
    }

    let resp = req
        .send()
        .await
        .map_err(|e| IngestError::Storage(e.to_string()))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(IngestError::Storage(format!(
            "clickhouse bin insert failed ({status}): {text}"
        )));
    }
    Ok(())
}

/// Per-BIN DOMINANT card-product: sums support across all traffic, then picks the highest-support
/// rate tier for each 6-digit BIN. This is the map the rollup consults at ingest and serving loads
/// for decide-time resolution — one global read, no merchant/connector scope (a BIN's product is
/// universal). Returned as a shared `Arc` so it clones cheaply into the streaming accumulator.
const LOAD_BIN_PRODUCT_SQL: &str = "\
SELECT bin, argMax(cp, s) FROM (\
  SELECT bin, payment_method_product AS cp, sum(transaction_count) AS s \
  FROM {db}.cost_bin_product WHERE payment_method_product != '' \
  GROUP BY bin, payment_method_product\
) GROUP BY bin FORMAT TSV";

/// Load the global BIN → dominant-`payment_method_product` map. Empty map on any failure or on a
/// cold table — the caller (rollup / serving) then falls back to per-row rate / coarse blend, so
/// this never blocks ingest or decide.
pub async fn load_bin_product(cfg: &ClickHouseAnalyticsConfig) -> BinProductMap {
    let sql = LOAD_BIN_PRODUCT_SQL.replace("{db}", &cfg.database);
    let mut req = super::ch_http::post(client(), &cfg.url).body(sql);
    if !cfg.user.is_empty() {
        req = req.basic_auth(&cfg.user, cfg.password.as_ref().map(|p| p.peek().clone()));
    }
    let text = match req.send().await {
        Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
        Ok(r) => {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            crate::logger::warn!(
                tag = "cost_ingestion",
                "bin_product load failed ({status}): {body}"
            );
            return std::sync::Arc::new(HashMap::new());
        }
        Err(e) => {
            crate::logger::warn!(tag = "cost_ingestion", "bin_product load failed: {e}");
            return std::sync::Arc::new(HashMap::new());
        }
    };
    let mut map = HashMap::new();
    for line in text.lines() {
        let mut f = line.split('\t');
        let (Some(bin), Some(cp)) = (f.next(), f.next()) else {
            continue;
        };
        let (bin, cp) = (bin.trim(), cp.trim());
        if !bin.is_empty() && !cp.is_empty() {
            map.insert(bin.to_string(), cp.to_string());
        }
    }
    std::sync::Arc::new(map)
}

/// Delete the daily buckets an ingestion last wrote, identified by its `ingestion_id`, then the
/// caller refits so the served model reflects what remains. Because a day re-delivered by a later
/// report is owned by *that* job (it overwrote this one's bucket), deleting job X removes only the
/// days still attributable to X. Caveat of the per-day model: undoing a report that *superseded* an
/// earlier report's day drops that day until it is re-ingested — the raw-row era could resurrect it,
/// the object-storage replay layer (deferred) will restore that.
pub async fn delete_ingestion_rows(
    cfg: &ClickHouseAnalyticsConfig,
    connector: &str,
    account: &str,
    merchant_id: &str,
    ingestion_id: &str,
) -> Result<(), IngestError> {
    let sql = format!(
        "DELETE FROM {}.cost_daily_stats WHERE connector = {{connector:String}} \
         AND account = {{account:String}} AND merchant_id = {{merchant_id:String}} \
         AND ingestion_id = {{ingestion_id:String}}",
        cfg.database
    );
    let mut req = super::ch_http::post(client(), &cfg.url)
        .query(&[
            ("param_connector", connector),
            ("param_account", account),
            ("param_merchant_id", merchant_id),
            ("param_ingestion_id", ingestion_id),
        ])
        .body(sql);
    if !cfg.user.is_empty() {
        req = req.basic_auth(&cfg.user, cfg.password.as_ref().map(|p| p.peek().clone()));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| IngestError::Storage(e.to_string()))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(IngestError::Storage(format!(
            "clickhouse delete staging failed ({status}): {text}"
        )));
    }
    Ok(())
}

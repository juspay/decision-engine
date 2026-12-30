//! Streaming aggregation of a settlement report into per-day sufficient statistics.
//!
//! Individual transactions are never stored. As a report streams in (batch by batch, off the
//! connector parser), each fee-bearing transaction is folded into one bucket keyed by
//! `(cluster × transaction-day × amount-band × channel)`. A bucket accumulates the additive sums an
//! OLS fit needs — `n, Σx, Σy, Σx², Σxy, Σy²` and the reciprocal terms for the bps-RMSE /
//! NON_LINEAR check — so summing buckets over any window reconstructs the exact same line the raw
//! rows would give (see `scratch/settlement-table-removal-worked-example.md`).
//!
//! Amounts are converted to the currency's minor units before they are folded, so every stored sum
//! and the amount band are in minor units.
//!
//! Peak memory is O(distinct buckets) for one `(connector, account, merchant)` report — clusters ×
//! days × bands × channels, a few MB even for a multi-GB monthly file — not O(transactions).

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;

use super::types::{amount_band, minor_unit_scale, SettledFeeRow};

/// Global BIN → dominant `payment_method_product` map, canonical 6-digit BIN → interchange-rate
/// tier. Loaded from `cost_bin_product` before a report streams and consulted per row to stamp the
/// cluster's `payment_method_product`. Shared (`Arc`) so cloning it into the accumulator is cheap.
pub type BinProductMap = Arc<HashMap<String, String>>;

/// Guard only: rows with non-positive gross are skipped so the reciprocal terms (`1/gross`) can't
/// divide by zero. There is deliberately NO economic floor — a merchant's genuine small-ticket
/// business is never deleted. The fixed-fee-dominated region of each cluster is instead identified
/// per-cluster by the `a*` crossover at fit time (see `fit.rs`) and excluded from the
/// proportional-error grade, so sub-economic dust can't detonate `bps_rmse` — with no hardcoded,
/// currency-blind threshold anywhere.
const MIN_GROSS: f64 = 0.0;

/// Identity of one rollup bucket. `band`/`channel` are predictor features the fit sums away; the
/// rest is the fit's cluster key plus the transaction day.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BucketKey {
    txn_date: NaiveDate,
    card_network: String,
    variant: String,
    funding: String,
    issuer_country: String,
    currency: String,
    ic_category: String,
    payment_method: String,
    payment_method_type: String,
    bank: String,
    /// Resolved card-product tier — the issuer BIN's DOMINANT interchange rate (integer-bps string,
    /// `""` when blended/no-rate). Separates card products that share an `ic_category` but price at
    /// different rates (a fan). Resolved from the global BIN map (falling back to the row's own rate
    /// on a cold BIN) so the key is reproducible at decide time. See [`SettledFeeRow::ic_bps`].
    payment_method_product: String,
    channel: String,
    band: String,
}

/// Identity of one global BIN → card-product observation. Deliberately carries no merchant /
/// connector / day — a card's product is universal, so this aggregate is global (architecture §7).
/// `payment_method_product` is the interchange rate this transaction settled at (integer-bps
/// string, `""` when the row carried no rate); summed across all traffic, the dominant non-empty
/// rate per BIN becomes the tier the fit keys on. `funding` is carried alongside for the co-badge
/// resolver (Open Risk #4). `bin` is canonicalised to 6 digits ([`SettledFeeRow::bin_key`]) so it
/// matches the decide side.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BinKey {
    bin: String,
    card_network: String,
    issuer_country: String,
    funding: String,
    payment_method_product: String,
}

/// Additive sufficient statistics for the transactions in one bucket. Every field is a plain sum,
/// so merging two buckets (or summing across days at fit time) is field-wise addition. `x` is the
/// gross amount, `y` the fee and `u` is `1/x`, both amounts in minor units.
#[derive(Debug, Clone, Copy, Default)]
struct Stats {
    n: u64,
    sx: f64,
    sy: f64,
    sxx: f64,
    sxy: f64,
    syy: f64,
    su: f64,
    suu: f64,
    suy: f64,
    suuy: f64,
    syyuu: f64,
}

impl Stats {
    /// Fold one transaction (gross `x`, fee `y`) into the sums. Caller guarantees `x >= floor > 0`.
    fn add(&mut self, x: f64, y: f64) {
        let inv = 1.0 / x;
        let inv2 = inv * inv;
        self.n += 1;
        self.sx += x;
        self.sy += y;
        self.sxx += x * x;
        self.sxy += x * y;
        self.syy += y * y;
        self.su += inv;
        self.suu += inv2;
        self.suy += y * inv;
        self.suuy += y * inv2;
        self.syyuu += y * y * inv2;
    }
}

/// One fully-aggregated bucket, ready to insert into `cost_daily_stats`. Field names match the
/// table's columns and amounts are in minor units.
pub struct DailyStatRow {
    pub transaction_date: NaiveDate,
    pub card_network: String,
    pub variant: String,
    pub funding: String,
    pub issuer_country: String,
    pub currency: String,
    pub interchange_category: String,
    pub payment_method: String,
    pub payment_method_type: String,
    pub bank: String,
    pub payment_method_product: String,
    pub channel: String,
    pub amount_band: String,
    pub transaction_count: u64,
    pub gross_amount_sum: f64,
    pub fee_amount_sum: f64,
    pub gross_amount_squared_sum: f64,
    pub gross_times_fee_sum: f64,
    pub fee_amount_squared_sum: f64,
    pub inverse_gross_sum: f64,
    pub inverse_gross_squared_sum: f64,
    pub fee_rate_sum: f64,
    pub fee_over_gross_squared_sum: f64,
    pub fee_rate_squared_sum: f64,
}

/// One aggregated global BIN → card-product observation, ready to insert into `cost_bin_product`.
pub struct BinProductRow {
    pub bin: String,
    pub card_network: String,
    pub issuer_country: String,
    pub funding: String,
    pub payment_method_product: String,
    pub transaction_count: u64,
}

/// Accumulates a report's transactions into per-day sufficient statistics, and — in the same pass —
/// per-BIN card-product observations for the global `cost_bin_product` map.
#[derive(Default)]
pub struct RollupAccumulator {
    buckets: HashMap<BucketKey, Stats>,
    bins: HashMap<BinKey, u64>,
    /// Global BIN → dominant `payment_method_product`, loaded from `cost_bin_product` before the
    /// report streams. Empty on a cold start (first ever ingest), where each row falls back to its
    /// own rate.
    bin_product: BinProductMap,
}

impl RollupAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach the global BIN → dominant-`payment_method_product` map used to stamp each row's
    /// cluster `payment_method_product`. Builder form so the streaming pipeline can
    /// `new().with_bin_product(map)`; tests that don't exercise resolution keep the empty-map
    /// cold-start path.
    pub fn with_bin_product(mut self, bin_product: BinProductMap) -> Self {
        self.bin_product = bin_product;
        self
    }

    /// Resolve a row's cluster `payment_method_product`: the BIN's DOMINANT rate from the global
    /// map when known (stable across reports, consolidates a straddling BIN onto one tier), else
    /// the row's own published rate (so a cold BIN still splits the fan on the first ingest), else
    /// `""` (blended / no-rate → a single cluster). Keyed on the 6-digit BIN so ingest and decide
    /// agree.
    fn resolve_payment_method_product(&self, row: &SettledFeeRow) -> String {
        if !row.bin.is_empty() {
            if let Some(cp) = self
                .bin_product
                .get(&SettledFeeRow::bin_key(&row.bin))
                .filter(|s| !s.is_empty())
            {
                return cp.clone();
            }
        }
        row.ic_bps.clone()
    }

    /// Fold one transaction. Rows below the micro-amount floor (or with non-positive gross, which
    /// would make the reciprocal terms explode) are skipped — the same rows the fit/predictor
    /// filtered out at read time. `fallback_date` dates rows whose report carried no txn date.
    pub fn add_row(&mut self, row: &SettledFeeRow, fallback_date: NaiveDate) {
        // Fold the BIN observation first — a card's product doesn't depend on the amount, so we
        // capture it even for sub-floor rows (more BIN coverage). Recorded for every row with a PAN
        // (not only rate-bearing ones): the `funding` signal is valid even when the row carries no
        // rate (`payment_method_product` then `""`), and the rate reader filters those empties back
        // out.
        if !row.bin.is_empty() {
            let bkey = BinKey {
                bin: SettledFeeRow::bin_key(&row.bin),
                card_network: row.card_network.clone(),
                issuer_country: row.issuer_country.clone(),
                funding: row.funding.clone(),
                payment_method_product: row.ic_bps.clone(),
            };
            *self.bins.entry(bkey).or_default() += 1;
        }
        if row.gross.is_nan() || row.gross <= MIN_GROSS {
            return;
        }
        let scale = minor_unit_scale(&row.currency);
        let (gross, fee) = (row.gross * scale, row.total_fee * scale);
        let key = BucketKey {
            txn_date: row.txn_date.unwrap_or(fallback_date),
            card_network: row.card_network.clone(),
            variant: row.variant.clone(),
            funding: row.funding.clone(),
            issuer_country: row.issuer_country.clone(),
            currency: row.currency.clone(),
            ic_category: row.ic_category.clone(),
            payment_method: row.payment_method.clone(),
            payment_method_type: row.payment_method_type.clone(),
            bank: row.bank.clone(),
            payment_method_product: self.resolve_payment_method_product(row),
            channel: row.channel.clone(),
            band: amount_band(gross),
        };
        self.buckets.entry(key).or_default().add(gross, fee);
    }

    /// Number of distinct buckets accumulated (for capacity hints / diagnostics).
    pub fn len(&self) -> usize {
        self.buckets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }

    /// The per-BIN card-product observations gathered this report, for the global `cost_bin_product`
    /// map. Borrows (call before [`into_rows`] consumes the accumulator).
    pub fn bin_rows(&self) -> Vec<BinProductRow> {
        self.bins
            .iter()
            .map(|(k, &n)| BinProductRow {
                bin: k.bin.clone(),
                card_network: k.card_network.clone(),
                issuer_country: k.issuer_country.clone(),
                funding: k.funding.clone(),
                payment_method_product: k.payment_method_product.clone(),
                transaction_count: n,
            })
            .collect()
    }

    /// Drain into insertable rows. Consumes the accumulator.
    pub fn into_rows(self) -> Vec<DailyStatRow> {
        self.buckets
            .into_iter()
            .map(|(k, s)| DailyStatRow {
                transaction_date: k.txn_date,
                card_network: k.card_network,
                variant: k.variant,
                funding: k.funding,
                issuer_country: k.issuer_country,
                currency: k.currency,
                interchange_category: k.ic_category,
                payment_method: k.payment_method,
                payment_method_type: k.payment_method_type,
                bank: k.bank,
                payment_method_product: k.payment_method_product,
                channel: k.channel,
                amount_band: k.band,
                transaction_count: s.n,
                gross_amount_sum: s.sx,
                fee_amount_sum: s.sy,
                gross_amount_squared_sum: s.sxx,
                gross_times_fee_sum: s.sxy,
                fee_amount_squared_sum: s.syy,
                inverse_gross_sum: s.su,
                inverse_gross_squared_sum: s.suu,
                fee_rate_sum: s.suy,
                fee_over_gross_squared_sum: s.suuy,
                fee_rate_squared_sum: s.syyuu,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(gross: f64, fee: f64, date: &str) -> SettledFeeRow {
        SettledFeeRow {
            txn_ref: String::new(),
            card_network: "visa".into(),
            variant: "visacredit".into(),
            funding: "credit".into(),
            issuer_country: "GB".into(),
            currency: "GBP".into(),
            ic_category: "".into(),
            ic_bps: "".into(),
            txn_date: Some(NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap()),
            channel: "ecom".into(),
            gross,
            total_fee: fee,
            interchange: 0.0,
            scheme_fee: 0.0,
            markup: 0.0,
            commission: 0.0,
            bin: String::new(),
            payment_method: String::new(),
            payment_method_type: String::new(),
            bank: String::new(),
        }
    }

    #[test]
    fn skips_only_non_positive_gross() {
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        acc.add_row(&row(0.0, 0.5, "2026-06-28"), d); // gross 0 → skipped (1/x guard)
        assert!(acc.is_empty(), "non-positive gross makes no bucket");
        acc.add_row(&row(4.99, 0.5, "2026-06-28"), d); // genuine small ticket → KEPT, no floor
        assert!(
            !acc.is_empty(),
            "genuine small-ticket business is not deleted"
        );
    }

    #[test]
    fn matches_hand_computed_sums() {
        // The worked example's Upload A (Jun 28): (100,2.70),(200,5.20),(300,7.50).
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        for (g, f) in [(100.0, 2.70), (200.0, 5.20), (300.0, 7.50)] {
            acc.add_row(&row(g, f, "2026-06-28"), d);
        }
        // All three land in the same cluster/day; different bands, so expect per-band buckets that
        // sum back to the doc's totals, scaled to GBP pence.
        let rows = acc.into_rows();
        let n: u64 = rows.iter().map(|r| r.transaction_count).sum();
        let sx: f64 = rows.iter().map(|r| r.gross_amount_sum).sum();
        let sy: f64 = rows.iter().map(|r| r.fee_amount_sum).sum();
        let sxy: f64 = rows.iter().map(|r| r.gross_times_fee_sum).sum();
        let syy: f64 = rows.iter().map(|r| r.fee_amount_squared_sum).sum();
        let rate: f64 = rows.iter().map(|r| r.fee_rate_sum).sum();
        assert_eq!(n, 3);
        assert!((sx - 60_000.0).abs() < 1e-6);
        assert!((sy - 1_540.0).abs() < 1e-6);
        assert!((sxy - 35_600_000.0).abs() < 1e-3);
        assert!((syy - 905_800.0).abs() < 1e-3);
        assert!(
            (rate - (2.70 / 100.0 + 5.20 / 200.0 + 7.50 / 300.0)).abs() < 1e-12,
            "a fee rate has no unit"
        );
    }

    #[test]
    fn amounts_are_stored_in_the_currencys_minor_units() {
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        let mut yen = row(1000.0, 30.0, "2026-06-28");
        yen.currency = "JPY".into();
        let mut dinar = row(10.0, 0.25, "2026-06-28");
        dinar.currency = "KWD".into();
        acc.add_row(&yen, d);
        acc.add_row(&dinar, d);
        let mut rows = acc.into_rows();
        rows.sort_by(|a, b| a.currency.cmp(&b.currency));
        assert_eq!(
            (rows[0].gross_amount_sum, rows[0].fee_amount_sum),
            (1000.0, 30.0)
        );
        assert_eq!(rows[0].amount_band, "30", "1000 yen has no minor unit");
        assert_eq!(
            (rows[1].gross_amount_sum, rows[1].fee_amount_sum),
            (10_000.0, 250.0)
        );
        assert_eq!(rows[1].amount_band, "40", "10 KWD is 10000 fils");
    }

    /// A commercial-card row carrying a BIN and the interchange rate it settled at (`ic_bps`), as
    /// the rollup receives it — the (BIN, rate) pair that teaches the `cost_bin_product` map.
    fn card_row(gross: f64, bin: &str, ic_bps: &str) -> SettledFeeRow {
        SettledFeeRow {
            txn_ref: String::new(),
            card_network: "mc".into(),
            variant: "mccommercialdebit".into(),
            funding: "commercial".into(),
            issuer_country: "IT".into(),
            currency: "EUR".into(),
            ic_category: "Intra EEA Enhanced Electronic".into(),
            ic_bps: ic_bps.into(),
            txn_date: None,
            channel: "pos".into(),
            gross,
            total_fee: gross * 0.002,
            interchange: 0.0,
            scheme_fee: 0.0,
            markup: 0.0,
            commission: 0.0,
            bin: bin.into(),
            payment_method: String::new(),
            payment_method_type: String::new(),
            bank: String::new(),
        }
    }

    #[test]
    fn bin_observations_aggregate_support_per_rate() {
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        // Same BIN seen 3× settling at 135 bps, once at 180. Support accumulates per rate tier, so
        // the reader can later pick 135 as this BIN's dominant payment_method_product.
        acc.add_row(&card_row(50.0, "535563", "135"), d);
        acc.add_row(&card_row(80.0, "535563", "135"), d);
        acc.add_row(&card_row(120.0, "535563", "135"), d);
        acc.add_row(&card_row(200.0, "535563", "180"), d);
        let mut rows = acc.bin_rows();
        rows.sort_by_key(|r| std::cmp::Reverse(r.transaction_count));
        assert_eq!(rows.len(), 2, "one row per distinct (bin, rate) tier");
        assert_eq!(rows[0].bin, "535563");
        assert_eq!(
            (&*rows[0].payment_method_product, rows[0].transaction_count),
            ("135", 3)
        );
        assert_eq!(
            (&*rows[1].payment_method_product, rows[1].transaction_count),
            ("180", 1)
        );
    }

    #[test]
    fn bin_key_is_canonicalised_to_six_digits() {
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        // An 8-digit report PAN prefix and its 6-digit form are the SAME issuer BIN — both fold into
        // one observation keyed on the 6-digit denominator the decide side also reduces to.
        acc.add_row(&card_row(50.0, "53556301", "135"), d);
        acc.add_row(&card_row(50.0, "535563", "135"), d);
        let rows = acc.bin_rows();
        assert_eq!(rows.len(), 1, "8- and 6-digit forms collapse to one key");
        assert_eq!((&*rows[0].bin, rows[0].transaction_count), ("535563", 2));
    }

    #[test]
    fn bin_captured_even_when_gross_is_skipped() {
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        // gross 0 makes no fit bucket, but the card's rate observation is still valid.
        acc.add_row(&card_row(0.0, "513770", "180"), d);
        assert!(acc.is_empty(), "non-positive gross makes no fit bucket");
        let rows = acc.bin_rows();
        assert_eq!(rows.len(), 1, "but its BIN observation is still captured");
        assert_eq!(
            (
                &*rows[0].bin,
                &*rows[0].payment_method_product,
                rows[0].transaction_count
            ),
            ("513770", "180", 1)
        );
    }

    #[test]
    fn rows_without_a_pan_contribute_no_bin() {
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        acc.add_row(&card_row(50.0, "", "135"), d); // trimmed/tokenized report: no PAN
        assert!(acc.bin_rows().is_empty(), "no PAN ⇒ no BIN observation");
        assert!(!acc.is_empty(), "but the fit bucket is still recorded");
    }

    #[test]
    fn rateless_bin_row_still_records_funding_with_empty_product() {
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        // A BIN with no published rate carries no rate to learn, but its `funding` (from the
        // variant) is still a valid co-badge signal — recorded with an empty
        // payment_method_product, which the rate reader filters out but the funding reader keeps.
        acc.add_row(&card_row(50.0, "535563", ""), d);
        let rows = acc.bin_rows();
        assert_eq!(rows.len(), 1, "the funding observation is still captured");
        assert_eq!(
            (&*rows[0].funding, &*rows[0].payment_method_product),
            ("commercial", ""),
            "funding kept, payment_method_product empty"
        );
    }

    #[test]
    fn payment_method_product_falls_back_to_row_rate_on_a_cold_bin() {
        // Empty map (cold start): each row's cluster payment_method_product is its own published
        // rate, so the 135/180 fan splits on the very first ingest.
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let mut acc = RollupAccumulator::new();
        acc.add_row(&card_row(200.0, "535563", "135"), d);
        acc.add_row(&card_row(200.0, "549187", "180"), d);
        let mut products: Vec<String> = acc
            .into_rows()
            .into_iter()
            .map(|r| r.payment_method_product)
            .collect();
        products.sort();
        assert_eq!(products, vec!["135".to_string(), "180".to_string()]);
    }

    #[test]
    fn payment_method_product_prefers_the_maps_dominant_rate() {
        // The global map pins BIN 535563 to its dominant 135, even though THIS row settled at 180
        // (a straddling transaction) — consolidating the BIN's volume onto one tier at fit time.
        let d = NaiveDate::parse_from_str("2026-06-28", "%Y-%m-%d").unwrap();
        let map: BinProductMap =
            Arc::new(HashMap::from([("535563".to_string(), "135".to_string())]));
        let mut acc = RollupAccumulator::new().with_bin_product(map);
        acc.add_row(&card_row(200.0, "535563", "180"), d);
        let rows = acc.into_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].payment_method_product, "135",
            "map's dominant rate wins over the row's own"
        );
    }
}

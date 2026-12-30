//! Checkout.com `SettlementReportSource`.
//!
//! Port of Checkout.com's "Financial Actions" report onto the canonical [`SettledFeeRow`].
//! Everything Checkout-specific — report column labels, the fee decomposition, and the multi-row
//! grouping — is contained in this file; the queue, staging, fit, and serving never see it.
//!
//! Structural difference from the other connectors. Adyen/Braintree/Chase emit one
//! [`SettledFeeRow`] per CSV row. Checkout instead **fans one payment across many rows**, keyed by
//! `Payment ID` and split by `Action Type` × `Breakdown Type`.
//!
//! So `parse_rows` **groups by `Payment ID`** (an in-memory accumulator, O(distinct payments) —
//! fine for a daily report) and emits one aggregated row per captured payment after the scan.
//!
//! Fee model. Checkout runs both pricing models through the same report, distinguished by whether
//! `Interchange *` rows are present: interchange++ merchants get the pass-through itemized, blended
//! /premium merchants have it bundled into `Premium*` / `Blended*` rows. Both map cleanly:
//!   * `interchange` ← `Interchange *` (absent on blended pricing, and on three-party networks —
//!     Amex bills its acceptance cost as `AMEX DISCOUNT RATE`, a `Scheme Variable Fee`)
//!   * `scheme_fee`  ← `Scheme Fixed Fee` + `Scheme Variable Fee`
//!   * `commission`  ← every other fee breakdown (`Premium*`, `Blended*`, `Authorization Fixed Fee`,
//!     `Authentication Fixed Fee`, `Card Verification Fixed Fee`)
//!   * `markup` ← 0.0 (Checkout doesn't itemize one)
//!
//! and `total_fee = interchange + scheme_fee + commission`.
//!
//! Fee-completeness filter. A payment's interchange is billed when it **clears**, which is often a
//! day or two after its capture — so in a date-ranged report the payments near each edge have their
//! capture and their interchange in *different* files. A captured payment whose interchange hasn't
//! landed yet reads ~45% cheaper than it truly is (observed: 228 bps vs 417 bps on the same
//! merchant), and feeding both states into one `fee ~ gross` regression is far worse than feeding it
//! less data — the fitted line is then a slope between two different fee-completeness states, not a
//! price. So [`parse_rows`] drops a captured payment that is missing interchange **when this report
//! proves that network carries interchange for this merchant** (some other payment on the same
//! network has an `Interchange *` row). That evidence test is what keeps the filter from firing on
//! blended-pricing merchants (no interchange anywhere → nothing dropped) and on Amex (no interchange
//! on a three-party network → its payments are already complete).
//!
//! The mirror case — fee rows for a payment whose capture fell in an *earlier* window — is dropped
//! by the no-capture rule below; there is no gross to regress against.
//!
//! Gross and every fee are read from the **Holding Currency Amount** column. Checkout mixes
//! currencies within one payment (gross in the processing currency, fixed fees in the holding
//! currency), so only the holding-currency column is additive — mirroring Adyen's use of the
//! settlement-currency `(SC)` columns. Fee rows are negative in the report and are negated to a
//! positive cost magnitude; capture rows are already positive.
//!
//! Refund / Partial Refund / Void actions are skipped whole (a "captures only" filter, matching the
//! other connectors' sale-only filters). Auth-only / declined payments carry auth fees but no
//! capture, so they never reach a `gross` and are dropped — they can't feed the `fee ~ gross` fit.
//!
//! Webhook ingestion. Checkout pushes a [`report_generated`] event (configured via a
//! Dashboard/Workflow webhook) when a scheduled report is ready. `verify_and_parse_notification`
//! checks the `Cko-Signature` HMAC over the raw body, keeps only Financial Actions reports, and
//! extracts the `rpt_…` handle; `download_report` then fetches the report's CSV file(s) from the
//! Reports API (`GET /reports/{id}` → file ids → `GET /reports/{id}/files/{fileId}`) with the stored
//! secret key. The file endpoint redirects to a short-lived download location, which is fetched
//! without the key. Credentials are keyed by the report's Checkout **entity id** — `peek_account` reads
//! `data.account.entity_id` from the *unverified* body so the handler can load that account's key.
//!
//! [`report_generated`]: https://www.checkout.com/docs/developer-resources/event-notifications/event-types/report_generated

use super::common::{
    http_client, http_client_without_redirects, lenient_string, parse_notification_json, to_float,
};
use crate::cost_ingestion::card_network::network_key;
use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use axum::http::HeaderMap;
use bytes::Bytes;
use chrono::NaiveDate;
use masking::{PeekInterface, Secret};
use ring::hmac;
use serde::Deserialize;

use crate::cost_ingestion::connectors::csv_reader;
use crate::cost_ingestion::source::SettlementReportSource;
use crate::cost_ingestion::types::{
    ConnectorCreds, IngestError, ReportNotification, SettledFeeRow,
};

/// The `type` of the report-ready webhook event this connector handles.
const REPORT_GENERATED_EVENT: &str = "report_generated";

/// Production Reports API host; overridable via the credential blob for sandbox/regional hosts.
fn default_api_base() -> String {
    "https://api.checkout.com".to_string()
}

/// Report-download credentials, carried inside the opaque [`ConnectorCreds::download_auth`]. The
/// preferred form is a JSON blob `{"secret_key":"sk_…","api_base_url":"…"}`; a bare `sk_…` string is
/// also accepted and defaults `api_base_url` to production.
#[derive(Debug, Clone, Deserialize)]
struct CheckoutCreds {
    /// Checkout secret key (`sk_…`), sent as the `Authorization: Bearer` credential.
    secret_key: String,
    #[serde(default = "default_api_base")]
    api_base_url: String,
}

impl CheckoutCreds {
    fn parse(creds: &ConnectorCreds) -> Result<Self, IngestError> {
        let raw = creds.download_auth.peek();
        // JSON blob first; fall back to treating the whole value as a bare secret key.
        if let Ok(c) = serde_json::from_str::<Self>(raw) {
            if !c.secret_key.trim().is_empty() {
                return Ok(c);
            }
        }
        let key = raw.trim();
        if key.is_empty() {
            return Err(IngestError::MalformedNotification(
                "checkout download_auth: missing secret key".to_string(),
            ));
        }
        Ok(Self {
            secret_key: key.to_string(),
            api_base_url: default_api_base(),
        })
    }

    /// The API host without a trailing slash, so `format!("{base}/reports/…")` never double-slashes.
    fn base(&self) -> &str {
        self.api_base_url.trim_end_matches('/')
    }
}

/// The `Get report details` response — only the file list is read.
#[derive(Deserialize)]
struct ReportDetailsResponse {
    #[serde(default)]
    files: Vec<ReportFileRef>,
}

#[derive(Deserialize)]
struct ReportFileRef {
    #[serde(default)]
    id: String,
}

pub struct CheckoutReportSource;

impl CheckoutReportSource {
    pub fn new() -> Self {
        Self
    }
}

impl Default for CheckoutReportSource {
    fn default() -> Self {
        Self::new()
    }
}

/// Running aggregate for one `Payment ID` while scanning the report. Metadata is stamped from the
/// payment's capture row (authoritative and always present when we emit); fee components accumulate
/// across the payment's many rows.
#[derive(Default)]
struct PaymentAcc {
    txn_ref: String,
    card_network: String,
    funding: String,
    variant: String,
    issuer_country: String,
    currency: String,
    txn_date: Option<NaiveDate>,
    ic_category: String,
    gross: f64,
    interchange: f64,
    scheme_fee: f64,
    commission: f64,
    has_capture: bool,
}

impl PaymentAcc {
    /// Materialize the aggregate. Payments without a capture (auth-only/declined) have no gross and
    /// are dropped — they can't anchor the `fee ~ gross` regression.
    fn into_row(self) -> Option<SettledFeeRow> {
        if !self.has_capture {
            return None;
        }
        // `total_fee` is the report's own sum of this payment's fee rows. Interchange is itemized on
        // interchange++ pricing and simply 0 on blended, where it's already inside the bundled rows.
        let total_fee = self.interchange + self.scheme_fee + self.commission;
        Some(SettledFeeRow {
            txn_ref: self.txn_ref,
            card_network: self.card_network,
            variant: self.variant,
            funding: self.funding,
            issuer_country: self.issuer_country,
            currency: self.currency,
            // `Card Category` — "Consumer" / "Commercial". Coarse next to Adyen's full label
            // ("Visa UAE Consumer Credit Platinum") but it is the single biggest interchange split
            // there is: commercial cards are exempt from the EU/UK consumer caps and price far
            // higher, so averaging them into one cluster with consumer cards understates one and
            // overstates the other. `""` when the report omits the column.
            ic_category: self.ic_category,
            // An amount, not a published rate; deriving a rate from it would be a per-txn effective
            // rate, not the scheme's rate card, so it can't train the per-BIN product map.
            ic_bps: String::new(),
            txn_date: self.txn_date,
            // Checkout is card-not-present online acceptance; no terminal id in the report.
            channel: "ecom".to_string(),
            gross: self.gross,
            total_fee,
            interchange: self.interchange,
            scheme_fee: self.scheme_fee,
            markup: 0.0,
            commission: self.commission,
            // Checkout's blended report carries no PAN, so no BIN observation.
            bin: String::new(),
            payment_method: String::new(),
            payment_method_type: String::new(),
            bank: String::new(),
        })
    }
}

#[async_trait]
impl SettlementReportSource for CheckoutReportSource {
    fn connector(&self) -> &'static str {
        "checkout"
    }

    fn peek_account(&self, raw_body: &[u8]) -> Result<String, IngestError> {
        let event = parse_event(raw_body)?;
        account_id(&event).ok_or_else(|| {
            IngestError::MalformedNotification("missing data.account.entity_id".to_string())
        })
    }

    fn verify_and_parse_notification(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        secret: &Secret<String>,
    ) -> Result<ReportNotification, IngestError> {
        // Checkout signs the raw body with HMAC-SHA256 under the webhook signature key and sends the
        // hex-encoded digest in `Cko-Signature`. Verify before trusting any field of the payload.
        let provided = headers
            .get("cko-signature")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| {
                IngestError::MalformedNotification("missing Cko-Signature header".to_string())
            })?;
        if !verify_signature(raw_body, provided, secret.peek()) {
            return Err(IngestError::SignatureMismatch);
        }

        let event = parse_event(raw_body)?;

        let event_type = event.event_type.as_deref().unwrap_or_default();
        if event_type != REPORT_GENERATED_EVENT {
            return Err(IngestError::MalformedNotification(format!(
                "unexpected event type '{event_type}', expected {REPORT_GENERATED_EVENT}"
            )));
        }

        let data = event
            .data
            .as_ref()
            .ok_or_else(|| IngestError::MalformedNotification("missing data".to_string()))?;

        // Only the Financial Actions report matches this connector's parser; any other scheduled
        // report shares the webhook but not the columns, so reject it rather than enqueue a job the
        // worker could only fail to parse.
        let report_type = data.report_type.as_deref().unwrap_or_default();
        if !is_financial_actions_report(report_type) {
            return Err(IngestError::MalformedNotification(format!(
                "unsupported report_type '{report_type}' (checkout connector ingests Financial Actions only)"
            )));
        }

        // `report_id` (`rpt_…`) is the download handle passed back to `download_report`.
        let report_ref = data.report_id.clone().unwrap_or_default();
        if report_ref.is_empty() {
            return Err(IngestError::MalformedNotification(
                "missing data.report_id".to_string(),
            ));
        }

        // The event id (`evt_…`) is the queue's replay-idempotency key; fall back to the report id.
        let notification_id = event
            .id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| report_ref.clone());

        let report_date = event
            .created_on
            .as_deref()
            .and_then(|d| d.get(0..10))
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());

        let account = account_id(&event).unwrap_or_default();

        Ok(ReportNotification {
            notification_id,
            report_ref,
            report_date,
            account,
        })
    }

    async fn download_report(
        &self,
        creds: &ConnectorCreds,
        note: &ReportNotification,
    ) -> Result<Bytes, IngestError> {
        let cko = CheckoutCreds::parse(creds)?;
        let report_id = note.report_ref.trim();
        if !is_checkout_id(report_id, REPORT_ID_PREFIX) {
            return Err(IngestError::Download(
                "checkout: report id is not a Checkout report id".to_string(),
            ));
        }

        // 1. Get report details → the file ids that make up this report. Answered directly, so a
        // redirect here is an error rather than something to follow with the secret key attached.
        let details_url = format!("{}/reports/{}", cko.base(), report_id);
        let resp = http_client_without_redirects()
            .get(&details_url)
            .bearer_auth(&cko.secret_key)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| IngestError::Download(format!("checkout report details: {e}")))?;
        if !resp.status().is_success() {
            return Err(IngestError::Download(format!(
                "checkout report details status {}",
                resp.status()
            )));
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| IngestError::Download(e.to_string()))?;
        let details: ReportDetailsResponse = serde_json::from_slice(&body)
            .map_err(|e| IngestError::Download(format!("checkout report details parse: {e}")))?;
        let file_ids: Vec<&str> = details
            .files
            .iter()
            .map(|f| f.id.trim())
            .filter(|id| !id.is_empty())
            .collect();
        if file_ids.is_empty() {
            return Err(IngestError::Download(
                "checkout report has no files".to_string(),
            ));
        }
        if !file_ids.iter().all(|id| is_checkout_id(id, FILE_ID_PREFIX)) {
            return Err(IngestError::Download(
                "checkout report lists a file id that is not a Checkout file id".to_string(),
            ));
        }

        // 2. Download each CSV file. A report over 1M rows is split across files, each carrying its
        // own header; concatenate them into one CSV, dropping the repeated header of every file
        // after the first so the shared CSV parser sees a single header + all rows.
        let mut out: Vec<u8> = Vec::new();
        for (i, file_id) in file_ids.iter().enumerate() {
            let file_url = format!("{}/reports/{}/files/{}", cko.base(), report_id, file_id);
            let bytes = fetch_report_file(&cko, &file_url).await?;
            if i == 0 {
                out.extend_from_slice(&bytes);
            } else {
                if !out.is_empty() && !out.ends_with(b"\n") {
                    out.push(b'\n');
                }
                out.extend_from_slice(strip_header(&bytes));
            }
        }
        Ok(Bytes::from(out))
    }

    /// One payment fans across a capture line plus its fee lines, which are accumulated and flushed
    /// at EOF — so a partially-read report ends with an incomplete payment.
    fn groups_rows(&self) -> bool {
        true
    }

    fn parse_rows(
        &self,
        reader: Box<dyn std::io::Read + Send>,
        mapping: &crate::cost_ingestion::mapping::ColumnMapping,
        on_row: &mut dyn FnMut(SettledFeeRow) -> Result<(), IngestError>,
    ) -> Result<(), IngestError> {
        // Resolved column indices for one report. Field order can drift between report versions, so
        // never index positionally.
        struct Cols {
            payment_id: usize,
            action_type: usize,
            breakdown_type: usize,
            holding_currency: usize,
            holding_amount: usize,
            payment_method: usize,
            card_type: usize,
            /// Optional: older report versions may omit it, and a merchant on a mapping that
            /// doesn't name it must keep ingesting rather than fail on a column we can live without.
            card_category: Option<usize>,
            issuer_country: usize,
            processed_on: usize,
        }

        // One payment fans across many rows, so we accumulate rather than emit per row. Bounded by
        // the distinct-payment count (hundreds/thousands in a daily report), not the row count.
        let mut acc: HashMap<String, PaymentAcc> = HashMap::new();

        // `parse` emits per row; we never emit mid-scan (map_row always returns `Ok(None)`) and
        // instead fold into `acc`, so its `on_row` is a discard. The real `on_row` runs after.
        let mut discard = |_row: SettledFeeRow| -> Result<(), IngestError> { Ok(()) };
        csv_reader::parse(
            reader,
            mapping,
            |h| {
                Ok(Cols {
                    payment_id: h.require("Payment ID")?,
                    action_type: h.require("Action Type")?,
                    breakdown_type: h.require("Breakdown Type")?,
                    holding_currency: h.require("Holding Currency")?,
                    holding_amount: h.require("Holding Currency Amount")?,
                    payment_method: h.require("Payment Method")?,
                    card_type: h.require("Card Type")?,
                    card_category: h.index("Card Category"),
                    issuer_country: h.require("Issuer Country")?,
                    processed_on: h.require("Processed On")?,
                })
            },
            |c, row| {
                // Skip the refund/void side entirely — their signed amounts would distort the
                // gross→fee regression (mirrors the other connectors' sale-only filter).
                let action = row.get(c.action_type).trim().to_lowercase();
                if matches!(action.as_str(), "refund" | "partial refund" | "void") {
                    return Ok(None);
                }
                let pid = row.get(c.payment_id).trim();
                if pid.is_empty() {
                    return Ok(None);
                }

                let breakdown = row.get(c.breakdown_type).trim().to_lowercase();
                let amount = to_float(row.get(c.holding_amount));
                let entry = acc.entry(pid.to_string()).or_default();

                if matches!(breakdown.as_str(), "capture" | "partial capture") {
                    // The money-movement line: gross (positive). Sum handles partial captures.
                    entry.gross += amount;
                    entry.has_capture = true;
                    // Stamp metadata from the capture row (authoritative, always present here).
                    entry.txn_ref = pid.to_string();
                    let network = network_key(row.get(c.payment_method));
                    let funding = funding_from_card_type(row.get(c.card_type));
                    entry.variant = build_variant(&network, &funding);
                    entry.card_network = network;
                    entry.funding = funding;
                    entry.issuer_country = row.get(c.issuer_country).trim().to_string();
                    entry.currency = row.get(c.holding_currency).trim().to_string();
                    entry.ic_category = normalize_card_category(row.get_opt(c.card_category));
                    entry.txn_date = parse_date(row.get(c.processed_on));
                } else if breakdown.starts_with("interchange") {
                    // `Interchange Fixed Fee` — the issuer pass-through, itemized on interchange++
                    // pricing. Kept separate from `commission` (Checkout's own take) so the
                    // shared-interchange vs per-connector-markup model stays computable.
                    entry.interchange += -amount;
                } else if breakdown.starts_with("scheme ") {
                    // `Scheme Fixed Fee` / `Scheme Variable Fee` — the card-scheme pass-through.
                    entry.scheme_fee += -amount;
                } else {
                    // Every other fee breakdown (Premium/Blended, auth, authentication, card
                    // verification) is Checkout's bundled processor take.
                    entry.commission += -amount;
                }
                Ok(None)
            },
            &mut discard,
        )?;

        // Networks this report PROVES carry itemized interchange for this merchant — some captured
        // payment on the network has an `Interchange *` row. Only these are held to the completeness
        // test below, so blended pricing (no interchange anywhere) and three-party networks (Amex,
        // whose acceptance cost is a scheme-fee discount rate) are exempt without a hardcoded list.
        // Owned, so the flush below can consume `acc`.
        let interchange_networks: HashSet<String> = acc
            .values()
            .filter(|p| p.has_capture && p.interchange > 0.0 && !p.card_network.is_empty())
            .map(|p| p.card_network.clone())
            .collect();

        // Flush: one aggregated row per captured payment, minus the fee-incomplete ones.
        let mut incomplete = 0usize;
        for (_pid, payment) in acc {
            if payment.has_capture
                && payment.interchange <= 0.0
                && interchange_networks.contains(&payment.card_network)
            {
                incomplete += 1;
                continue;
            }
            if let Some(row) = payment.into_row() {
                on_row(row)?;
            }
        }
        if incomplete > 0 {
            // Not an error: it's the expected shape of a date-ranged report's edges. Logged because
            // it's otherwise invisible — the ingestion's staged-row count just comes out lower.
            crate::logger::warn!(
                tag = "cost_ingest",
                "checkout: dropped {incomplete} captured payment(s) whose interchange has not been \
                 billed yet (clearing falls outside this report window); their cost would read low"
            );
        }
        Ok(())
    }
}

/// The webhook event fields this connector reads; everything else in the payload is skipped while
/// parsing.
#[derive(Debug, Deserialize)]
struct WebhookEvent {
    #[serde(default, deserialize_with = "lenient_string")]
    id: Option<String>,
    #[serde(rename = "type", default, deserialize_with = "lenient_string")]
    event_type: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    created_on: Option<String>,
    #[serde(default)]
    data: Option<EventData>,
}

#[derive(Debug, Deserialize)]
struct EventData {
    #[serde(default, deserialize_with = "lenient_string")]
    report_type: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    report_id: Option<String>,
    #[serde(default)]
    account: Option<EventAccount>,
}

#[derive(Debug, Deserialize)]
struct EventAccount {
    #[serde(default, deserialize_with = "lenient_string")]
    entity_id: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    client_id: Option<String>,
}

/// Parse the webhook body into a [`WebhookEvent`], or a typed error.
fn parse_event(raw_body: &[u8]) -> Result<WebhookEvent, IngestError> {
    parse_notification_json(raw_body)
}

/// The Checkout account the report relates to: the entity id (`ent_…`), falling back to the client
/// id (`cli_…`). This is the value stored as the credential `account`, so the webhook handler can
/// load the right signing key and merchant from the *unverified* body.
fn account_id(event: &WebhookEvent) -> Option<String> {
    let account = event.data.as_ref()?.account.as_ref()?;
    [&account.entity_id, &account.client_id]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty())
        .cloned()
}

/// Whether `report_type` is one of the Financial Actions reports this connector's parser handles
/// (by date range or by payout id — same columns). Compared case-insensitively for safety.
fn is_financial_actions_report(report_type: &str) -> bool {
    let t = report_type.trim();
    t.eq_ignore_ascii_case("FinancialActions") || t.eq_ignore_ascii_case("FinancialActionsByPayout")
}

/// Verify Checkout's `Cko-Signature`: hex-encoded HMAC-SHA256 of the raw body, keyed by the webhook
/// signature key (used as raw UTF-8 bytes). Compared in constant time; the provided value is
/// lowercased first because Checkout emits lowercase hex.
fn verify_signature(raw_body: &[u8], provided_hex: &str, key: &str) -> bool {
    let mac = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let tag = hmac::sign(&mac, raw_body);
    let expected = hex_encode(tag.as_ref());
    let provided = provided_hex.trim().to_ascii_lowercase();
    ring::constant_time::verify_slices_are_equal(expected.as_bytes(), provided.as_bytes()).is_ok()
}

/// Lowercase hex encoding (Base16) of a byte slice.
fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap());
        s.push(char::from_digit((b & 0x0f) as u32, 16).unwrap());
    }
    s
}

const REPORT_ID_PREFIX: &str = "rpt_";
const FILE_ID_PREFIX: &str = "file_";

/// Whether `id` has the shape of a Checkout id: `prefix` followed by 26 word characters
/// (`rpt_lmmldzousk7etoqijqundqexa4`). Only such ids are placed in a Reports API path.
fn is_checkout_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|rest| {
        rest.len() == 26 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// Fetch one report file. `Get report file` answers with a redirect to a short-lived download
/// location; that location is fetched without the secret key, which only the Reports API receives.
/// A redirect from an https API host must stay on https.
async fn fetch_report_file(cko: &CheckoutCreds, file_url: &str) -> Result<Bytes, IngestError> {
    let resp = http_client_without_redirects()
        .get(file_url)
        .bearer_auth(&cko.secret_key)
        .header("Accept", "text/csv")
        .send()
        .await
        .map_err(|e| IngestError::Download(format!("checkout report file: {e}")))?;

    let resp = if resp.status().is_redirection() {
        let location = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| {
                IngestError::Download("checkout report file redirect has no location".to_string())
            })?;
        let target = resp.url().join(location).map_err(|e| {
            IngestError::Download(format!("checkout report file redirect location: {e}"))
        })?;
        if resp.url().scheme() == "https" && target.scheme() != "https" {
            return Err(IngestError::Download(
                "checkout report file redirect leaves https".to_string(),
            ));
        }
        http_client()
            .get(target)
            .send()
            .await
            .map_err(|e| IngestError::Download(format!("checkout report file download: {e}")))?
    } else {
        resp
    };

    if !resp.status().is_success() {
        return Err(IngestError::Download(format!(
            "checkout report file status {}",
            resp.status()
        )));
    }
    resp.bytes()
        .await
        .map_err(|e| IngestError::Download(e.to_string()))
}

/// Drop the leading header line (up to and including the first newline) of a split report file, so
/// only the first file's header survives concatenation. An input with no newline is all-header (no
/// data rows) and yields an empty slice.
fn strip_header(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == b'\n') {
        Some(i) => &bytes[i + 1..],
        None => &[],
    }
}

/// Map Checkout's `Card Type` (`Credit` / `Debit` / blank) onto the canonical funding bucket.
fn funding_from_card_type(card_type: &str) -> String {
    match card_type.trim().to_lowercase().as_str() {
        "debit" => "debit".to_string(),
        "credit" => "credit".to_string(),
        _ => String::new(),
    }
}

/// Synthesize a `variant` cluster key. Checkout's report carries no scheme tier, so use
/// `{network}{funding}` (e.g. `visacredit`); mirrors Braintree's card path.
///
/// `Card Category` is deliberately NOT folded in here, even though `{network}{program}{funding}` is
/// the shape Adyen produces. `variant` is reconstructed at decide time by
/// [`crate::cost_ingestion::serving::reconstruct_variant`] from the live card's `card_program`, so a
/// fitted variant only matches if the two vocabularies agree. Putting the category in `ic_category`
/// instead splits the clusters just the same, but that field is *predicted* at serving time from the
/// merchant's own history rather than read off the transaction — no vocabulary to keep in step.
fn build_variant(network: &str, funding: &str) -> String {
    format!("{network}{funding}")
}

/// Canonicalize `Card Category` ("Consumer" / "Commercial", occasionally blank) into the
/// `ic_category` cluster field. Title-cased so it reads as a label next to Adyen's
/// ("Visa UAE Consumer Credit Platinum"), and because the cluster key is compared lowercased anyway.
fn normalize_card_category(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    let lower = t.to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Parse a Checkout date cell (`Processed On`), an ISO-8601 local timestamp
/// (`2026-07-09T18:07:06.844`), down to its date. Falls back to a plain `YYYY-MM-DD`; blank/odd
/// values yield `None`.
fn parse_date(s: &str) -> Option<NaiveDate> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(dt.date());
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One report exercising: scheme+premium fees, an auth fee folded into a captured payment, a
    /// blended payment whose partial refund is skipped, an auth-only payment (dropped), and a
    /// multi-partial-capture payment. Header order intentionally differs from `Cols` — indices
    /// resolve by label. Amounts are all in the holding currency (GBP) for a clean assertion.
    const REPORT: &str = "\
Payment ID,Action Type,Breakdown Type,Payment Method,Card Type,Issuer Country,Holding Currency,Holding Currency Amount,Processed On\n\
pay_1,Authorization,Authorization Fixed Fee,VISA,Credit,GB,GBP,-0.01,2026-07-09T18:07:06.844\n\
pay_1,Authorization,Scheme Variable Fee,VISA,Credit,GB,GBP,-0.05,2026-07-09T18:07:06.844\n\
pay_1,Capture,Capture,VISA,Credit,GB,GBP,50.00,2026-07-09T18:07:06.844\n\
pay_1,Capture,Premium Fixed Fee,VISA,Credit,GB,GBP,-0.02,2026-07-09T18:07:06.844\n\
pay_1,Capture,Premium Variable Fee,VISA,Credit,GB,GBP,-0.03,2026-07-09T18:07:06.844\n\
pay_1,Capture,Scheme Fixed Fee,VISA,Credit,GB,GBP,-0.04,2026-07-09T18:07:06.844\n\
pay_2,Capture,Capture,MASTERCARD,Debit,US,GBP,20.00,2026-07-09T10:00:00.000\n\
pay_2,Capture,Blended Fixed Fee,MASTERCARD,Debit,US,GBP,-0.01,2026-07-09T10:00:00.000\n\
pay_2,Capture,Blended Variable Fee,MASTERCARD,Debit,US,GBP,-0.02,2026-07-09T10:00:00.000\n\
pay_2,Partial Refund,Refund,MASTERCARD,Debit,US,GBP,-5.00,2026-07-09T10:00:00.000\n\
pay_2,Partial Refund,Refund Fixed Fee,MASTERCARD,Debit,US,GBP,-0.01,2026-07-09T10:00:00.000\n\
pay_3,Authorization,Authorization Fixed Fee,VISA,Credit,GB,GBP,-0.01,2026-07-09T11:00:00.000\n\
pay_3,Authorization,Scheme Fixed Fee,VISA,Credit,GB,GBP,-0.003,2026-07-09T11:00:00.000\n\
pay_4,Partial Capture,Partial Capture,AMEX,Credit,GB,GBP,30.00,2026-07-09T12:00:00.000\n\
pay_4,Partial Capture,Partial Capture,AMEX,Credit,GB,GBP,20.00,2026-07-09T12:00:00.000\n";

    #[test]
    fn the_account_prefers_the_entity_id_over_the_client_id() {
        let source = CheckoutReportSource;
        let entity = br#"{"type":"report_generated","data":{"account":{"entity_id":"ent_1","client_id":"cli_1"},"extra":{"a":[1,2]}}}"#;
        assert_eq!(source.peek_account(entity).expect("account"), "ent_1");
        let client = br#"{"data":{"account":{"entity_id":"","client_id":"cli_1"}}}"#;
        assert_eq!(source.peek_account(client).expect("account"), "cli_1");
        let neither = br#"{"data":{"account":{"entity_id":7}}}"#;
        assert!(source.peek_account(neither).is_err());
        assert!(source.peek_account(b"not json").is_err());
    }

    #[test]
    fn an_oversized_body_is_refused_before_parsing() {
        let pad = "x".repeat(crate::cost_ingestion::source::MAX_NOTIFICATION_BYTES);
        let body = format!(r#"{{"data":{{"account":{{"entity_id":"ent_1"}}}},"pad":"{pad}"}}"#);
        assert!(matches!(
            CheckoutReportSource.peek_account(body.as_bytes()),
            Err(IngestError::MalformedNotification(_))
        ));
    }

    #[test]
    fn a_signed_report_event_is_accepted() {
        let body = br#"{"id":"evt_1","type":"report_generated","created_on":"2026-01-02T03:04:05Z","data":{"report_id":"rpt_1","report_type":"FinancialActions","account":{"entity_id":"ent_1"}}}"#;
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"secret");
        let sig: String = hmac::sign(&key, body)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut headers = HeaderMap::new();
        headers.insert("cko-signature", sig.parse().expect("header"));
        let note = CheckoutReportSource
            .verify_and_parse_notification(&headers, body, &Secret::new("secret".to_string()))
            .expect("accepted");
        assert_eq!(note.notification_id, "evt_1");
        assert_eq!(note.report_ref, "rpt_1");
        assert_eq!(note.account, "ent_1");
        assert_eq!(note.report_date, NaiveDate::from_ymd_opt(2026, 1, 2));
    }

    fn parse() -> Vec<SettledFeeRow> {
        CheckoutReportSource::new()
            .parse_report(REPORT.as_bytes())
            .unwrap()
    }

    fn by_ref<'a>(rows: &'a [SettledFeeRow], txn_ref: &str) -> &'a SettledFeeRow {
        rows.iter()
            .find(|r| r.txn_ref == txn_ref)
            .unwrap_or_else(|| panic!("no row for {txn_ref}"))
    }

    #[test]
    fn groups_payment_and_decomposes_fees() {
        let rows = parse();
        // pay_1 (captured) and pay_2 (captured) and pay_4 (partial-captured) are emitted; pay_3
        // (auth-only) is not.
        assert_eq!(
            rows.len(),
            3,
            "one row per captured payment; auth-only dropped"
        );

        let p1 = by_ref(&rows, "pay_1");
        assert_eq!(p1.card_network, "visa");
        assert_eq!(p1.funding, "credit");
        assert_eq!(p1.variant, "visacredit");
        assert_eq!(p1.issuer_country, "GB");
        assert_eq!(p1.currency, "GBP");
        assert_eq!(p1.ic_category, "");
        assert_eq!(p1.channel, "ecom");
        assert_eq!(p1.interchange, 0.0);
        assert_eq!(p1.markup, 0.0);
        assert!((p1.gross - 50.00).abs() < 1e-9);
        // scheme = 0.05 (auth) + 0.04 (capture); commission = 0.01 (auth) + 0.02 + 0.03.
        assert!((p1.scheme_fee - 0.09).abs() < 1e-9);
        assert!((p1.commission - 0.06).abs() < 1e-9);
        assert!((p1.total_fee - 0.15).abs() < 1e-9);
        assert_eq!(p1.txn_date, NaiveDate::from_ymd_opt(2026, 7, 9));
    }

    #[test]
    fn refund_rows_are_skipped_not_netted() {
        let p2 = parse();
        let p2 = by_ref(&p2, "pay_2");
        assert_eq!(p2.card_network, "mc", "MASTERCARD -> mc");
        assert_eq!(p2.funding, "debit");
        assert_eq!(p2.variant, "mcdebit");
        assert!(
            (p2.gross - 20.00).abs() < 1e-9,
            "refund not subtracted from gross"
        );
        assert_eq!(p2.scheme_fee, 0.0);
        assert!(
            (p2.commission - 0.03).abs() < 1e-9,
            "blended fees only; refund fee skipped"
        );
        assert!((p2.total_fee - 0.03).abs() < 1e-9);
    }

    #[test]
    fn auth_only_payment_is_dropped() {
        assert!(
            parse().iter().all(|r| r.txn_ref != "pay_3"),
            "a payment with no capture yields no row"
        );
    }

    #[test]
    fn partial_captures_sum_into_gross() {
        let p4 = parse();
        let p4 = by_ref(&p4, "pay_4");
        assert_eq!(p4.card_network, "amex");
        assert_eq!(p4.variant, "amexcredit");
        assert!((p4.gross - 50.00).abs() < 1e-9, "30 + 20 partial captures");
    }

    /// An interchange++ report spanning a window edge — the shape that exposed both bugs. `ic_1` and
    /// `ic_2` cleared inside the window and carry `Interchange Fixed Fee`; `ic_late` was captured at
    /// the window's end and its interchange bills in the next report; `amex_1` is a three-party
    /// payment that has no interchange by construction (its cost is `AMEX DISCOUNT RATE`, a scheme
    /// fee); `ic_orphan` cleared here but was captured in the *previous* window, so it has an
    /// interchange row and no capture line.
    const IC_REPORT: &str = "\
Payment ID,Action Type,Breakdown Type,Payment Method,Card Type,Card Category,Issuer Country,Holding Currency,Holding Currency Amount,Processed On\n\
ic_1,Capture,Capture,VISA,Credit,Consumer,AE,USD,1000.00,2026-07-24T10:00:00.000\n\
ic_1,Capture,Interchange Fixed Fee,VISA,Credit,Consumer,AE,USD,-20.00,2026-07-24T10:00:00.000\n\
ic_1,Capture,Scheme Variable Fee,VISA,Credit,Consumer,AE,USD,-8.00,2026-07-24T10:00:00.000\n\
ic_1,Capture,Premium Variable Fee,VISA,Credit,Consumer,AE,USD,-12.00,2026-07-24T10:00:00.000\n\
ic_2,Capture,Capture,MASTERCARD,Credit,Commercial,GB,USD,2000.00,2026-07-25T10:00:00.000\n\
ic_2,Capture,Interchange Fixed Fee,MASTERCARD,Credit,Commercial,GB,USD,-40.00,2026-07-25T10:00:00.000\n\
ic_2,Capture,Scheme Fixed Fee,MASTERCARD,Credit,Commercial,GB,USD,-1.00,2026-07-25T10:00:00.000\n\
ic_late,Capture,Capture,VISA,Credit,Consumer,FI,USD,1500.00,2026-07-26T23:00:00.000\n\
ic_late,Capture,Scheme Variable Fee,VISA,Credit,Consumer,FI,USD,-12.00,2026-07-26T23:00:00.000\n\
ic_late,Authorization,Authorization Fixed Fee,VISA,Credit,Consumer,FI,USD,-0.08,2026-07-26T23:00:00.000\n\
amex_1,Capture,Capture,AMEX,Credit,Consumer,US,USD,1725.20,2026-07-25T10:00:00.000\n\
amex_1,Capture,Scheme Variable Fee,AMEX,Credit,Consumer,US,USD,-37.95,2026-07-25T10:00:00.000\n\
amex_1,Capture,Premium Variable Fee,AMEX,Credit,Consumer,US,USD,-4.49,2026-07-25T10:00:00.000\n\
ic_orphan,Capture,Interchange Fixed Fee,VISA,Credit,Consumer,SA,USD,-102.29,2026-07-24T00:30:00.000\n";

    #[test]
    fn interchange_is_its_own_component_not_commission() {
        let rows = CheckoutReportSource::new()
            .parse_report(IC_REPORT.as_bytes())
            .unwrap();
        let p = by_ref(&rows, "ic_1");
        assert!((p.interchange - 20.00).abs() < 1e-9, "issuer pass-through");
        assert!((p.scheme_fee - 8.00).abs() < 1e-9);
        assert!(
            (p.commission - 12.00).abs() < 1e-9,
            "only Checkout's own take — interchange must not land here"
        );
        assert!(
            (p.total_fee - 40.00).abs() < 1e-9,
            "total spans all three components"
        );
    }

    #[test]
    fn payment_missing_not_yet_billed_interchange_is_dropped() {
        let rows = CheckoutReportSource::new()
            .parse_report(IC_REPORT.as_bytes())
            .unwrap();
        // `ic_late` is a VISA payment, and this report proves VISA carries interchange here (ic_1),
        // so its 80 bps reading is incomplete, not cheap — it must not train the fit.
        assert!(
            rows.iter().all(|r| r.txn_ref != "ic_late"),
            "captured payment with unbilled interchange is dropped"
        );
        // The orphan has no capture at all: fees but no gross to regress against.
        assert!(rows.iter().all(|r| r.txn_ref != "ic_orphan"));
        assert_eq!(rows.len(), 3, "ic_1, ic_2, amex_1 survive");
    }

    #[test]
    fn three_party_network_is_exempt_from_the_interchange_test() {
        let rows = CheckoutReportSource::new()
            .parse_report(IC_REPORT.as_bytes())
            .unwrap();
        // Amex bills acceptance as a discount rate (a scheme fee) and never shows interchange, so
        // the completeness test must not fire on it — no AMEX payment in the report has one.
        let p = by_ref(&rows, "amex_1");
        assert_eq!(p.interchange, 0.0);
        assert!((p.scheme_fee - 37.95).abs() < 1e-9, "the discount rate");
        assert!((p.total_fee - 42.44).abs() < 1e-9);
    }

    #[test]
    fn card_category_splits_consumer_from_commercial() {
        let rows = CheckoutReportSource::new()
            .parse_report(IC_REPORT.as_bytes())
            .unwrap();
        // Commercial cards are exempt from the consumer interchange caps and price far higher, so
        // they must land in their own cluster rather than averaging with consumer volume.
        assert_eq!(by_ref(&rows, "ic_1").ic_category, "Consumer");
        assert_eq!(by_ref(&rows, "ic_2").ic_category, "Commercial");
    }

    #[test]
    fn report_without_the_category_column_still_parses() {
        // `Card Category` is optional: the blended fixture omits it entirely, and every payment must
        // still ingest — with a blank category, exactly as before.
        let rows = parse();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.ic_category.is_empty()));
    }

    #[test]
    fn blended_report_keeps_every_payment() {
        // No `Interchange *` row anywhere → no network is held to the test → the original blended
        // behaviour is untouched (pay_1/pay_2/pay_4 all survive, as before).
        let rows = parse();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.interchange == 0.0));
    }

    #[test]
    fn missing_required_column_errors() {
        let csv = "Payment ID,Action Type\npay_x,Capture\n";
        let err = CheckoutReportSource::new()
            .parse_report(csv.as_bytes())
            .unwrap_err();
        let IngestError::MissingColumns {
            missing, required, ..
        } = err
        else {
            panic!("expected MissingColumns, got {err:?}");
        };
        // Every miss is reported at once, not just the first one resolved.
        assert_eq!(missing.len(), required.len() - 2, "all but the two present");
        assert!(missing.contains(&"Holding Currency Amount".to_string()));
        assert!(!missing.contains(&"Payment ID".to_string()));
    }

    #[test]
    fn helpers() {
        assert_eq!(funding_from_card_type("Debit"), "debit");
        assert_eq!(funding_from_card_type("Credit"), "credit");
        assert_eq!(funding_from_card_type(""), "");
        assert_eq!(network_key("VISA"), "visa");
        assert_eq!(network_key("MASTERCARD"), "mc");
        assert_eq!(network_key("AMEX"), "amex");
        assert_eq!(network_key(""), "");
        assert_eq!(build_variant("visa", "credit"), "visacredit");
        assert_eq!(
            parse_date("2026-07-09T18:07:06.844"),
            NaiveDate::from_ymd_opt(2026, 7, 9)
        );
        assert_eq!(
            parse_date("2026-07-09"),
            NaiveDate::from_ymd_opt(2026, 7, 9)
        );
        assert_eq!(parse_date(""), None);
        assert_eq!(parse_date("garbage"), None);
    }

    // ── Webhook (report_generated) tests ──

    /// A `report_generated` event, shaped after Checkout's documented example.
    const EVENT: &str = r#"{
      "id": "evt_jaudu78q7duakmcakady18djass",
      "type": "report_generated",
      "version": "1.1.0",
      "created_on": "2026-07-10T15:24:13.8431084Z",
      "data": {
        "report_id": "rpt_bzhlovfpy32e3fbveixijllwfe",
        "report_type": "FinancialActions",
        "account": {
          "client_id": "cli_urq524lg2lzevf6qapnfwrvyee",
          "entity_id": "ent_r7nge7vl53crsa3ozjxzoiykj4"
        }
      },
      "_links": { "self": { "href": "https://api.checkout.com/workflows/events/evt_x" } }
    }"#;

    const KEY: &str = "sig_key_secret";

    /// Compute Checkout's hex HMAC-SHA256 signature the way the connector verifies it.
    fn sign(body: &[u8], key: &str) -> String {
        let mac = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
        hex_encode(hmac::sign(&mac, body).as_ref())
    }

    fn headers_with_sig(sig: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("cko-signature", sig.parse().unwrap());
        h
    }

    #[test]
    fn peek_account_prefers_entity_then_client() {
        let src = CheckoutReportSource::new();
        assert_eq!(
            src.peek_account(EVENT.as_bytes()).unwrap(),
            "ent_r7nge7vl53crsa3ozjxzoiykj4"
        );
        // No entity_id -> fall back to client_id.
        let body = r#"{"data":{"account":{"client_id":"cli_x"}}}"#;
        assert_eq!(src.peek_account(body.as_bytes()).unwrap(), "cli_x");
        // No account at all -> a clear error.
        let bad = r#"{"data":{}}"#;
        assert!(matches!(
            src.peek_account(bad.as_bytes()),
            Err(IngestError::MalformedNotification(_))
        ));
    }

    #[test]
    fn verifies_signature_and_extracts_handle() {
        let src = CheckoutReportSource::new();
        let secret = Secret::new(KEY.to_string());
        let headers = headers_with_sig(&sign(EVENT.as_bytes(), KEY));
        let note = src
            .verify_and_parse_notification(&headers, EVENT.as_bytes(), &secret)
            .unwrap();
        assert_eq!(note.notification_id, "evt_jaudu78q7duakmcakady18djass");
        assert_eq!(note.report_ref, "rpt_bzhlovfpy32e3fbveixijllwfe");
        assert_eq!(note.account, "ent_r7nge7vl53crsa3ozjxzoiykj4");
        assert_eq!(note.report_date, NaiveDate::from_ymd_opt(2026, 7, 10));
    }

    #[test]
    fn wrong_signature_is_rejected() {
        let src = CheckoutReportSource::new();
        let secret = Secret::new(KEY.to_string());
        // Signed with a different key.
        let headers = headers_with_sig(&sign(EVENT.as_bytes(), "other_key"));
        assert!(matches!(
            src.verify_and_parse_notification(&headers, EVENT.as_bytes(), &secret),
            Err(IngestError::SignatureMismatch)
        ));
        // Missing header entirely.
        assert!(matches!(
            src.verify_and_parse_notification(&HeaderMap::new(), EVENT.as_bytes(), &secret),
            Err(IngestError::MalformedNotification(_))
        ));
    }

    #[test]
    fn non_report_or_unsupported_type_rejected() {
        let src = CheckoutReportSource::new();
        let secret = Secret::new(KEY.to_string());

        // A correctly-signed but wrong event type.
        let other = r#"{"type":"payment_approved","data":{"report_id":"rpt_x","report_type":"FinancialActions","account":{"entity_id":"ent_x"}}}"#;
        let h = headers_with_sig(&sign(other.as_bytes(), KEY));
        assert!(matches!(
            src.verify_and_parse_notification(&h, other.as_bytes(), &secret),
            Err(IngestError::MalformedNotification(_))
        ));

        // A report_generated for a report type this connector can't parse.
        let payments = r#"{"type":"report_generated","data":{"report_id":"rpt_x","report_type":"Payments","account":{"entity_id":"ent_x"}}}"#;
        let h = headers_with_sig(&sign(payments.as_bytes(), KEY));
        assert!(matches!(
            src.verify_and_parse_notification(&h, payments.as_bytes(), &secret),
            Err(IngestError::MalformedNotification(_))
        ));
    }

    #[test]
    #[allow(clippy::panic_in_result_fn)]
    fn checkout_dashboard_transformation_preserves_ingestion_input(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::config::ConnectorReportApiConfig;
        use crate::routes::connector_credentials::SetCredentialsRequest;

        let config = ConnectorReportApiConfig {
            checkout_production_api_base_url: "https://api.checkout.com".into(),
            checkout_sandbox_api_base_url: "https://api.sandbox.checkout.com".into(),
            ..ConnectorReportApiConfig::default()
        };
        for (environment, expected_url) in [
            (Some("prod"), "https://api.checkout.com"),
            (Some("sandbox"), "https://api.sandbox.checkout.com"),
            (None, "https://api.checkout.com"),
        ] {
            // The new dashboard request carries only the key and environment.
            let mut payload = serde_json::json!({
                "account": "ent_test",
                "webhook_secret": "webhook_test",
                "download_auth": "sk_test_key",
            });
            if let Some(environment) = environment {
                payload["environment"] = serde_json::json!(environment);
            }
            let request: SetCredentialsRequest = serde_json::from_value(payload)?;
            let transformed = ConnectorCreds {
                webhook_secret: request.webhook_secret,
                download_auth: request
                    .environment
                    .unwrap_or_default()
                    .encode_credentials(&request.download_auth, &config),
            };

            // This is the credential JSON that ingestion received before the UI change.
            let previous_json = serde_json::json!({
                "secret_key": "sk_test_key",
                "api_base_url": expected_url,
            });
            let previous = ConnectorCreds {
                webhook_secret: Secret::new("webhook_test".into()),
                download_auth: Secret::new(previous_json.to_string()),
            };
            let stored_json: serde_json::Value =
                serde_json::from_str(transformed.download_auth.peek())?;
            assert_eq!(stored_json, previous_json);
            let before = CheckoutCreds::parse(&previous)?;
            let after = CheckoutCreds::parse(&transformed)?;
            assert_eq!(after.secret_key, before.secret_key);
            assert_eq!(after.base(), before.base());
            assert_eq!(
                transformed.webhook_secret.peek(),
                previous.webhook_secret.peek()
            );
        }
        Ok(())
    }

    #[test]
    fn webhook_helpers() {
        assert!(is_financial_actions_report("FinancialActions"));
        assert!(is_financial_actions_report("FinancialActionsByPayout"));
        assert!(is_financial_actions_report(" financialactions "));
        assert!(!is_financial_actions_report("Payments"));
        assert!(!is_financial_actions_report(""));

        assert_eq!(hex_encode(&[0x00, 0x0f, 0xa9, 0xff]), "000fa9ff");

        // strip_header drops the first line; first-file bytes are kept verbatim by the caller.
        assert_eq!(strip_header(b"h1,h2\na,b\nc,d\n"), b"a,b\nc,d\n");
        assert_eq!(strip_header(b"only-header-no-newline"), b"");

        // download_auth as a JSON blob, and as a bare secret key.
        let json = ConnectorCreds {
            webhook_secret: Secret::new(String::new()),
            download_auth: Secret::new(
                r#"{"secret_key":"sk_123","api_base_url":"https://api.sandbox.checkout.com/"}"#
                    .to_string(),
            ),
        };
        let c = CheckoutCreds::parse(&json).unwrap();
        assert_eq!(c.secret_key, "sk_123");
        assert_eq!(c.base(), "https://api.sandbox.checkout.com");

        let bare = ConnectorCreds {
            webhook_secret: Secret::new(String::new()),
            download_auth: Secret::new("sk_bare".to_string()),
        };
        let c = CheckoutCreds::parse(&bare).unwrap();
        assert_eq!(c.secret_key, "sk_bare");
        assert_eq!(c.base(), "https://api.checkout.com");

        let empty = ConnectorCreds {
            webhook_secret: Secret::new(String::new()),
            download_auth: Secret::new("   ".to_string()),
        };
        assert!(matches!(
            CheckoutCreds::parse(&empty),
            Err(IngestError::MalformedNotification(_))
        ));
    }

    const REPORT_ID: &str = "rpt_lmmldzousk7etoqijqundqexa4";
    const FILE_ID: &str = "file_7ysmgfkj4ipunduud22uf73iey";

    #[test]
    fn only_checkout_shaped_ids_are_accepted() {
        assert!(is_checkout_id(REPORT_ID, REPORT_ID_PREFIX));
        assert!(is_checkout_id(FILE_ID, FILE_ID_PREFIX));
        assert!(!is_checkout_id(FILE_ID, REPORT_ID_PREFIX));
        assert!(!is_checkout_id("rpt_1", REPORT_ID_PREFIX));
        assert!(!is_checkout_id(
            "rpt_lmmldzousk7etoqijqund-xy",
            REPORT_ID_PREFIX
        ));
        assert!(!is_checkout_id(
            "rpt_lmmldzousk7etoqijqundqe.a",
            REPORT_ID_PREFIX
        ));
    }

    /// Serve `router` on a local port, returning its `http://` origin.
    async fn serve(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let origin = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move { axum::serve(listener, router).await });
        origin
    }

    fn creds_for(api_base_url: &str) -> ConnectorCreds {
        ConnectorCreds {
            webhook_secret: Secret::new(String::new()),
            download_auth: Secret::new(
                serde_json::json!({ "secret_key": "sk_test", "api_base_url": api_base_url })
                    .to_string(),
            ),
        }
    }

    fn note_for(report_ref: &str) -> ReportNotification {
        ReportNotification {
            notification_id: "evt_1".to_string(),
            report_ref: report_ref.to_string(),
            report_date: None,
            account: "ent_1".to_string(),
        }
    }

    #[tokio::test]
    async fn report_files_are_downloaded_from_the_redirect_without_the_secret_key() {
        use axum::http::{header, StatusCode};
        use axum::routing::get;
        use std::sync::{Arc, Mutex};

        let download_auth_headers: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let seen = Arc::clone(&download_auth_headers);
        let storage = serve(axum::Router::new().route(
            "/download.csv",
            get(move |headers: HeaderMap| {
                let seen = Arc::clone(&seen);
                async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    seen.lock().expect("lock").push(auth);
                    "Payment ID\npay_1\n"
                }
            }),
        ))
        .await;

        let location = format!("{storage}/download.csv");
        let api = serve(
            axum::Router::new()
                .route(
                    "/reports/:id",
                    get(|headers: HeaderMap| async move {
                        if headers.get(header::AUTHORIZATION).map(|v| v.as_bytes())
                            != Some(b"Bearer sk_test".as_slice())
                        {
                            return Err(StatusCode::UNAUTHORIZED);
                        }
                        Ok(axum::Json(
                            serde_json::json!({ "files": [{ "id": FILE_ID }] }),
                        ))
                    }),
                )
                .route(
                    "/reports/:id/files/:file_id",
                    get(move || async move { (StatusCode::FOUND, [(header::LOCATION, location)]) }),
                ),
        )
        .await;

        let bytes = CheckoutReportSource
            .download_report(&creds_for(&api), &note_for(REPORT_ID))
            .await
            .expect("downloaded");

        assert_eq!(&bytes[..], b"Payment ID\npay_1\n");
        assert_eq!(*download_auth_headers.lock().expect("lock"), vec![None]);
    }

    #[tokio::test]
    async fn a_report_id_not_shaped_like_checkouts_is_never_requested() {
        // Nothing listens on this origin, so any request made would fail differently.
        let creds = creds_for("http://127.0.0.1:9");
        let err = CheckoutReportSource
            .download_report(&creds, &note_for("rpt_unexpected-shape"))
            .await
            .expect_err("refused");
        assert!(
            matches!(err, IngestError::Download(msg) if msg.contains("not a Checkout report id"))
        );
    }
}

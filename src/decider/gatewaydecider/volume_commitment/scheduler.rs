use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

use chrono::Utc;
use futures::FutureExt;
use serde::Serialize;

use super::controller::RunReport;
use super::inputs::CommitmentInputs;
use super::Deps;
use crate::logger;

pub struct Scheduler {
    deps: Arc<Deps>,
    http: reqwest::Client,
    admin_secret: String,
    cadences: Mutex<Option<Cadences>>,
}

#[derive(Debug, Clone)]
struct Cadence {
    every_secs: u64,
    period_end_epoch_secs: i64,
}

#[derive(Debug, Clone)]
struct Cadences {
    read_at_epoch_secs: i64,
    by_merchant: Vec<(String, Cadence)>,
}

const CADENCE_TTL_SECS: i64 = 30;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleEntry {
    pub merchant_id: String,
    pub every_secs: u64,
    pub period_end_epoch_secs: i64,
    pub last_notified_at_epoch_secs: Option<i64>,
    pub due_in_secs: u64,
}

impl Cadence {
    fn of(inputs: &CommitmentInputs) -> Self {
        Self {
            every_secs: inputs.forecast_every_secs(),
            period_end_epoch_secs: inputs.soonest_cycle_end_secs(),
        }
    }

    fn until_rollover_secs(period_end_epoch_secs: i64, now_epoch_secs: i64) -> u64 {
        u64::try_from(period_end_epoch_secs.saturating_sub(now_epoch_secs)).unwrap_or(0)
    }

    fn due_in_secs(&self, last_started_at: Option<i64>, now_epoch_secs: i64) -> u64 {
        let cadence = match last_started_at {
            None => 0,
            Some(at) => {
                let elapsed = u64::try_from(now_epoch_secs - at).unwrap_or(0);
                self.every_secs.saturating_sub(elapsed)
            }
        };
        cadence.min(Self::until_rollover_secs(
            self.period_end_epoch_secs,
            now_epoch_secs,
        ))
    }
}

impl ScheduleEntry {
    fn new(
        merchant_id: String,
        cadence: &Cadence,
        last_started_at: Option<i64>,
        now_epoch_secs: i64,
    ) -> Self {
        Self {
            merchant_id,
            every_secs: cadence.every_secs,
            period_end_epoch_secs: cadence.period_end_epoch_secs,
            last_notified_at_epoch_secs: last_started_at,
            due_in_secs: cadence.due_in_secs(last_started_at, now_epoch_secs),
        }
    }

    fn lease_ttl_secs(&self, now_epoch_secs: i64) -> u64 {
        self.every_secs
            .min(Cadence::until_rollover_secs(
                self.period_end_epoch_secs,
                now_epoch_secs,
            ))
            .max(1)
    }
}

impl Scheduler {
    pub fn new(deps: Arc<Deps>, admin_secret: String) -> Self {
        Self {
            deps,
            admin_secret,
            cadences: Mutex::new(None),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
        }
    }

    pub fn spawn(self: Arc<Self>) {
        let tick = Duration::from_secs(self.deps.config.tick_secs.max(1));

        tokio::spawn(async move {
            logger::info!(
                tag = "volume_commitment",
                "volume commitment scheduler started; wakes every {:?}, notifies {}",
                tick,
                self.deps.config.main_server_url
            );
            let mut ticker = tokio::time::interval(tick);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                ticker.tick().await;
                if std::panic::AssertUnwindSafe(self.tick_once())
                    .catch_unwind()
                    .await
                    .is_err()
                {
                    logger::error!(
                        tag = "volume_commitment",
                        "panic in scheduler pass; the loop continues"
                    );
                }
            }
        });
    }

    async fn tick_once(&self) {
        for entry in self.due_now().await {
            let ttl = entry.lease_ttl_secs(Utc::now().timestamp());
            let acquired = self
                .deps
                .state
                .try_acquire_run_lease(&entry.merchant_id, ttl)
                .await;
            if acquired && !self.notify(&entry.merchant_id).await {
                self.deps.state.release_run_lease(&entry.merchant_id).await;
            }
        }
    }

    async fn due_now(&self) -> Vec<ScheduleEntry> {
        let now = Utc::now().timestamp();
        let mut entries = Vec::new();

        for (merchant_id, cadence) in self.cadences(now).await {
            let last_started_at = self.deps.state.last_run_started_at(&merchant_id).await;
            let entry = ScheduleEntry::new(merchant_id, &cadence, last_started_at, now);
            if entry.due_in_secs == 0 {
                entries.push(entry);
            }
        }
        entries
    }

    async fn cadences(&self, now: i64) -> Vec<(String, Cadence)> {
        let mut held = self.cadences.lock().await;
        let reusable = held.as_ref().filter(|cached| {
            let fresh = now.saturating_sub(cached.read_at_epoch_secs) < CADENCE_TTL_SECS;
            let rolled = cached
                .by_merchant
                .iter()
                .any(|(_, cadence)| cadence.period_end_epoch_secs <= now);
            fresh && !rolled
        });
        match reusable {
            Some(cached) => cached.by_merchant.clone(),
            None => {
                let by_merchant = self.read_cadences().await;
                *held = Some(Cadences {
                    read_at_epoch_secs: now,
                    by_merchant: by_merchant.clone(),
                });
                by_merchant
            }
        }
    }

    async fn read_cadences(&self) -> Vec<(String, Cadence)> {
        let mut cadences = Vec::new();
        for merchant_id in self.deps.inputs.list_active().await {
            if let Some(inputs) = self.scheduled_inputs(&merchant_id).await {
                cadences.push((merchant_id, Cadence::of(&inputs)));
            }
        }
        cadences
    }

    async fn scheduled_inputs(&self, merchant_id: &str) -> Option<CommitmentInputs> {
        let inputs = self.deps.inputs.load(merchant_id).await?;
        let scheduled = inputs.is_scheduled(&self.deps.config, Utc::now().timestamp_millis());
        if !scheduled {
            logger::debug!(
                tag = "volume_commitment",
                merchant_id = merchant_id,
                "test cycle not scheduled: past its lifetime or test cycles are off here"
            );
        }
        scheduled.then_some(inputs)
    }

    pub async fn schedule(&self) -> Vec<ScheduleEntry> {
        let now = Utc::now().timestamp();
        let mut entries = Vec::new();

        for merchant_id in self.deps.inputs.list_active().await {
            if let Some(inputs) = self.scheduled_inputs(&merchant_id).await {
                let cadence = Cadence::of(&inputs);
                let last_started_at = self.deps.state.last_run_started_at(&merchant_id).await;
                entries.push(ScheduleEntry::new(
                    merchant_id,
                    &cadence,
                    last_started_at,
                    now,
                ));
            }
        }
        entries
    }

    async fn notify(&self, merchant_id: &str) -> bool {
        let url = format!(
            "{}/volume-commitment/run-forecast",
            self.deps.config.main_server_url.trim_end_matches('/'),
        );

        let request = self
            .http
            .post(&url)
            .header("x-admin-secret", &self.admin_secret)
            .query(&[("merchant_id", merchant_id)]);
        match request.send().await {
            Ok(response) if response.status().is_success() => {
                match response.json::<RunReport>().await {
                    Ok(report) => {
                        logger::debug!(
                            tag = "volume_commitment",
                            merchant_id = merchant_id,
                            "forecast run done: processed={} skipped={} failed={}",
                            report.merchants_processed,
                            report.merchants_skipped,
                            report.merchants_failed,
                        );
                        report.merchants_failed == 0
                    }
                    Err(error) => {
                        logger::warn!(
                            tag = "volume_commitment",
                            merchant_id = merchant_id,
                            "forecast run accepted but its reply could not be read: {error}"
                        );
                        true
                    }
                }
            }
            Ok(response) => {
                logger::error!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    "forecast run rejected by the main server: HTTP {}",
                    response.status()
                );
                false
            }
            Err(error) => {
                logger::error!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    "could not reach the main server at {url} for a forecast run: {error}"
                );
                false
            }
        }
    }
}

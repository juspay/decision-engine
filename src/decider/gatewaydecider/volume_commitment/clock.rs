use serde::{Deserialize, Serialize};

pub const PACE_WINDOW_DAYS: u32 = 7;

pub const SECS_PER_DAY: u64 = 86_400;

pub const DEFAULT_TEST_DAY_SECS: u64 = 30;

pub const MIN_TEST_CYCLE_DAYS: u32 = 2;

// One second, so per-day maths never divides by zero at the end of a cycle.
pub const MIN_DAYS_LEFT: f64 = 1.0 / SECS_PER_DAY as f64;

const FORECASTS_PER_CONTRACT_DAY: u64 = 24;

const MIN_FORECAST_INTERVAL_SECS: u64 = 2;

const RUN_ID_PREFIX: &str = "vcr_";

#[derive(Debug, Clone, Copy)]
pub struct ContractDay {
    secs: u64,
}

impl ContractDay {
    pub fn new(secs: u64) -> Self {
        Self { secs }
    }

    pub fn ms(self) -> i64 {
        (self.secs.max(1) as i64).saturating_mul(1000)
    }

    pub fn index(self, period_start_ms: i64, now_ms: i64) -> i64 {
        (now_ms - period_start_ms).max(0) / self.ms()
    }

    pub fn forecast_interval_secs(self) -> u64 {
        (self.secs / FORECASTS_PER_CONTRACT_DAY).max(MIN_FORECAST_INTERVAL_SECS)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cycle {
    #[serde(rename = "period_start_ms")]
    pub start_ms: i64,
    #[serde(rename = "period_end_ms")]
    pub end_ms: i64,
    pub day_secs: u64,
}

impl Cycle {
    pub fn day(self) -> ContractDay {
        ContractDay::new(self.day_secs)
    }

    pub fn span_ms(self) -> i64 {
        self.end_ms - self.start_ms
    }

    pub fn starting_at(self, start_ms: i64) -> Self {
        Self {
            start_ms,
            end_ms: start_ms.saturating_add(self.span_ms()),
            ..self
        }
    }

    pub fn is_closed(self, now_ms: i64) -> bool {
        now_ms >= self.end_ms
    }

    pub fn days_left(self, now_ms: i64) -> f64 {
        let remaining_ms = (self.end_ms - now_ms).max(0) as f64;
        (remaining_ms / self.day().ms() as f64).max(MIN_DAYS_LEFT)
    }

    pub fn days_in(self) -> f64 {
        (self.span_ms() as f64 / self.day().ms() as f64).max(1.0)
    }

    pub fn days_total(self) -> u32 {
        self.days_left(self.start_ms).round().max(1.0) as u32
    }
}

pub struct RunId;

impl RunId {
    pub fn for_cycle(cycle_start_ms: i64) -> String {
        format!("{RUN_ID_PREFIX}{cycle_start_ms}")
    }

    pub fn start_ms(run_id: &str) -> Option<i64> {
        run_id.strip_prefix(RUN_ID_PREFIX)?.parse().ok()
    }
}

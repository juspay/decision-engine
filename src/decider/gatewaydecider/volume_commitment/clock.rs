pub const PACE_WINDOW_DAYS: u32 = 7;

pub const SECS_PER_DAY: u64 = 86_400;

pub const DEFAULT_TEST_DAY_SECS: u64 = 30;

pub const MIN_TEST_CYCLE_DAYS: u32 = 2;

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

    pub fn days_left(self, period_end_ms: i64, now_ms: i64) -> f64 {
        let remaining_ms = (period_end_ms - now_ms).max(0) as f64;
        (remaining_ms / self.ms() as f64).max(MIN_DAYS_LEFT)
    }

    pub fn days_total(self, period_start_ms: i64, period_end_ms: i64) -> u32 {
        self.days_left(period_end_ms, period_start_ms)
            .round()
            .max(1.0) as u32
    }

    pub fn days_in(self, period_start_ms: i64, period_end_ms: i64) -> f64 {
        ((period_end_ms - period_start_ms) as f64 / self.ms() as f64).max(1.0)
    }

    pub fn forecast_interval_secs(self) -> u64 {
        (self.secs / FORECASTS_PER_CONTRACT_DAY).max(MIN_FORECAST_INTERVAL_SECS)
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

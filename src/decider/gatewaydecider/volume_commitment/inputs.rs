use std::collections::HashMap;

use super::clock::{ContractDay, SECS_PER_DAY};
use crate::config::VolumeCommitmentConfig;

const TEST_CYCLE_LIFETIME_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct CommitmentInputs {
    pub merchant_id: String,
    pub contract_anchor_ms: i64,
    pub contract_rule_id: String,
    pub tolerance: f64,
    pub expected_daily_traffic: f64,
    pub forecast_interval_secs: Option<u64>,
    pub currency: Option<String>,
    pub amount_scale: f64,
    pub commitments: Vec<Commitment>,
}

impl CommitmentInputs {
    pub fn day_secs(&self) -> u64 {
        self.commitments
            .first()
            .map(|c| c.day_secs)
            .unwrap_or(SECS_PER_DAY)
    }

    pub fn day(&self) -> ContractDay {
        ContractDay::new(self.day_secs())
    }

    pub fn is_test_cycle(&self) -> bool {
        self.day_secs() < SECS_PER_DAY
    }

    pub fn forecast_every_secs(&self) -> u64 {
        match self.forecast_interval_secs {
            Some(explicit) => explicit.max(1),
            None => self.day().forecast_interval_secs(),
        }
    }

    pub fn is_scheduled(&self, config: &VolumeCommitmentConfig, now_epoch_ms: i64) -> bool {
        !self.is_test_cycle()
            || (config.allow_test_cycles
                && now_epoch_ms.saturating_sub(self.contract_anchor_ms)
                    < TEST_CYCLE_LIFETIME_SECS.saturating_mul(1000))
    }

    pub fn cycle_start_ms(&self) -> i64 {
        self.commitments
            .iter()
            .map(|c| c.period_start_ms)
            .min()
            .unwrap_or(0)
    }

    pub fn soonest_cycle_end_secs(&self) -> i64 {
        self.commitments
            .iter()
            .map(|c| c.period_end_ms / 1000)
            .min()
            .unwrap_or(i64::MAX)
    }

    pub fn longest_cycle_ms(&self) -> i64 {
        self.commitments
            .iter()
            .map(|c| c.period_end_ms - c.period_start_ms)
            .max()
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub struct Commitment {
    pub connector: String,
    pub goal: f64,
    pub reward: f64,
    pub reward_note: String,
    pub period_start_ms: i64,
    pub period_end_ms: i64,
    pub day_secs: u64,
    pub timezone: String,
}

impl Commitment {
    pub fn day(&self) -> ContractDay {
        ContractDay::new(self.day_secs)
    }

    pub fn days_total(&self) -> u32 {
        self.day()
            .days_total(self.period_start_ms, self.period_end_ms)
    }
}

#[derive(Debug, Clone, Default)]
pub struct MeasuredVolume {
    pub achieved: HashMap<String, f64>,
    pub pace: HashMap<String, f64>,
    pub routing_gives_daily: HashMap<String, f64>,
    pub steered_today: HashMap<String, f64>,
    pub total_daily: Option<f64>,
    pub recent_daily: Option<f64>,
    pub measurement_failed: bool,
}

impl MeasuredVolume {
    fn of(map: &HashMap<String, f64>, connector: &str) -> f64 {
        map.get(connector).copied().unwrap_or(0.0)
    }

    pub fn achieved_for(&self, connector: &str) -> f64 {
        Self::of(&self.achieved, connector)
    }

    pub fn pace_for(&self, connector: &str) -> Option<f64> {
        self.pace.get(connector).copied()
    }

    pub fn routing_gives_daily_for(&self, connector: &str) -> f64 {
        Self::of(&self.routing_gives_daily, connector)
    }

    pub fn steered_today_for(&self, connector: &str) -> f64 {
        Self::of(&self.steered_today, connector)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TrafficRates {
    pub typical_daily: f64,
    pub forward_daily: f64,
}

impl TrafficRates {
    pub fn read(measured: &MeasuredVolume, declared_daily: f64) -> Self {
        Self {
            typical_daily: measured.total_daily.unwrap_or(declared_daily),
            forward_daily: measured
                .recent_daily
                .or(measured.total_daily)
                .unwrap_or(declared_daily),
        }
    }

    pub fn divertible_daily(&self, routing_gives_daily: f64) -> f64 {
        (self.forward_daily - routing_gives_daily).max(0.0)
    }

    pub fn left_over(&self, days: f64) -> f64 {
        self.forward_daily * days
    }

    pub fn starting_pace(&self, psp_count: usize) -> f64 {
        if psp_count == 0 {
            0.0
        } else {
            self.typical_daily / psp_count as f64
        }
    }
}

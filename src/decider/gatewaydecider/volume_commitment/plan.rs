use serde::{Deserialize, Serialize};

use chrono::{DateTime, Utc};

use super::clock::{Cycle, MIN_DAYS_LEFT, SECS_PER_DAY};
use super::inputs::{Commitment, MeasuredVolume, TrafficRates};
use crate::logger;
use crate::types::currency::Currency;

// Aim to finish by 90% of the cycle so a slow last few days do not miss the goal.
const PACE_WITHIN_CYCLE: f64 = 0.9;

// A dropped PSP comes back only with 25% traffic to spare, so it does not flap in and out.
const REENTRY_HEADROOM: f64 = 1.25;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PspPlan {
    pub connector: String,
    pub reward: f64,
    #[serde(default)]
    pub goal: f64,
    #[serde(default)]
    pub achieved: f64,
    pub remaining: f64,
    pub needed_daily: f64,
    pub routing_gives_daily: f64,
    pub needs_steering: bool,
    pub steer_rate: f64,
    #[serde(flatten)]
    pub cycle: Cycle,
    #[serde(default)]
    pub payment_value: Option<PaymentValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaymentValue {
    pub currency: Currency,
    pub minor_scale: f64,
}

impl PaymentValue {
    fn of(&self, payment: Option<(f64, &Currency)>) -> Option<f64> {
        payment
            .filter(|(amount, currency)| *amount > 0.0 && *currency == &self.currency)
            .map(|(amount, _)| amount * self.minor_scale)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DroppedPsp {
    pub connector: String,
    pub remaining: f64,
    pub reward: f64,
    pub reason: String,
}

enum DropReason {
    Unreachable {
        needed_daily: f64,
        daily_traffic: f64,
    },
    OverBudget {
        reward: f64,
    },
}

impl DropReason {
    fn message(&self) -> String {
        match self {
            Self::Unreachable {
                needed_daily,
                daily_traffic,
            } => format!(
                "Needs {needed_daily:.0}/day but only {daily_traffic:.0}/day flows; cannot be met."
            ),
            Self::OverBudget { reward } => {
                format!("Not enough traffic for all; dropped as lowest reward ({reward:.0}).")
            }
        }
    }
}

impl DroppedPsp {
    fn new(psp: PspPlan, reason: DropReason) -> Self {
        Self {
            reason: reason.message(),
            connector: psp.connector,
            remaining: psp.remaining,
            reward: psp.reward,
        }
    }

    fn unreachable(psp: PspPlan, daily_traffic: f64) -> Self {
        let reason = DropReason::Unreachable {
            needed_daily: psp.needed_daily,
            daily_traffic,
        };
        Self::new(psp, reason)
    }

    fn over_budget(psp: PspPlan) -> Self {
        let reason = DropReason::OverBudget { reward: psp.reward };
        Self::new(psp, reason)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteeringPlan {
    pub merchant_id: String,
    pub run_id: String,
    pub contract_anchor_ms: i64,
    pub computed_at_epoch_secs: i64,
    pub stale_after_epoch_secs: i64,
    pub tolerance: f64,
    pub psps: Vec<PspPlan>,
    pub dropped: Vec<DroppedPsp>,
    #[serde(default)]
    pub flagged_unreachable: Vec<String>,
    #[serde(default)]
    pub flagged_reachable: Vec<String>,
    #[serde(default)]
    pub day_secs: u64,
}

impl SteeringPlan {
    pub fn needing_steering(&self) -> impl Iterator<Item = &PspPlan> {
        self.psps.iter().filter(|p| p.needs_steering)
    }

    pub fn is_stale(&self, now_epoch_secs: i64) -> bool {
        now_epoch_secs > self.stale_after_epoch_secs
    }

    pub fn is_test_cycle(&self) -> bool {
        (1..SECS_PER_DAY).contains(&self.day_secs)
    }
}

impl PspPlan {
    pub fn position(
        commitment: &Commitment,
        measured: &MeasuredVolume,
        starting_pace: f64,
        now: DateTime<Utc>,
        merchant_id: &str,
    ) -> (Self, f64) {
        let days_left = commitment.cycle.days_left(now.timestamp_millis());

        let achieved = measured.achieved_for(&commitment.connector);
        let pace = measured
            .pace_for(&commitment.connector)
            .unwrap_or(starting_pace);
        let routing_gives_daily = measured.routing_gives_daily_for(&commitment.connector);
        let remaining = (commitment.goal - achieved).max(0.0);

        logger::debug!(
            tag = "volume_commitment",
            merchant_id = merchant_id,
            connector = commitment.connector.as_str(),
            "goal={:.0} achieved={:.0} pace={:.0} forecast={:.0} remaining={:.0} days_left={:.2}",
            commitment.goal,
            achieved,
            pace,
            achieved + pace * days_left,
            remaining,
            days_left,
        );

        (
            Self {
                connector: commitment.connector.clone(),
                reward: commitment.reward,
                goal: commitment.goal,
                achieved,
                remaining,
                needed_daily: Self::per_day(remaining, days_left),
                routing_gives_daily,
                needs_steering: false,
                steer_rate: 0.0,
                cycle: commitment.cycle,
                payment_value: commitment.payment_value.clone(),
            },
            days_left,
        )
    }

    pub fn keep_affordable(
        psps: Vec<Self>,
        traffic: TrafficRates,
        days_left: f64,
    ) -> (Vec<Self>, Vec<DroppedPsp>) {
        let traffic_left = traffic.left_over(days_left);
        let daily_traffic = traffic.forward_daily;

        let (mut kept, mut dropped) = Self::drop_unreachable(psps, traffic);

        kept.sort_by(Self::by_reward_desc);
        let mut total_remaining: f64 = kept.iter().map(|p| p.remaining).sum();
        let mut total_daily: f64 = kept.iter().map(|p| p.needed_daily).sum();

        // Drop the lowest reward first until what is left fits the traffic.
        let mut budget_dropped = Vec::new();
        while let Some(psp) = (total_remaining > traffic_left || total_daily > daily_traffic)
            .then(|| kept.pop())
            .flatten()
        {
            total_remaining -= psp.remaining;
            total_daily -= psp.needed_daily;
            budget_dropped.push(DroppedPsp::over_budget(psp));
        }

        budget_dropped.reverse();
        dropped.extend(budget_dropped);
        (kept, dropped)
    }

    pub fn mark_who_needs_steering(psps: &mut [Self], now_ms: i64) {
        for psp in psps.iter_mut() {
            psp.needs_steering = psp.is_behind(now_ms);
        }

        psps.sort_by(Self::by_reward_desc);
    }

    pub fn is_reclaimable(&self, forward_daily_traffic: f64) -> bool {
        self.needed_daily * REENTRY_HEADROOM <= forward_daily_traffic
    }

    pub fn paced_daily_need(&self, now_ms: i64) -> f64 {
        let days_left = self.cycle.days_left(now_ms);
        let cycle_days = self.cycle.days_in();
        let pacing_days_left =
            (days_left - cycle_days * (1.0 - PACE_WITHIN_CYCLE)).max(MIN_DAYS_LEFT);
        Self::per_day(self.remaining, pacing_days_left)
    }

    pub fn steering_shortfall_daily(&self, now_ms: i64) -> f64 {
        (self.paced_daily_need(now_ms) - self.routing_gives_daily).max(0.0)
    }

    pub fn steer_rate_for(&self, now_ms: i64, already_today: f64, divertible_daily: f64) -> f64 {
        let day_ms = self.cycle.day().ms() as f64;
        let elapsed_in_day = ((now_ms - self.cycle.start_ms).max(0) as f64) % day_ms;
        // Only the rest of today can still be steered, so spread the shortfall over that part.
        let day_remaining = ((day_ms - elapsed_in_day) / day_ms).clamp(0.0, 1.0);
        let shortfall = (self.steering_shortfall_daily(now_ms) - already_today).max(0.0);
        let divertible = divertible_daily * day_remaining;
        if divertible <= 0.0 {
            0.0
        } else {
            (shortfall / divertible).clamp(0.0, 1.0)
        }
    }

    // Most approval we give up for one payment: what it earns of the reward, weighed against the score.
    pub fn approval_budget(&self, score: f64, payment: Option<(f64, &Currency)>) -> f64 {
        match self
            .payment_value
            .as_ref()
            .map_or(Some(1.0), |value| value.of(payment))
        {
            // Can't price a payment in another currency, so only the tolerance applies.
            None => f64::INFINITY,
            Some(_) if self.remaining <= 0.0 => 0.0,
            Some(value) => score * self.reward / (self.remaining * value),
        }
    }

    fn per_day(remaining: f64, days_left: f64) -> f64 {
        remaining / days_left.max(MIN_DAYS_LEFT)
    }

    fn drop_unreachable(psps: Vec<Self>, traffic: TrafficRates) -> (Vec<Self>, Vec<DroppedPsp>) {
        let daily_traffic = traffic.forward_daily;
        let (unreachable, kept): (Vec<Self>, Vec<Self>) = psps
            .into_iter()
            .partition(|psp| psp.needed_daily > daily_traffic);
        let dropped = unreachable
            .into_iter()
            .map(|psp| DroppedPsp::unreachable(psp, daily_traffic))
            .collect();
        (kept, dropped)
    }

    fn by_reward_desc(a: &Self, b: &Self) -> std::cmp::Ordering {
        b.reward
            .partial_cmp(&a.reward)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.connector.cmp(&b.connector))
    }

    fn promised_by(&self, now_ms: i64) -> f64 {
        let span = self.cycle.span_ms().max(1);
        let elapsed = (now_ms - self.cycle.start_ms).clamp(0, span);
        self.goal * (elapsed as f64 / span as f64)
    }

    fn rate_is_measurable(&self, now_ms: i64) -> bool {
        now_ms.saturating_sub(self.cycle.start_ms) >= self.cycle.day().ms()
    }

    fn is_behind(&self, now_ms: i64) -> bool {
        // Before a full day there is no rate yet, so compare against a straight-line target.
        if self.rate_is_measurable(now_ms) {
            self.steering_shortfall_daily(now_ms) > 0.0
        } else {
            self.achieved < self.promised_by(now_ms)
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in super::super) fn psp(connector: &str, reward: f64, remaining: f64) -> PspPlan {
        PspPlan {
            connector: connector.to_string(),
            reward,
            goal: remaining,
            achieved: 0.0,
            remaining,
            needed_daily: remaining / 10.0,
            routing_gives_daily: 0.0,
            needs_steering: true,
            steer_rate: 1.0,
            cycle: Cycle {
                start_ms: 0,
                end_ms: i64::MAX,
                day_secs: SECS_PER_DAY,
            },
            payment_value: None,
        }
    }

    #[test]
    fn flat_reward_on_a_count_contract_is_priced_per_payment() {
        let mut stripe = psp("stripe", 1000.0, 1000.0);
        stripe.payment_value = Some(PaymentValue {
            currency: Currency::USD,
            minor_scale: 100.0,
        });

        let budget = stripe.approval_budget(0.9, Some((100.0, &Currency::USD)));
        assert!((budget - 0.9 * 1000.0 / (1000.0 * 10_000.0)).abs() < 1e-12);
        assert!(stripe
            .approval_budget(0.9, Some((100.0, &Currency::EUR)))
            .is_infinite());
        assert!(stripe.approval_budget(0.9, None).is_infinite());
    }

    #[test]
    fn keep_affordable_drops_the_lowest_reward_first() {
        let psps = vec![
            psp("low", 100.0, 400.0),
            psp("high", 300.0, 400.0),
            psp("mid", 200.0, 400.0),
        ];
        let traffic = TrafficRates {
            typical_daily: 100.0,
            forward_daily: 100.0,
        };

        let (kept, dropped) = PspPlan::keep_affordable(psps, traffic, 10.0);

        let kept: Vec<&str> = kept.iter().map(|p| p.connector.as_str()).collect();
        let dropped: Vec<&str> = dropped.iter().map(|d| d.connector.as_str()).collect();
        assert_eq!(kept, ["high", "mid"]);
        assert_eq!(dropped, ["low"]);
    }
}

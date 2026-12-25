use crate::generics::Repository;
use chrono::{DateTime, Datelike, Months, NaiveDate, Utc};
use chrono_tz::Tz;
use diesel::{BoolExpressionMethods, ExpressionMethods};

use super::clock::{Cycle, MIN_TEST_CYCLE_DAYS, SECS_PER_DAY};
use super::inputs::{Commitment, CommitmentInputs};
use super::plan::PaymentValue;
use super::FEATURE_FLAG;
use crate::app::get_tenant_app_state;
use crate::euclid::types::StaticRoutingAlgorithm;
use crate::euclid::types::{AlgorithmType, RoutingAlgorithm, RoutingAlgorithmMapper};
use crate::euclid::volume_contract::{
    minor_unit_exponent, Amount, BillingCycle, BillingCycleType, CommitmentMetric, ContractStatus,
    ContractTerms, Reward, RoutingMode, TierRate, VolumeContract, VolumeContractConfig,
};
use crate::feedback::constants::kvRedis;
use crate::logger;
use crate::redis::feature::is_feature_enabled;
use crate::storage::backend::schema::routing_algorithm::dsl as algo_dsl;
use crate::storage::backend::schema::routing_algorithm_mapper::dsl as mapper_dsl;

const BPS: f64 = 10_000.0;

pub struct DslInputSource {
    pub test_day_secs: u64,
}

impl DslInputSource {
    pub async fn feature_enabled(&self, merchant_id: &str) -> bool {
        Self::feature_on(merchant_id).await
    }

    pub async fn load_configured(&self, merchant_id: &str) -> Option<CommitmentInputs> {
        let (config, anchor_ms, rule_id) = Self::active_config(merchant_id).await?;
        self.to_commitment_inputs(merchant_id, &config, anchor_ms, rule_id)
    }

    pub async fn load(&self, merchant_id: &str) -> Option<CommitmentInputs> {
        if self.feature_enabled(merchant_id).await {
            self.load_configured(merchant_id).await
        } else {
            None
        }
    }

    pub async fn list_active(&self) -> Vec<String> {
        Self::active_merchant_ids().await
    }

    async fn feature_on(merchant_id: &str) -> bool {
        is_feature_enabled(FEATURE_FLAG.to_string(), merchant_id.to_string(), kvRedis()).await
    }

    async fn active_config(merchant_id: &str) -> Option<(VolumeContractConfig, i64, String)> {
        let state = get_tenant_app_state().await;

        let mapper = RoutingAlgorithmMapper::find_optional(
            &state.db,
            mapper_dsl::created_by
                .eq(merchant_id.to_string())
                .and(mapper_dsl::algorithm_for.eq(AlgorithmType::VolumeCommitment.to_string())),
        )
        .await
        .ok()
        .flatten()?;

        let algorithm = RoutingAlgorithm::find_optional(
            &state.db,
            algo_dsl::id.eq(mapper.routing_algorithm_id.clone()),
        )
        .await
        .ok()
        .flatten()?;

        let anchor_ms = algorithm.modified_at.assume_utc().unix_timestamp() * 1000;

        match serde_json::from_str::<StaticRoutingAlgorithm>(&algorithm.algorithm_data) {
            Ok(StaticRoutingAlgorithm::VolumeContract(config)) => {
                Some((*config, anchor_ms, algorithm.id.clone()))
            }
            Ok(_) => {
                logger::error!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    "the volume_commitment slot holds a non-contract algorithm; ignoring it"
                );
                None
            }
            Err(error) => {
                logger::error!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    "could not parse the active volume contract: {error}"
                );
                None
            }
        }
    }

    async fn active_merchant_ids() -> Vec<String> {
        let state = get_tenant_app_state().await;
        let rows: Vec<RoutingAlgorithmMapper> = RoutingAlgorithmMapper::find_all(
            &state.db,
            mapper_dsl::algorithm_for.eq(AlgorithmType::VolumeCommitment.to_string()),
        )
        .await
        .unwrap_or_default();

        rows.into_iter().map(|row| row.created_by).collect()
    }

    fn to_commitment_inputs(
        &self,
        merchant_id: &str,
        config: &VolumeContractConfig,
        anchor_ms: i64,
        rule_id: String,
    ) -> Option<CommitmentInputs> {
        if config.routing_mode != RoutingMode::PaceGuarded {
            logger::warn!(
                tag = "volume_commitment",
                merchant_id = merchant_id,
                "routing_mode {:?} is not implemented; this merchant is not steered",
                config.routing_mode
            );
            None
        } else {
            let expected_daily_traffic = Self::canonical(&config.expected_daily_traffic)?;
            let minor_scale = 10f64.powi(minor_unit_exponent(&config.currency.denomination) as i32);
            // A flat reward on a count contract is priced per payment, so it needs the payment's value.
            let count_value =
                matches!(config.metric, CommitmentMetric::Volume).then(|| PaymentValue {
                    currency: config.currency.denomination.clone(),
                    minor_scale,
                });

            let commitments: Vec<Commitment> = config
                .volume_contracts
                .iter()
                .filter(|contract| contract.status == ContractStatus::Active)
                .filter_map(|contract| {
                    self.to_commitment(merchant_id, contract, anchor_ms, count_value.as_ref())
                })
                .collect();

            (!commitments.is_empty()).then(|| CommitmentInputs {
                merchant_id: merchant_id.to_string(),
                contract_anchor_ms: anchor_ms,
                contract_rule_id: rule_id,
                tolerance: f64::from(config.tolerance_bps.0) / BPS,
                expected_daily_traffic,
                forecast_interval_secs: config.forecast_interval_secs.map(u64::from),
                currency: matches!(config.metric, CommitmentMetric::Gmv)
                    .then(|| config.currency.denomination.to_string()),
                amount_scale: match config.metric {
                    CommitmentMetric::Gmv => minor_scale,
                    CommitmentMetric::Volume => 1.0,
                },
                commitments,
            })
        }
    }

    fn to_commitment(
        &self,
        merchant_id: &str,
        contract: &VolumeContract,
        anchor_ms: i64,
        count_value: Option<&PaymentValue>,
    ) -> Option<Commitment> {
        let payment_value = match &contract.terms {
            ContractTerms::Lumpsum(terms) if matches!(terms.reward, Reward::Flat(_)) => {
                count_value.cloned()
            }
            _ => None,
        };
        let terms: Result<(f64, f64, String), &str> = match &contract.terms {
            ContractTerms::Lumpsum(terms) => {
                let goal = Self::canonical(&terms.target)?;
                Ok((
                    goal,
                    Self::reward_amount(&terms.reward, goal)?,
                    Self::reward_note(&terms.reward),
                ))
            }
            ContractTerms::Tiered(terms) => {
                let tier = terms.tiers.iter().find(|tier| tier.targeted)?;
                let goal = Self::canonical(&tier.threshold)?;
                match &tier.rate {
                    TierRate::Retroactive(rate) => Ok((
                        goal,
                        goal * f64::from(rate.rebate_bps) / BPS,
                        format!(
                            "{} rebate, tier",
                            Self::pct_label(f64::from(rate.rebate_bps))
                        ),
                    )),
                    TierRate::Marginal(_) => Err("its targeted tier is marginal"),
                }
            }
            ContractTerms::MinCommitment(_) => Err("min_commitment terms are not supported"),
        };

        let paced = terms.and_then(|terms| {
            Self::resolve_cycle(
                &contract.billing_cycle,
                Utc::now(),
                anchor_ms,
                self.test_day_secs,
            )
            .map(|cycle| (terms, cycle))
            .ok_or("its billing cycle could not be resolved")
        });

        match paced {
            Ok(((goal, reward, reward_note), cycle)) => Some(Commitment {
                connector: contract.connector.clone(),
                goal,
                reward,
                reward_note,
                cycle,
                payment_value,
                timezone: contract.billing_cycle.timezone.clone(),
            }),
            Err(why) => {
                logger::warn!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    connector = contract.connector.as_str(),
                    "contract {} is not being paced: {why}",
                    contract.id
                );
                None
            }
        }
    }

    fn reward_note(reward: &Reward) -> String {
        match reward {
            Reward::Flat(_) => "lump sum".to_string(),
            Reward::Percentage(pct) => {
                format!("{} rebate", Self::pct_label(f64::from(pct.rebate_bps)))
            }
        }
    }

    fn pct_label(bps: f64) -> String {
        let pct = bps / 100.0;
        let text = format!("{pct:.2}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        format!("{text}%")
    }

    fn reward_amount(reward: &Reward, goal: f64) -> Option<f64> {
        match reward {
            Reward::Flat(flat) => Self::canonical(&flat.flat_amount),
            Reward::Percentage(pct) => Some(goal * f64::from(pct.rebate_bps) / BPS),
        }
    }

    fn canonical(amount: &Amount) -> Option<f64> {
        amount.as_canonical().map(|value| value as f64)
    }

    fn resolve_cycle(
        cycle: &BillingCycle,
        now: DateTime<Utc>,
        anchor_ms: i64,
        test_day_secs: u64,
    ) -> Option<Cycle> {
        if cycle.cycle_type == BillingCycleType::TestMinutes {
            let days = u32::from(cycle.anchor).max(MIN_TEST_CYCLE_DAYS);
            let day_secs = test_day_secs.max(1);
            let span_ms = i64::from(days) * i64::try_from(day_secs).unwrap_or(60) * 1000;
            let elapsed = now.timestamp_millis().saturating_sub(anchor_ms).max(0);
            let start_ms = anchor_ms + (elapsed / span_ms) * span_ms;
            Some(Cycle {
                start_ms,
                end_ms: start_ms + span_ms,
                day_secs,
            })
        } else {
            Self::calendar_cycle(cycle, now)
        }
    }

    fn calendar_cycle(cycle: &BillingCycle, now: DateTime<Utc>) -> Option<Cycle> {
        let tz: Tz = cycle.timezone.parse().ok()?;
        let today = now.with_timezone(&tz).date_naive();
        let anchor = u32::from(cycle.anchor);

        let (start, span) = match cycle.cycle_type {
            BillingCycleType::CalendarMonth => {
                let this_month = Self::clamped(today.year(), today.month(), anchor)?;
                let start = if today >= this_month {
                    this_month
                } else {
                    let previous =
                        Self::first_of_month(today)?.checked_sub_months(Months::new(1))?;
                    Self::clamped(previous.year(), previous.month(), anchor)?
                };
                Some((start, Months::new(1)))
            }
            BillingCycleType::CalendarQuarter => {
                let month_index = i64::from(today.year()) * 12 + i64::from(today.month()) - 1;
                let offset = (month_index - (i64::from(anchor) - 1)).rem_euclid(3);
                Some((
                    Self::from_month_index(month_index - offset)?,
                    Months::new(3),
                ))
            }
            BillingCycleType::CalendarYear => {
                let year = if today.month() >= anchor {
                    today.year()
                } else {
                    today.year() - 1
                };
                Some((NaiveDate::from_ymd_opt(year, anchor, 1)?, Months::new(12)))
            }
            BillingCycleType::TestMinutes => None,
        }?;

        let end = start.checked_add_months(span)?;
        Some(Cycle {
            start_ms: Self::start_of_day_ms(start, &tz),
            end_ms: Self::start_of_day_ms(end, &tz),
            day_secs: SECS_PER_DAY,
        })
    }

    fn start_of_day_ms(date: NaiveDate, tz: &Tz) -> i64 {
        use chrono::TimeZone;
        date.and_hms_opt(0, 0, 0).map_or(0, |midnight| {
            tz.from_local_datetime(&midnight)
                .earliest()
                .map(|dt| dt.timestamp_millis())
                .unwrap_or_else(|| midnight.and_utc().timestamp_millis())
        })
    }

    // Anchor 31 in a 30-day month falls on the 30th.
    fn clamped(year: i32, month: u32, day: u32) -> Option<NaiveDate> {
        let first = NaiveDate::from_ymd_opt(year, month, 1)?;
        let last_day = first.checked_add_months(Months::new(1))?.pred_opt()?.day();
        NaiveDate::from_ymd_opt(year, month, day.min(last_day))
    }

    fn first_of_month(date: NaiveDate) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(date.year(), date.month(), 1)
    }

    fn from_month_index(index: i64) -> Option<NaiveDate> {
        let year = i32::try_from(index.div_euclid(12)).ok()?;
        let month = u32::try_from(index.rem_euclid(12)).ok()? + 1;
        NaiveDate::from_ymd_opt(year, month, 1)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn month_anchor_past_the_month_end_falls_on_its_last_day() {
        let cycle = BillingCycle {
            cycle_type: BillingCycleType::CalendarMonth,
            anchor: 31,
            timezone: "UTC".to_string(),
            proration: Default::default(),
        };
        let mid_february = Utc.with_ymd_and_hms(2026, 2, 15, 0, 0, 0).single();

        assert_eq!(
            mid_february.and_then(|now| DslInputSource::calendar_cycle(&cycle, now)),
            Some(Cycle {
                start_ms: 1_769_817_600_000,
                end_ms: 1_772_236_800_000,
                day_secs: SECS_PER_DAY,
            })
        );
    }
}

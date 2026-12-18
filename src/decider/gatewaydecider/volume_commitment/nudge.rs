use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::plan::{PspPlan, SteeringPlan};
use crate::types::currency::Currency;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VolumeSteerOutcome {
    Steered,
    SrPrevailed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SteerBlock {
    AlreadyChosen,
    NotOffered,
    CycleClosed,
    OutsideTolerance,
    LostRoll,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlockedCommitment {
    pub connector: String,
    pub gate: SteerBlock,
}

impl BlockedCommitment {
    fn new(connector: &str, gate: SteerBlock) -> Self {
        Self {
            connector: connector.to_string(),
            gate,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeSteerInfo {
    pub outcome: VolumeSteerOutcome,
    pub reason: String,
    pub sr_head: Option<String>,
    pub chosen: Option<String>,
    pub sr_gap_conceded: Option<f64>,
    pub steer_rate: Option<f64>,
    pub steering_count: usize,
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<BlockedCommitment>,
}

#[derive(Debug, Clone)]
pub struct NudgeOutcome {
    pub chosen: Option<String>,
    pub fallbacks: Vec<String>,
    pub info: VolumeSteerInfo,
}

enum SteerReason<'a> {
    NoPsps,
    PlanStale,
    KeptAlreadyBehind {
        psp: &'a str,
    },
    Steered {
        psp: &'a str,
        sr_head: &'a str,
        approval_given_up: f64,
    },
    AllOnTrack,
    NoneQualified,
}

impl SteerReason<'_> {
    fn message(&self) -> String {
        match self {
            Self::NoPsps => "No PSPs to choose from.".to_string(),
            Self::PlanStale => "Plan expired; normal routing used.".to_string(),
            Self::KeptAlreadyBehind { psp } => {
                format!("Kept on {psp}: already chosen and behind its commitment.")
            }
            Self::Steered {
                psp,
                sr_head,
                approval_given_up,
            } => format!(
                "Steered to {psp} to meet its commitment; {approval_given_up:.4} lower approval \
                 than {sr_head}."
            ),
            Self::AllOnTrack => "All commitments on track; normal routing used.".to_string(),
            Self::NoneQualified => "No behind PSP qualified; normal routing used.".to_string(),
        }
    }
}

impl NudgeOutcome {
    fn keep_routing_choice(
        best_psp: Option<String>,
        reason: SteerReason<'_>,
        steering_count: usize,
        blocked: Vec<BlockedCommitment>,
    ) -> Self {
        Self {
            chosen: None,
            fallbacks: Vec::new(),
            info: VolumeSteerInfo {
                outcome: VolumeSteerOutcome::SrPrevailed,
                reason: reason.message(),
                sr_head: best_psp.clone(),
                chosen: best_psp,
                sr_gap_conceded: None,
                steer_rate: None,
                steering_count,
                run_id: None,
                blocked,
            },
        }
    }
}

struct Scores<'a>(&'a HashMap<String, f64>);

impl Scores<'_> {
    fn routing_choice(&self, picked: Option<&str>) -> Option<(String, f64)> {
        picked
            .and_then(|psp| {
                self.0
                    .get(psp)
                    .filter(|score| score.is_finite())
                    .map(|score| (psp.to_string(), *score))
            })
            .or_else(|| self.highest())
    }

    fn highest(&self) -> Option<(String, f64)> {
        self.0
            .iter()
            .filter(|(_, score)| score.is_finite())
            .min_by(Self::by_score_desc)
            .map(|(psp, score)| (psp.clone(), *score))
    }

    fn others_than(&self, chosen: &str) -> Vec<String> {
        let mut rest: Vec<(&String, &f64)> =
            self.0.iter().filter(|(psp, _)| *psp != chosen).collect();
        rest.sort_by(Self::by_score_desc);
        rest.into_iter().map(|(psp, _)| psp.clone()).collect()
    }

    fn by_score_desc(a: &(&String, &f64), b: &(&String, &f64)) -> std::cmp::Ordering {
        b.1.partial_cmp(a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(b.0))
    }
}

enum PspCheck {
    Blocked(SteerBlock),
    KeepChosen,
    Steer { approval_given_up: f64 },
}

impl SteeringPlan {
    pub fn nudge(
        &self,
        scores: &HashMap<String, f64>,
        routing_picked: Option<&str>,
        payment: Option<(f64, &Currency)>,
        now: DateTime<Utc>,
        roll: &mut impl FnMut() -> f64,
    ) -> NudgeOutcome {
        let scores = Scores(scores);
        let steering_count = self.needing_steering().count();

        match scores.routing_choice(routing_picked) {
            None => NudgeOutcome::keep_routing_choice(
                None,
                SteerReason::NoPsps,
                steering_count,
                Vec::new(),
            ),
            Some((best_psp, _)) if self.is_stale(now.timestamp()) => {
                NudgeOutcome::keep_routing_choice(
                    Some(best_psp),
                    SteerReason::PlanStale,
                    steering_count,
                    Vec::new(),
                )
            }
            Some((best_psp, best_score)) => self.steer(
                &scores,
                best_psp,
                best_score,
                payment,
                now,
                roll,
                steering_count,
            ),
        }
    }

    fn steer(
        &self,
        scores: &Scores<'_>,
        best_psp: String,
        best_score: f64,
        payment: Option<(f64, &Currency)>,
        now: DateTime<Utc>,
        roll: &mut impl FnMut() -> f64,
        steering_count: usize,
    ) -> NudgeOutcome {
        let mut blocked: Vec<BlockedCommitment> = Vec::new();
        let decided = self.needing_steering().find_map(|psp| {
            match self.check(
                psp,
                scores,
                &best_psp,
                best_score,
                payment,
                now.timestamp_millis(),
                roll,
            ) {
                PspCheck::Blocked(gate) => {
                    blocked.push(BlockedCommitment::new(&psp.connector, gate));
                    None
                }
                PspCheck::KeepChosen => {
                    blocked.push(BlockedCommitment::new(
                        &psp.connector,
                        SteerBlock::AlreadyChosen,
                    ));
                    Some((psp, PspCheck::KeepChosen))
                }
                steer => Some((psp, steer)),
            }
        });

        match decided {
            Some((psp, PspCheck::Steer { approval_given_up })) => NudgeOutcome {
                chosen: Some(psp.connector.clone()),
                fallbacks: scores.others_than(&psp.connector),
                info: VolumeSteerInfo {
                    outcome: VolumeSteerOutcome::Steered,
                    reason: SteerReason::Steered {
                        psp: &psp.connector,
                        sr_head: &best_psp,
                        approval_given_up,
                    }
                    .message(),
                    sr_head: Some(best_psp),
                    chosen: Some(psp.connector.clone()),
                    sr_gap_conceded: Some(approval_given_up),
                    steer_rate: Some(psp.steer_rate),
                    steering_count,
                    run_id: Some(self.run_id.clone()),
                    blocked,
                },
            },
            Some((psp, _)) => NudgeOutcome::keep_routing_choice(
                Some(best_psp.clone()),
                SteerReason::KeptAlreadyBehind {
                    psp: &psp.connector,
                },
                steering_count,
                blocked,
            ),
            None if steering_count == 0 => NudgeOutcome::keep_routing_choice(
                Some(best_psp),
                SteerReason::AllOnTrack,
                steering_count,
                blocked,
            ),
            None => NudgeOutcome::keep_routing_choice(
                Some(best_psp),
                SteerReason::NoneQualified,
                steering_count,
                blocked,
            ),
        }
    }

    fn check(
        &self,
        psp: &PspPlan,
        scores: &Scores<'_>,
        best_psp: &str,
        best_score: f64,
        payment: Option<(f64, &Currency)>,
        now_ms: i64,
        roll: &mut impl FnMut() -> f64,
    ) -> PspCheck {
        match scores.0.get(&psp.connector) {
            None => PspCheck::Blocked(SteerBlock::NotOffered),
            Some(_) if psp.cycle.is_closed(now_ms) => PspCheck::Blocked(SteerBlock::CycleClosed),
            Some(_) if psp.connector == best_psp => PspCheck::KeepChosen,
            Some(&score) => {
                let approval_given_up = (best_score - score).max(0.0);
                let budget = self.tolerance.min(psp.approval_budget(score, payment));
                if approval_given_up > budget {
                    PspCheck::Blocked(SteerBlock::OutsideTolerance)
                } else if roll() >= psp.steer_rate {
                    PspCheck::Blocked(SteerBlock::LostRoll)
                } else {
                    PspCheck::Steer { approval_given_up }
                }
            }
        }
    }
}

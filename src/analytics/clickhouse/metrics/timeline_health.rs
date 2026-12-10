//! Which story intervals are unhealthy and why, judged per minute-scale interval; volume never.

use std::collections::{BTreeMap, BTreeSet};

use crate::analytics::models::{
    TimelineApiError, TimelineBucketHealth, TimelineDimension, TimelineFailureReason,
    TimelinePoint, TimelineRowHealth, TimelineSeverity, TimelineSignal, TimelineSignalKind,
};

use super::incident_explain::significance::failure_tail;
use super::incident_explain::MAX_CHANCE;

/// Percentage points below the usual approval rate for each severity.
struct DropThresholds {
    critical: f64,
    warning: f64,
    notice: f64,
}

/// Every payment: big enough that a smaller dip matters.
const AUTH_DROP: DropThresholds = DropThresholds {
    critical: 25.0,
    warning: 12.0,
    notice: 6.0,
};
/// A connector or one value: smaller and noisier.
const CONNECTOR_DROP: DropThresholds = DropThresholds {
    critical: 40.0,
    warning: 20.0,
    notice: 10.0,
};
const AUTH_MIN_OUTCOMES: i64 = 8;
const CONNECTOR_MIN_OUTCOMES: i64 = 5;
const SEGMENT_MIN_OUTCOMES: i64 = 5;
/// A value is only called out when its drop is this much worse than the whole interval's.
const SEGMENT_EXCESS_PP: f64 = 10.0;
/// A thin interval is judged together with up to this many intervals ending at it.
const POOL_BUCKETS: usize = 3;
/// Re-estimates of the usual rate; each drops the intervals significantly bad against the last.
const BASELINE_PASSES: usize = 4;
/// Outcomes are expected within this long; older intervals with many missing ones are flagged.
const OUTCOME_SETTLE_MS: i64 = 60 * 60 * 1000;
const MIN_API_ERRORS: i64 = 3;
const MIN_PENDING_PAYMENTS: i64 = 10;
const PENDING_SHARE: f64 = 0.3;

pub struct Input<'a> {
    pub dimension: TimelineDimension,
    pub start_ms: i64,
    pub end_ms: i64,
    pub bucket_ms: i64,
    pub now_ms: i64,
    /// The chart's points, in `bucket_ms` intervals.
    pub points: &'a [TimelinePoint],
    /// Points at the interval approval is judged at, and that interval (a divisor of `bucket_ms`).
    pub detection: (&'a [TimelinePoint], i64),
    pub failure_reasons: &'a [TimelineFailureReason],
    pub api_errors: &'a [TimelineApiError],
}

/// Outcomes of a group of payments.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    success: i64,
    failure: i64,
    pending: i64,
}

impl Counts {
    fn add(&mut self, other: Self) {
        self.success += other.success;
        self.failure += other.failure;
        self.pending += other.pending;
    }

    fn outcomes(self) -> i64 {
        self.success + self.failure
    }

    fn total(self) -> i64 {
        self.outcomes() + self.pending
    }

    /// Approval in percent, None without outcomes.
    fn approval(self) -> Option<f64> {
        (self.outcomes() > 0).then(|| self.success as f64 * 100.0 / self.outcomes() as f64)
    }

    /// Failing this often at `usual` approval would happen by chance less than `chance`.
    fn unlikely_at(self, usual: f64, chance: f64) -> bool {
        let fail_rate = (1.0 - usual / 100.0).clamp(0.01, 0.99);
        let (failure, outcomes) = (self.failure.max(0) as u64, self.outcomes().max(0) as u64);
        failure_tail(failure, outcomes, fail_rate) < chance
    }
}

impl From<&TimelinePoint> for Counts {
    fn from(point: &TimelinePoint) -> Self {
        Self {
            success: point.success,
            failure: point.failure,
            pending: point.pending,
        }
    }
}

/// Counts per interval start.
type Series = BTreeMap<i64, Counts>;

/// The flagged intervals of every payment, then of each value of the split.
pub fn assess(input: &Input<'_>) -> Vec<TimelineRowHealth> {
    let all = judge(input, None, &[]);
    let windows = incident_windows(&all, input.bucket_ms);
    let values: BTreeSet<&str> = input
        .points
        .iter()
        .map(|point| point.value.as_str())
        .collect();
    std::iter::once((None, all))
        .chain(
            values
                .into_iter()
                .map(|value| (Some(value), judge(input, Some(value), &windows))),
        )
        .filter(|(_, buckets)| !buckets.is_empty())
        .map(|(value, buckets)| TimelineRowHealth {
            value: value.map(str::to_string),
            buckets: buckets
                .into_iter()
                .map(|(bucket_ms, mut signals)| {
                    signals.sort_by_key(|signal| std::cmp::Reverse(signal.severity));
                    TimelineBucketHealth {
                        bucket_ms,
                        severity: signals[0].severity,
                        signals,
                    }
                })
                .collect(),
        })
        .collect()
}

/// One row's flagged intervals: every payment (`row` None) or one value of the split.
fn judge(
    input: &Input<'_>,
    row: Option<&str>,
    windows: &[(i64, i64)],
) -> BTreeMap<i64, Vec<TimelineSignal>> {
    let in_row = |point: &&TimelinePoint| row.is_none_or(|value| point.value == value);
    let mut flagged = rolled_up(input, detect(input, row));

    // What each signal's interval holds: its failed payments and the reason most of them gave.
    let mut display = Grouped::default();
    for point in input.points.iter().filter(in_row) {
        display.add(point);
    }
    let mut reasons: BTreeMap<(i64, &str, &str), BTreeMap<&str, i64>> = BTreeMap::new();
    for reason in input
        .failure_reasons
        .iter()
        .filter(|reason| row.is_none_or(|value| reason.value == value))
    {
        let keys = [
            (reason.bucket_ms, "connector", reason.connector.as_str()),
            (reason.bucket_ms, "value", reason.value.as_str()),
        ];
        for key in keys {
            *reasons
                .entry(key)
                .or_default()
                .entry(reason.reason.as_str())
                .or_default() += reason.count;
        }
    }
    let top_reason = |key: (i64, &str, &str)| {
        reasons.get(&key).and_then(|counts| {
            counts
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(reason, _)| (*reason).to_string())
        })
    };
    for (bucket_ms, signals) in &mut flagged {
        for signal in signals.iter_mut() {
            let (counts, reason) = match (&signal.connector, &signal.value) {
                (Some(connector), _) => (
                    display.connector(*bucket_ms, connector),
                    top_reason((*bucket_ms, "connector", connector)),
                ),
                (_, Some(value)) => (
                    display.value(*bucket_ms, value),
                    top_reason((*bucket_ms, "value", value)),
                ),
                _ => (display.row(*bucket_ms), None),
            };
            signal.payments = counts.failure;
            signal.reason = reason;
        }
    }

    let starts = bucket_starts(input.start_ms, input.end_ms, input.bucket_ms);
    if row.is_none() {
        add_api_errors(input, &display, &mut flagged);
    }
    for at in &starts {
        let counts = display.row(*at);
        let settled = at + input.bucket_ms <= input.now_ms - OUTCOME_SETTLE_MS;
        if settled
            && counts.total() >= MIN_PENDING_PAYMENTS
            && counts.pending as f64 / counts.total() as f64 >= PENDING_SHARE
        {
            flagged.entry(*at).or_default().push(TimelineSignal {
                payments: counts.pending,
                ..signal(TimelineSignalKind::Pending, TimelineSeverity::Notice)
            });
        }
    }

    // A value too thin to judge per interval is judged over each merchant-wide incident instead.
    for &(window_start, window_end) in windows {
        let inside = |at: &i64| (window_start..window_end).contains(at);
        let already = flagged.iter().any(|(at, signals)| {
            inside(at)
                && signals.iter().any(|signal| {
                    matches!(
                        signal.kind,
                        TimelineSignalKind::Auth | TimelineSignalKind::Connector
                    )
                })
        });
        let mut pooled = Counts::default();
        let mut outside = Vec::new();
        for at in &starts {
            if inside(at) {
                pooled.add(display.row(*at));
            } else {
                outside.push(display.row(*at));
            }
        }
        if already || pooled.outcomes() < CONNECTOR_MIN_OUTCOMES {
            continue;
        }
        let Some(usual) = usual_rate(outside.iter().copied())
            .or_else(|| usual_rate(starts.iter().map(|at| display.row(*at))))
        else {
            continue;
        };
        let severity = dip_severity(usual, pooled, &CONNECTOR_DROP, MAX_CHANCE);
        if severity == TimelineSeverity::Ok {
            continue;
        }
        for at in starts.iter().filter(|at| inside(at)) {
            let counts = display.row(*at);
            if counts.outcomes() == 0 {
                continue;
            }
            flagged.entry(*at).or_default().push(TimelineSignal {
                payments: counts.failure,
                flagged_ms: Some(window_end - window_start),
                across_incident: true,
                ..approval_signal(TimelineSignalKind::Auth, severity, pooled, usual)
            });
        }
    }
    flagged
}

/// Approval signals per detection interval, before they are rolled up into the chart's.
fn detect(input: &Input<'_>, row: Option<&str>) -> Vec<(i64, TimelineSignal)> {
    let (points, size) = input.detection;
    let mut grouped = Grouped::default();
    for point in points
        .iter()
        .filter(|point| row.is_none_or(|value| point.value == value))
    {
        grouped.add(point);
    }
    let starts = bucket_starts(input.start_ms, input.end_ms, size);
    // Many small intervals in each bar: each one must be that much less likely to be chance.
    let chance = MAX_CHANCE / (input.bucket_ms / size).max(1) as f64;
    let row_usual = usual_rate(grouped.rows.values().copied());
    let connector_signals = !(row.is_some() && input.dimension == TimelineDimension::Connector);
    let segment_signals = row.is_none() && input.dimension != TimelineDimension::Connector;
    let usual_of = |series: &BTreeMap<String, Series>| -> BTreeMap<String, Option<f64>> {
        series
            .iter()
            .map(|(name, by_bucket)| (name.clone(), usual_rate(by_bucket.values().copied())))
            .collect()
    };
    let connector_usual = usual_of(&grouped.connectors);
    let value_usual = usual_of(&grouped.values);
    let row_thresholds = if row.is_none() {
        &AUTH_DROP
    } else {
        &CONNECTOR_DROP
    };

    let mut found = Vec::new();
    for index in 0..starts.len() {
        let at = starts[index];
        let mut row_drop = 0.0;
        if let Some(usual) = row_usual {
            if let Some(sample) = sample_at(&grouped.rows, &starts, index, AUTH_MIN_OUTCOMES, usual)
            {
                row_drop = usual - sample.approval().unwrap_or(usual);
                let severity = dip_severity(usual, sample, row_thresholds, chance);
                if severity != TimelineSeverity::Ok {
                    found.push((
                        at,
                        approval_signal(TimelineSignalKind::Auth, severity, sample, usual),
                    ));
                }
            }
        }
        if connector_signals {
            for (name, series) in &grouped.connectors {
                let Some(Some(usual)) = connector_usual.get(name).copied() else {
                    continue;
                };
                let Some(sample) = sample_at(series, &starts, index, CONNECTOR_MIN_OUTCOMES, usual)
                else {
                    continue;
                };
                let severity = dip_severity(usual, sample, &CONNECTOR_DROP, chance);
                if severity != TimelineSeverity::Ok {
                    found.push((
                        at,
                        TimelineSignal {
                            connector: Some(name.clone()),
                            ..approval_signal(
                                TimelineSignalKind::Connector,
                                severity,
                                sample,
                                usual,
                            )
                        },
                    ));
                }
            }
        }
        if segment_signals {
            for (value, series) in &grouped.values {
                let Some(Some(usual)) = value_usual.get(value).copied() else {
                    continue;
                };
                let Some(sample) = sample_at(series, &starts, index, SEGMENT_MIN_OUTCOMES, usual)
                else {
                    continue;
                };
                let drop = usual - sample.approval().unwrap_or(usual);
                if drop - row_drop.max(0.0) < SEGMENT_EXCESS_PP {
                    continue;
                }
                let severity = dip_severity(usual, sample, &CONNECTOR_DROP, chance);
                if severity != TimelineSeverity::Ok {
                    found.push((
                        at,
                        TimelineSignal {
                            value: Some(value.clone()),
                            ..approval_signal(TimelineSignalKind::Segment, severity, sample, usual)
                        },
                    ));
                }
            }
        }
    }
    found
}

/// Folds detection signals into chart intervals: the worst per kind, connector and value.
fn rolled_up(
    input: &Input<'_>,
    found: Vec<(i64, TimelineSignal)>,
) -> BTreeMap<i64, Vec<TimelineSignal>> {
    let size = input.detection.1;
    let mut worst: BTreeMap<
        (i64, TimelineSignalKind, Option<String>, Option<String>),
        (TimelineSignal, i64),
    > = BTreeMap::new();
    for (at, signal) in found {
        let bucket = at - at.rem_euclid(input.bucket_ms);
        let key = (
            bucket,
            signal.kind,
            signal.connector.clone(),
            signal.value.clone(),
        );
        match worst.get_mut(&key) {
            Some((kept, count)) => {
                *count += 1;
                let rank = |s: &TimelineSignal| (s.severity, s.failed.unwrap_or(0));
                if rank(&signal) > rank(kept) {
                    *kept = signal;
                }
            }
            None => {
                worst.insert(key, (signal, 1));
            }
        }
    }
    let mut flagged: BTreeMap<i64, Vec<TimelineSignal>> = BTreeMap::new();
    for ((bucket, ..), (signal, count)) in worst {
        flagged.entry(bucket).or_default().push(TimelineSignal {
            flagged_ms: Some(count * size),
            ..signal
        });
    }
    flagged
}

/// Requests the routing API rejected, merchant-wide, as a share of the interval's traffic.
fn add_api_errors(
    input: &Input<'_>,
    display: &Grouped,
    flagged: &mut BTreeMap<i64, Vec<TimelineSignal>>,
) {
    let mut by_bucket: BTreeMap<i64, (i64, &TimelineApiError)> = BTreeMap::new();
    for error in input.api_errors {
        let entry = by_bucket.entry(error.bucket_ms).or_insert((0, error));
        entry.0 += error.count;
        if error.count > entry.1.count {
            entry.1 = error;
        }
    }
    for (bucket_ms, (count, top)) in by_bucket {
        if count < MIN_API_ERRORS {
            continue;
        }
        let share = count as f64 / (count + display.row(bucket_ms).total()) as f64;
        let severity = if share >= 0.2 {
            TimelineSeverity::Critical
        } else if share >= 0.05 {
            TimelineSeverity::Warning
        } else {
            TimelineSeverity::Notice
        };
        let message = if top.error_message.is_empty() {
            &top.error_code
        } else {
            &top.error_message
        };
        flagged.entry(bucket_ms).or_default().push(TimelineSignal {
            payments: count,
            reason: (!message.is_empty()).then(|| message.clone()),
            error_code: (!top.error_code.is_empty()).then(|| top.error_code.clone()),
            ..signal(TimelineSignalKind::ApiErrors, severity)
        });
    }
}

/// Stretches of consecutive intervals where every payment's approval was flagged.
fn incident_windows(all: &BTreeMap<i64, Vec<TimelineSignal>>, bucket_ms: i64) -> Vec<(i64, i64)> {
    let mut windows: Vec<(i64, i64)> = Vec::new();
    for (at, signals) in all {
        let approval = signals.iter().any(|signal| {
            matches!(
                signal.kind,
                TimelineSignalKind::Auth
                    | TimelineSignalKind::Connector
                    | TimelineSignalKind::Segment
            )
        });
        if !approval {
            continue;
        }
        match windows.last_mut() {
            Some((_, end)) if *end == *at => *end = at + bucket_ms,
            _ => windows.push((*at, at + bucket_ms)),
        }
    }
    windows
}

/// A row's counts per interval, and per connector and per value within it.
#[derive(Default)]
struct Grouped {
    rows: Series,
    connectors: BTreeMap<String, Series>,
    values: BTreeMap<String, Series>,
}

impl Grouped {
    fn add(&mut self, point: &TimelinePoint) {
        let counts = Counts::from(point);
        self.rows.entry(point.bucket_ms).or_default().add(counts);
        self.connectors
            .entry(point.connector.clone())
            .or_default()
            .entry(point.bucket_ms)
            .or_default()
            .add(counts);
        self.values
            .entry(point.value.clone())
            .or_default()
            .entry(point.bucket_ms)
            .or_default()
            .add(counts);
    }

    fn row(&self, at: i64) -> Counts {
        self.rows.get(&at).copied().unwrap_or_default()
    }

    fn connector(&self, at: i64, name: &str) -> Counts {
        lookup(&self.connectors, name, at)
    }

    fn value(&self, at: i64, value: &str) -> Counts {
        lookup(&self.values, value, at)
    }
}

fn lookup(series: &BTreeMap<String, Series>, name: &str, at: i64) -> Counts {
    series
        .get(name)
        .and_then(|by_bucket| by_bucket.get(&at))
        .copied()
        .unwrap_or_default()
}

/// The interval starts covering the window.
fn bucket_starts(start_ms: i64, end_ms: i64, size: i64) -> Vec<i64> {
    let first = start_ms - start_ms.rem_euclid(size);
    // An interval starting at end_ms has no time in the window.
    (0..)
        .map(|step| first + step * size)
        .take_while(|at| *at < end_ms.max(first + 1))
        .collect()
}

/// Interval `index`'s outcomes, pooled with earlier ones while too thin; fine ones are skipped.
fn sample_at(
    series: &Series,
    starts: &[i64],
    index: usize,
    min_outcomes: i64,
    usual: f64,
) -> Option<Counts> {
    let own = series.get(&starts[index]).copied()?;
    if own.outcomes() == 0 || own.approval()? >= usual {
        return None;
    }
    let mut pooled = Counts::default();
    for back in 0..POOL_BUCKETS.min(index + 1) {
        pooled.add(
            series
                .get(&starts[index - back])
                .copied()
                .unwrap_or_default(),
        );
        if pooled.outcomes() >= min_outcomes {
            return Some(pooled);
        }
    }
    None
}

/// Usual approval, re-pooled without significantly bad intervals until it settles.
fn usual_rate(intervals: impl Iterator<Item = Counts> + Clone) -> Option<f64> {
    let pooled = |list: &mut dyn Iterator<Item = Counts>| {
        let mut total = Counts::default();
        list.for_each(|counts| total.add(counts));
        total.approval()
    };
    let mut usual = pooled(&mut intervals.clone())?;
    for _ in 0..BASELINE_PASSES {
        let Some(next) = pooled(
            &mut intervals
                .clone()
                .filter(|counts| !counts.unlikely_at(usual, MAX_CHANCE)),
        ) else {
            break;
        };
        if next == usual {
            break;
        }
        usual = next;
    }
    Some(usual)
}

/// Severity of an approval dip: its size picks the level, once it is beyond chance.
fn dip_severity(
    usual: f64,
    sample: Counts,
    thresholds: &DropThresholds,
    chance: f64,
) -> TimelineSeverity {
    let Some(approval) = sample.approval() else {
        return TimelineSeverity::Ok;
    };
    if !sample.unlikely_at(usual, chance) {
        return TimelineSeverity::Ok;
    }
    let drop = usual - approval;
    if drop >= thresholds.critical {
        TimelineSeverity::Critical
    } else if drop >= thresholds.warning {
        TimelineSeverity::Warning
    } else if drop >= thresholds.notice {
        TimelineSeverity::Notice
    } else {
        TimelineSeverity::Ok
    }
}

fn signal(kind: TimelineSignalKind, severity: TimelineSeverity) -> TimelineSignal {
    TimelineSignal {
        kind,
        severity,
        connector: None,
        value: None,
        payments: 0,
        approval: None,
        usual_approval: None,
        failed: None,
        outcomes: None,
        flagged_ms: None,
        across_incident: false,
        reason: None,
        error_code: None,
    }
}

fn approval_signal(
    kind: TimelineSignalKind,
    severity: TimelineSeverity,
    sample: Counts,
    usual: f64,
) -> TimelineSignal {
    TimelineSignal {
        approval: sample.approval(),
        usual_approval: Some(usual),
        failed: Some(sample.failure),
        outcomes: Some(sample.outcomes()),
        ..signal(kind, severity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    fn point(
        bucket_ms: i64,
        value: &str,
        connector: &str,
        success: i64,
        failure: i64,
    ) -> TimelinePoint {
        TimelinePoint {
            bucket_ms,
            value: value.to_string(),
            connector: connector.to_string(),
            total: success + failure,
            success,
            failure,
            pending: 0,
        }
    }

    /// Per-minute points for a day: `minute` → (stripe, adyen) outcomes as (success, failure).
    fn day(per_minute: impl Fn(i64) -> [(i64, i64); 2]) -> Vec<TimelinePoint> {
        (0..1_440)
            .flat_map(|minute| {
                let [stripe, adyen] = per_minute(minute);
                [
                    point(minute * MINUTE, "stripe", "stripe", stripe.0, stripe.1),
                    point(minute * MINUTE, "adyen", "adyen", adyen.0, adyen.1),
                ]
            })
            .filter(|point| point.total > 0)
            .collect()
    }

    /// The day's minutes summed into 30-minute chart intervals.
    fn chart(minutes: &[TimelinePoint]) -> Vec<TimelinePoint> {
        let mut summed: BTreeMap<(i64, String), TimelinePoint> = BTreeMap::new();
        for minute in minutes {
            let at = minute.bucket_ms - minute.bucket_ms.rem_euclid(30 * MINUTE);
            let entry = summed
                .entry((at, minute.connector.clone()))
                .or_insert_with(|| point(at, &minute.value, &minute.connector, 0, 0));
            entry.success += minute.success;
            entry.failure += minute.failure;
            entry.total += minute.total;
        }
        summed.into_values().collect()
    }

    fn assess_day(minutes: &[TimelinePoint]) -> Vec<TimelineRowHealth> {
        let points = chart(minutes);
        assess(&Input {
            dimension: TimelineDimension::Connector,
            start_ms: 0,
            end_ms: 1_440 * MINUTE,
            bucket_ms: 30 * MINUTE,
            now_ms: 1_440 * MINUTE,
            points: &points,
            detection: (minutes, MINUTE),
            failure_reasons: &[],
            api_errors: &[],
        })
    }

    #[test]
    fn a_one_minute_outage_shows_on_a_day_view() {
        // 19 of 20 approve on each connector, except one minute where stripe fails everything.
        let minutes = day(|minute| {
            let stripe = if minute == 600 { (0, 20) } else { (19, 1) };
            [stripe, (19, 1)]
        });

        let health = assess_day(&minutes);

        let all = health
            .iter()
            .find(|row| row.value.is_none())
            .expect("every payment flagged");
        assert_eq!(all.buckets.len(), 1);
        let bucket = &all.buckets[0];
        assert_eq!(bucket.bucket_ms, 600 * MINUTE);
        let stripe = bucket
            .signals
            .iter()
            .find(|signal| signal.connector.as_deref() == Some("stripe"))
            .expect("stripe flagged");
        assert_eq!(stripe.severity, TimelineSeverity::Critical);
        assert_eq!(stripe.flagged_ms, Some(MINUTE));
        assert!(health
            .iter()
            .all(|row| row.value.as_deref() != Some("adyen")));
    }

    #[test]
    fn routing_moving_traffic_and_quiet_spells_flag_nothing() {
        // SR moves stripe's traffic to adyen at noon; everything stops for an hour in the evening.
        let minutes = day(|minute| match minute {
            1_080..1_140 => [(0, 0), (0, 0)],
            ..720 => [(19, 1), (4, 0)],
            _ => [(1, 0), (22, 1)],
        });

        assert!(assess_day(&minutes).is_empty());
    }
}

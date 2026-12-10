//! An incident's cost per currency, and that cost shared out over the page's split values.

use std::collections::BTreeMap;

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::models::{ExplanationImpact, TimelineDimension, TimelineValueImpact};

use super::super::query::{BindArg, BoundQueryBuilder, FilterClause, SqlFragment};
use super::incident_explain::{alias, fragment_columns, Outcomes, ATTRIBUTES};
use super::transaction_timeline::{StoryQuery, StoryScope};

const IMPACT_ROW_LIMIT: u64 = 5_000;

/// Settled payments per split value and currency, in or out of the slice, baseline or incident.
#[derive(Debug, Clone, Deserialize, Row)]
pub(crate) struct ImpactRow {
    incident: u8,
    in_slice: u8,
    split_value: String,
    currency: String,
    payments: u64,
    priced: u64,
    failed: u64,
    recovered: u64,
    // ifNull keeps the sums non-nullable: a sum over no priced payment is 0, not NULL.
    attempted_amount: f64,
    failed_amount: f64,
    recovered_amount: f64,
}

/// The slice's payments against the rest (which gives the prior), by value of `split` if given.
pub(crate) struct ImpactQuery<'a> {
    pub slice: &'a [(usize, String)],
    pub split: Option<TimelineDimension>,
}

impl StoryQuery for ImpactQuery<'_> {
    type Row = ImpactRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let currency = alias(TimelineDimension::Currency);
        let mut columns = fragment_columns();
        if self.split == Some(TimelineDimension::SrDimension) {
            let sr_dimension = TimelineDimension::SrDimension;
            columns.push((sr_dimension.column(), alias(sr_dimension)));
        }
        let split_value = self.split.map_or("''", alias);
        let fragment = flag_slice(scope.with_baseline().payments(&columns, true), self.slice);
        // Settled is the routed outcome; a failure a smart retry recovered is no longer failed.
        let mut builder = BoundQueryBuilder::from_fragment(fragment);
        builder.extend_selects([
            scope.incident_flag(),
            "in_slice".to_string(),
            format!("{split_value} AS split_value"),
            format!("{currency} AS currency"),
            "toUInt64(greatest(sum(n_success + n_failure), 0)) AS payments".to_string(),
            "toUInt64(greatest(sumIf(n_success + n_failure, isNotNull(amount)), 0)) AS priced"
                .to_string(),
            "toUInt64(greatest(sum(n_failure) - sum(n_recovered), 0)) AS failed".to_string(),
            "sum(n_recovered) AS recovered".to_string(),
            "toFloat64(ifNull(sum(amount * (n_success + n_failure)), 0)) AS attempted_amount"
                .to_string(),
            "toFloat64(greatest(ifNull(sum(amount * n_failure), 0) - ifNull(sum(amount * n_recovered), 0), 0)) \
             AS failed_amount"
                .to_string(),
            "toFloat64(ifNull(sum(amount * n_recovered), 0)) AS recovered_amount".to_string(),
        ]);
        builder.add_filter(FilterClause::raw(
            "n_success != 0 OR n_failure != 0 OR n_recovered != 0",
        ));
        builder.extend_group_bys(["incident", "in_slice", "split_value", "currency"]);
        builder.set_limit(Some(IMPACT_ROW_LIMIT));
        builder
    }
}

/// `fragment` with an `in_slice` column: 1 on payments matching every condition of `slice`.
fn flag_slice(fragment: SqlFragment, slice: &[(usize, String)]) -> SqlFragment {
    let predicate = if slice.is_empty() {
        "1".to_string()
    } else {
        slice
            .iter()
            .map(|(index, _)| format!("{} = ?", alias(ATTRIBUTES[*index])))
            .collect::<Vec<_>>()
            .join(" AND ")
    };
    // Binds follow the text: the slice values come before the fragment's own.
    let mut binds: Vec<BindArg> = slice
        .iter()
        .map(|(_, value)| BindArg::from(value.clone()))
        .collect();
    binds.extend(fragment.binds().iter().cloned());
    SqlFragment::with_binds(
        format!(
            "(SELECT *, toUInt8({predicate}) AS in_slice FROM {})",
            fragment.sql()
        ),
        binds,
    )
}

/// Sums of some rows.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    payments: u64,
    priced: u64,
    failed: u64,
    recovered: u64,
    attempted_amount: f64,
    failed_amount: f64,
    recovered_amount: f64,
}

impl Sums {
    fn add(&mut self, row: &ImpactRow) {
        self.payments += row.payments;
        self.priced += row.priced;
        self.failed += row.failed;
        self.recovered += row.recovered;
        self.attempted_amount += row.attempted_amount;
        self.failed_amount += row.failed_amount;
        self.recovered_amount += row.recovered_amount;
    }

    fn outcomes(&self) -> Outcomes {
        Outcomes {
            success: self.payments.saturating_sub(self.failed),
            failure: self.failed,
        }
    }

    /// The cost at `usual` failure rate: what failed beyond it.
    fn cost(&self, currency: &str, usual: f64) -> ExplanationImpact {
        ExplanationImpact {
            currency: currency.to_string(),
            payments: self.payments,
            priced_payments: self.priced,
            failed_payments: self.failed,
            excess_failed_payments: (self.failed as f64 - usual * self.payments as f64).max(0.0),
            attempted_amount: self.attempted_amount,
            failed_amount: self.failed_amount,
            excess_failed_amount: (self.failed_amount - usual * self.attempted_amount).max(0.0),
            recovered_payments: self.recovered,
            recovered_amount: self.recovered_amount,
        }
    }
}

/// The slice's cost per currency, and with `by_value` each value's share of it by excess failures.
pub(crate) fn costs(
    rows: &[ImpactRow],
    by_value: bool,
) -> (Vec<ExplanationImpact>, Vec<TimelineValueImpact>) {
    let mut everything = Sums::default();
    let mut slice_baseline = Sums::default();
    let mut totals: BTreeMap<&str, Sums> = BTreeMap::new();
    let mut values: BTreeMap<(&str, &str), Sums> = BTreeMap::new();
    for row in rows {
        match (row.incident, row.in_slice) {
            (0, 1) => {
                everything.add(row);
                slice_baseline.add(row);
            }
            (0, _) => everything.add(row),
            (_, 1) if row.payments > 0 => {
                totals.entry(&row.currency).or_default().add(row);
                values
                    .entry((&row.split_value, &row.currency))
                    .or_default()
                    .add(row);
            }
            _ => {}
        }
    }
    let prior = everything.failed as f64 / everything.payments.max(1) as f64;
    let usual = slice_baseline.outcomes().usual_fail_rate(prior);

    let mut impact: Vec<ExplanationImpact> = totals
        .iter()
        .map(|(currency, sums)| sums.cost(currency, usual))
        .collect();
    impact.sort_by(|a, b| b.excess_failed_amount.total_cmp(&a.excess_failed_amount));
    if !by_value {
        return (impact, Vec::new());
    }

    let raw: Vec<TimelineValueImpact> = values
        .iter()
        .map(|((value, currency), sums)| TimelineValueImpact {
            value: (*value).to_string(),
            impact: sums.cost(currency, usual),
        })
        .collect();
    // Each currency's value costs, scaled to add up to the slice's cost in it.
    let scale = |pick: fn(&ExplanationImpact) -> f64, currency: &str| {
        let whole = impact
            .iter()
            .find(|entry| entry.currency == currency)
            .map_or(0.0, pick);
        let parts: f64 = raw
            .iter()
            .filter(|entry| entry.impact.currency == currency)
            .map(|entry| pick(&entry.impact))
            .sum();
        if parts > 0.0 {
            whole / parts
        } else {
            0.0
        }
    };
    let mut shared: Vec<TimelineValueImpact> = raw
        .iter()
        .map(|entry| {
            let currency = entry.impact.currency.as_str();
            let mut cost = entry.impact.clone();
            cost.excess_failed_amount *= scale(|cost| cost.excess_failed_amount, currency);
            cost.excess_failed_payments *= scale(|cost| cost.excess_failed_payments, currency);
            TimelineValueImpact {
                value: entry.value.clone(),
                impact: cost,
            }
        })
        .collect();
    shared.sort_by(|a, b| {
        b.impact
            .excess_failed_amount
            .total_cmp(&a.impact.excess_failed_amount)
    });
    (impact, shared)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(incident: u8, in_slice: u8, value: &str, payments: u64, failed: u64) -> ImpactRow {
        ImpactRow {
            incident,
            in_slice,
            split_value: value.to_string(),
            currency: "USD".to_string(),
            payments,
            priced: payments,
            failed,
            recovered: 0,
            attempted_amount: payments as f64 * 10.0,
            failed_amount: failed as f64 * 10.0,
            recovered_amount: 0.0,
        }
    }

    #[test]
    fn values_add_up_to_the_slice() {
        // Usually 10% fail; stripe fails 70% and adyen 5%, so adyen offsets part of stripe's loss.
        let rows = [
            row(0, 1, "stripe", 500, 50),
            row(0, 1, "adyen", 500, 50),
            row(0, 0, "stripe", 1_000, 100),
            row(1, 1, "stripe", 100, 70),
            row(1, 1, "adyen", 100, 5),
        ];

        let (impact, by_value) = costs(&rows, true);

        let headline = impact[0].excess_failed_amount;
        let rows_total: f64 = by_value
            .iter()
            .map(|entry| entry.impact.excess_failed_amount)
            .sum();
        assert!(headline > 0.0);
        assert!((rows_total - headline).abs() < 1e-6);
        assert_eq!(by_value[0].value, "stripe");
    }
}

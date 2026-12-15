//! The Invest tab's engine: savings split into earnings − costs and investment
//! gain, per month, from balances and the money that moved in and out of
//! investment accounts. Everything up to `load` is pure over plain slices, so
//! the identity and Modified Dietz are tested without a database.
//!
//! ```text
//! savings          = Σ change in (bank + investment values)
//! gain (account)   = change in value − Σ flows
//! earnings − costs = bank change + Σ flows + tax withheld   (the residual)
//! ```

use chrono::{Datelike, Duration, NaiveDate};
use serde::Serialize;

/// A return is only shown when the capital at work is at least this share of the
/// capital put to work (start value plus deposits); otherwise it is noise.
const RETURN_FLOOR: f64 = 0.25;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Bank,
    Invest,
}

/// Money crossing an investment account's boundary. `amount` is gross: positive
/// into the account, negative out of it.
#[derive(Clone, Debug)]
pub struct Flow {
    pub date: NaiveDate,
    pub amount: f64,
    pub tax: f64,
}

#[derive(Clone, Debug)]
pub struct Series {
    pub id: i64,
    pub name: String,
    pub kind: Kind,
    /// Typed by hand (a stale last entry is worth a warning), as opposed to synced.
    pub manual: bool,
    /// Where the account's history is known from. Before it nothing is trusted.
    pub baseline: NaiveDate,
    /// Value entries, ascending by date. A day without one carries the last forward.
    pub values: Vec<(NaiveDate, f64)>,
    pub flows: Vec<Flow>,
    /// Dividends received inside the account (phase 3), a part of its gain.
    pub dividends: Vec<(NaiveDate, f64)>,
}

impl Series {
    /// Value on `d`: the last entry on or before it, 0 when there is none.
    pub fn value_on(&self, d: NaiveDate) -> f64 {
        let i = self.values.partition_point(|(vd, _)| *vd <= d);
        if i == 0 { 0.0 } else { self.values[i - 1].1 }
    }

    fn flows_in(&self, a: NaiveDate, b: NaiveDate) -> impl Iterator<Item = &Flow> {
        self.flows.iter().filter(move |f| f.date > a && f.date <= b)
    }

    fn dividends_in(&self, a: NaiveDate, b: NaiveDate) -> f64 {
        self.dividends
            .iter()
            .filter(|(d, _)| *d > a && *d <= b)
            .map(|(_, x)| x)
            .sum()
    }

    fn last_entry(&self, d: NaiveDate) -> Option<NaiveDate> {
        let i = self.values.partition_point(|(vd, _)| *vd <= d);
        i.checked_sub(1).map(|i| self.values[i].0)
    }
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct Lines {
    pub earnings: f64,
    pub gain: f64,
    /// Price change, i.e. `gain` without dividends (phase 3).
    pub price: f64,
    pub dividends: f64,
    pub tax: f64,
    /// Change in balances before the split starts.
    pub unsplit: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Month {
    pub label: String,
    pub savings: f64,
    pub lines: Lines,
    /// Gain per investment account this month (whole month, whatever the split).
    pub gains: Vec<(String, f64)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AccountRow {
    pub id: i64,
    pub name: String,
    pub value: f64,
    pub invested: f64,
    pub gain_year: f64,
    pub return_pct: Option<f64>,
    pub gain_total: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Point {
    pub date: String,
    /// (account id, invested, value)
    pub accounts: Vec<(i64, f64, f64)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EdgeNote {
    pub account: String,
    pub edge: String,
    pub last: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub year: i32,
    pub start: String,
    pub end: String,
    pub headline: f64,
    pub split_from: Option<String>,
    pub split_by: Option<String>,
    pub no_bank_before: Option<String>,
    pub lines: Lines,
    pub months: Vec<Month>,
    pub accounts: Vec<AccountRow>,
    pub points: Vec<Point>,
    pub edges: Vec<EdgeNote>,
}

fn fmt(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

#[derive(Default)]
struct Window {
    delta_bank: f64,
    delta_inv: f64,
    flows: f64,
    tax: f64,
    dividends: f64,
    gains: Vec<(i64, String, f64)>,
}

impl Window {
    fn savings(&self) -> f64 {
        self.delta_bank + self.delta_inv
    }
    fn gain(&self) -> f64 {
        self.gains.iter().map(|g| g.2).sum()
    }
}

/// The identity over `(from, to]`. An account whose baseline lies after `from`
/// counts from its baseline; one whose baseline lies after `to` is not in it.
fn window(accts: &[Series], from: NaiveDate, to: NaiveDate) -> Window {
    let mut w = Window::default();
    if to <= from {
        return w;
    }
    for s in accts.iter().filter(|s| s.baseline <= to) {
        let af = from.max(s.baseline);
        let dv = s.value_on(to) - s.value_on(af);
        match s.kind {
            Kind::Bank => w.delta_bank += dv,
            Kind::Invest => {
                let (mut f, mut t) = (0.0, 0.0);
                for fl in s.flows_in(af, to) {
                    f += fl.amount;
                    t += fl.tax;
                }
                w.delta_inv += dv;
                w.flows += f;
                w.tax += t;
                w.dividends += s.dividends_in(af, to);
                w.gains.push((s.id, s.name.clone(), dv - f));
            }
        }
    }
    w
}

fn lines_of(w: &Window, unsplit: f64) -> Lines {
    let gain = w.gain();
    Lines {
        earnings: w.delta_bank + w.flows + w.tax,
        gain,
        price: gain - w.dividends,
        dividends: w.dividends,
        tax: -w.tax,
        unsplit,
    }
}

/// Where the split of `(a, b]` may start, and which account decides it.
/// `Err(date)` = no bank account has data in the window; `date` is the first
/// bank baseline (None when there is no bank account at all).
fn split_start(
    accts: &[Series],
    a: NaiveDate,
    b: NaiveDate,
) -> Result<(NaiveDate, Option<String>), Option<NaiveDate>> {
    let first_bank = accts
        .iter()
        .filter(|s| s.kind == Kind::Bank)
        .min_by_key(|s| s.baseline);
    let Some(fb) = first_bank.filter(|s| s.baseline <= b) else {
        return Err(first_bank.map(|s| s.baseline));
    };
    let mut start = a;
    let mut by = None;
    if fb.baseline > start {
        start = fb.baseline;
        by = Some(fb.name.clone());
    }
    for s in accts.iter().filter(|s| s.baseline <= b) {
        // An account that held nothing at its baseline hides no earlier activity.
        if s.value_on(s.baseline).abs() >= 0.005 && s.baseline > start {
            start = s.baseline;
            by = Some(s.name.clone());
        }
    }
    Ok((start, by))
}

fn month_end(y: i32, m: u32) -> NaiveDate {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - Duration::days(1)
}

/// Modified Dietz over `(af, b]`: gain over the start value plus time-weighted
/// flows. `None` unless the capital at work is a fair share of what was put to work.
fn modified_dietz(s: &Series, af: NaiveDate, b: NaiveDate) -> Option<f64> {
    let days = (b - af).num_days();
    if days <= 0 {
        return None;
    }
    let v0 = s.value_on(af);
    let (mut f, mut weighted, mut deposits) = (0.0, 0.0, v0);
    for fl in s.flows_in(af, b) {
        f += fl.amount;
        weighted += fl.amount * (b - fl.date).num_days() as f64 / days as f64;
        if fl.amount > 0.0 {
            deposits += fl.amount;
        }
    }
    let capital = v0 + weighted;
    let gain = s.value_on(b) - v0 - f;
    (capital > 0.0 && capital >= RETURN_FLOOR * deposits).then(|| gain / capital * 100.0)
}

/// The whole report for calendar `year`, ending at `cut` (the oldest latest
/// snapshot, or the year's end when that is earlier).
pub fn analyse(accts: &[Series], year: i32, cut: NaiveDate) -> Report {
    let a = NaiveDate::from_ymd_opt(year, 1, 1).unwrap() - Duration::days(1);
    let year_end = NaiveDate::from_ymd_opt(year, 12, 31).unwrap();
    let b = year_end.min(cut).max(a);

    let split = split_start(accts, a, b);
    let (split_at, split_by, no_bank) = match &split {
        Ok((d, by)) => (Some(*d), by.clone(), None),
        Err(d) => (None, None, d.map(fmt)),
    };

    let mut months = Vec::new();
    let mut total = Lines::default();
    let mut headline = 0.0;
    for m in 1..=12u32 {
        let from = month_end(year, m).with_day(1).unwrap() - Duration::days(1);
        let from = from.max(a);
        let to = month_end(year, m).min(b);
        if to <= from {
            continue;
        }
        let whole = window(accts, from, to);
        let sf = split_at.map(|s| s.max(from)).filter(|s| *s < to);
        let lines = match sf {
            Some(sf) => {
                let unsplit = window(accts, from, sf).savings();
                lines_of(&window(accts, sf, to), unsplit)
            }
            None => Lines {
                unsplit: whole.savings(),
                ..Lines::default()
            },
        };
        headline += whole.savings();
        for (t, x) in [
            (&mut total.earnings, lines.earnings),
            (&mut total.gain, lines.gain),
            (&mut total.price, lines.price),
            (&mut total.dividends, lines.dividends),
            (&mut total.tax, lines.tax),
            (&mut total.unsplit, lines.unsplit),
        ] {
            *t += x;
        }
        months.push(Month {
            label: format!("{year}-{m:02}"),
            savings: whole.savings(),
            lines,
            gains: whole.gains.iter().map(|g| (g.1.clone(), g.2)).collect(),
        });
    }

    let invest = || accts.iter().filter(|s| s.kind == Kind::Invest && s.baseline <= b);
    let rows = invest()
        .map(|s| {
            let af = a.max(s.baseline);
            let flows_since = |from| s.flows_in(from, b).map(|f| f.amount).sum::<f64>();
            AccountRow {
                id: s.id,
                name: s.name.clone(),
                value: s.value_on(b),
                invested: s.value_on(s.baseline) + flows_since(s.baseline),
                gain_year: s.value_on(b) - s.value_on(af) - flows_since(af),
                return_pct: modified_dietz(s, af, b),
                gain_total: s.value_on(b) - s.value_on(s.baseline) - flows_since(s.baseline),
            }
        })
        .collect();

    let mut dates = vec![a];
    dates.extend(months.iter().map(|m| {
        let (y, mo) = (year, m.label[5..].parse::<u32>().unwrap());
        month_end(y, mo).min(b)
    }));
    let points = dates
        .into_iter()
        .map(|d| Point {
            date: fmt(d),
            accounts: invest()
                .filter(|s| s.baseline <= d)
                .map(|s| {
                    let inv = s.value_on(s.baseline)
                        + s.flows_in(s.baseline, d).map(|f| f.amount).sum::<f64>();
                    (s.id, inv, s.value_on(d))
                })
                .collect(),
        })
        .collect();

    // A manual account whose last entry is not on the edge: a deposit between
    // that entry and the edge has left the bank but is not in the value yet.
    let mut edges = Vec::new();
    for edge in [a, year_end].into_iter().filter(|e| *e <= cut) {
        for s in accts.iter().filter(|s| s.manual && s.kind == Kind::Invest && s.baseline <= edge)
        {
            let last = s.last_entry(edge);
            if last != Some(edge) {
                edges.push(EdgeNote {
                    account: s.name.clone(),
                    edge: fmt(edge),
                    last: last.map(fmt),
                });
            }
        }
    }

    Report {
        year,
        start: fmt(a),
        end: fmt(b),
        headline,
        split_from: split_at.filter(|s| *s > a && *s < b).map(fmt),
        split_by,
        no_bank_before: no_bank,
        lines: total,
        months,
        accounts: rows,
        points,
        edges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn series(id: i64, kind: Kind, baseline: NaiveDate, values: &[(NaiveDate, f64)]) -> Series {
        Series {
            id,
            name: format!("acc{id}"),
            kind,
            manual: kind == Kind::Invest,
            baseline,
            values: values.to_vec(),
            flows: vec![],
            dividends: vec![],
        }
    }

    fn flow(date: NaiveDate, amount: f64, tax: f64) -> Flow {
        Flow { date, amount, tax }
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 0.005, "{a} != {b}");
    }

    /// The doc's worked example, pinned to the cent.
    fn worked_example() -> Vec<Series> {
        let (a, b) = (d(2025, 12, 31), d(2026, 12, 31));
        let mut bank = series(1, Kind::Bank, a, &[(a, 10_000.0), (b, 12_960.0)]);
        bank.manual = false;
        let mut indexa = series(2, Kind::Invest, a, &[(a, 0.0), (b, 4_380.0)]);
        indexa.flows = vec![flow(d(2026, 3, 1), 4_000.0, 0.0)];
        let mut funds = series(3, Kind::Invest, a, &[(a, 20_000.0), (b, 21_150.0)]);
        funds.flows = vec![
            flow(d(2026, 5, 1), 2_000.0, 0.0),
            flow(d(2026, 9, 1), -1_000.0, 40.0),
        ];
        let mut shares = series(4, Kind::Invest, a, &[(a, 5_000.0), (b, 6_420.0)]);
        shares.flows = vec![flow(d(2026, 6, 1), 1_000.0, 0.0)];
        vec![bank, indexa, funds, shares]
    }

    #[test]
    fn worked_example_to_the_cent() {
        let r = analyse(&worked_example(), 2026, d(2026, 12, 31));
        near(r.headline, 9_910.0);
        near(r.lines.earnings, 9_000.0);
        near(r.lines.gain, 950.0);
        near(r.lines.tax, -40.0);
        near(r.lines.unsplit, 0.0);
        let g: Vec<f64> = r.accounts.iter().map(|a| a.gain_year).collect();
        near(g[0], 380.0);
        near(g[1], 150.0);
        near(g[2], 420.0);
    }

    #[test]
    fn headline_equals_the_lines_plus_unsplit() {
        let mut s = worked_example();
        s[0].baseline = d(2026, 6, 12); // bank known only from June
        s[0].values = vec![(d(2026, 6, 12), 11_000.0), (d(2026, 12, 31), 12_960.0)];
        let r = analyse(&s, 2026, d(2026, 12, 31));
        let l = &r.lines;
        near(r.headline, l.earnings + l.gain + l.tax + l.unsplit);
        assert_eq!(r.split_from.as_deref(), Some("2026-06-12"));
        assert_eq!(r.split_by.as_deref(), Some("acc1"));
    }

    #[test]
    fn window_straddling_tracked_since_counts_from_baseline() {
        let mut s = worked_example();
        s[2].baseline = d(2026, 7, 1); // funds tracked from July
        s[2].values = vec![(d(2026, 7, 1), 21_000.0), (d(2026, 12, 31), 21_150.0)];
        s[2].flows = vec![flow(d(2026, 5, 1), 2_000.0, 0.0)]; // before baseline: ignored
        let r = analyse(&s, 2026, d(2026, 12, 31));
        near(r.accounts[1].gain_year, 150.0);
        near(r.accounts[1].gain_total, 150.0);
        assert_eq!(r.split_from.as_deref(), Some("2026-07-01"));
    }

    #[test]
    fn flow_on_the_baseline_date_is_ignored() {
        let mut s = worked_example();
        s[3].flows = vec![flow(d(2025, 12, 31), 1_000.0, 0.0)];
        let r = analyse(&s, 2026, d(2026, 12, 31));
        near(r.accounts[2].gain_year, 1_420.0); // 6,420 − 5,000, nothing netted
    }

    #[test]
    fn account_opened_mid_year_with_a_zero_baseline_does_not_move_the_split() {
        let mut s = worked_example();
        s[1].baseline = d(2026, 7, 1);
        s[1].values = vec![(d(2026, 12, 31), 4_380.0)];
        s[1].flows = vec![flow(d(2026, 7, 2), 4_000.0, 0.0)];
        let r = analyse(&s, 2026, d(2026, 12, 31));
        assert!(r.split_from.is_none(), "split covers the whole year");
        near(r.accounts[0].gain_year, 380.0);
        assert!(r.accounts[0].return_pct.is_some());
        near(r.lines.earnings, 9_000.0);
    }

    #[test]
    fn existing_account_added_in_march_is_not_earnings() {
        let mut s = worked_example();
        // 10,000 already held, started typing it in March: baseline = first entry.
        let late = series(5, Kind::Invest, d(2026, 3, 15), &[(d(2026, 3, 15), 10_000.0), (d(2026, 12, 31), 10_300.0)]);
        s.push(late);
        let r = analyse(&s, 2026, d(2026, 12, 31));
        near(r.accounts[3].gain_year, 300.0);
        near(r.accounts[3].invested, 10_000.0);
        assert_eq!(r.split_from.as_deref(), Some("2026-03-15"));
        // The 10,000 is nowhere in earnings: they only move by what was earned.
        near(r.headline, 9_910.0 + 300.0);
        near(r.headline, r.lines.earnings + r.lines.gain + r.lines.tax + r.lines.unsplit);
    }

    #[test]
    fn non_eur_or_untracked_accounts_are_simply_absent() {
        // The loader drops them; with none the identity still holds.
        let r = analyse(&worked_example()[..1], 2026, d(2026, 12, 31));
        near(r.headline, 2_960.0);
        near(r.lines.earnings, 2_960.0);
    }

    #[test]
    fn emptied_account_gain_and_no_return() {
        let (a, b) = (d(2025, 12, 31), d(2026, 12, 31));
        let mut bank = series(1, Kind::Bank, a, &[(a, 0.0), (d(2026, 1, 10), 10_030.0), (b, 10_030.0)]);
        bank.manual = false;
        let mut acc = series(2, Kind::Invest, a, &[(a, 10_000.0), (d(2026, 1, 10), 0.0)]);
        acc.flows = vec![flow(d(2026, 1, 10), -10_030.0, 0.0)];
        let r = analyse(&[bank, acc], 2026, b);
        near(r.accounts[0].gain_year, 30.0);
        assert!(r.accounts[0].return_pct.is_none(), "denominator 245 < floor 2,500");
        near(r.lines.earnings, 0.0);
    }

    #[test]
    fn late_deposit_return_is_dashed() {
        let (a, b) = (d(2025, 12, 31), d(2026, 12, 31));
        let mut acc = series(1, Kind::Invest, a, &[(d(2026, 12, 20), 4_008.0), (b, 4_008.0)]);
        acc.flows = vec![flow(d(2026, 12, 20), 4_000.0, 0.0)];
        let mut bank = series(2, Kind::Bank, a, &[(a, 5_000.0), (b, 1_000.0)]);
        bank.manual = false;
        let r = analyse(&[bank, acc], 2026, b);
        near(r.accounts[0].gain_year, 8.0);
        assert!(r.accounts[0].return_pct.is_none());
    }

    #[test]
    fn modified_dietz_matches_hand_calculation() {
        let (a, b) = (d(2025, 12, 31), d(2026, 12, 31));
        let mut acc = series(1, Kind::Invest, a, &[(a, 10_000.0), (b, 11_500.0)]);
        acc.flows = vec![flow(d(2026, 7, 1), 1_000.0, 0.0)];
        let w = (b - d(2026, 7, 1)).num_days() as f64 / 365.0;
        let expect = 500.0 / (10_000.0 + 1_000.0 * w) * 100.0;
        near(modified_dietz(&acc, a, b).unwrap(), expect);
    }

    #[test]
    fn bank_flat_padded_baseline_comes_from_the_caller() {
        // A bank linked in June: its baseline is June even though a padded series
        // would start in January. Only changes after June enter the headline.
        let (a, b) = (d(2025, 12, 31), d(2026, 12, 31));
        let mut bank = series(1, Kind::Bank, d(2026, 6, 1), &[(a, 5_000.0), (d(2026, 6, 1), 5_000.0), (b, 5_500.0)]);
        bank.manual = false;
        let r = analyse(&[bank], 2026, b);
        near(r.headline, 500.0);
    }

    #[test]
    fn bank_linked_after_a_closed_year_leaves_it_alone() {
        let (a, b) = (d(2024, 12, 31), d(2025, 12, 31));
        let mut early = series(1, Kind::Bank, a, &[(a, 1_000.0), (b, 3_000.0)]);
        early.manual = false;
        let mut late = series(2, Kind::Bank, d(2026, 9, 1), &[(d(2026, 9, 1), 3_000.0)]);
        late.manual = false;
        let r = analyse(&[early, late], 2025, b);
        assert!(r.split_from.is_none() || r.split_from.as_deref() == Some("2024-12-31"));
        near(r.lines.earnings, 2_000.0);
        near(r.lines.unsplit, 0.0);
    }

    #[test]
    fn indexa_older_than_the_first_bank_leaves_the_year_unsplit() {
        let (a, b) = (d(2025, 12, 31), d(2026, 12, 31));
        let mut acc = series(1, Kind::Invest, d(2025, 6, 1), &[(a, 1_000.0), (b, 1_100.0)]);
        acc.flows = vec![];
        let r = analyse(&[acc], 2026, b);
        assert_eq!(r.no_bank_before, None);
        near(r.lines.unsplit, 100.0);
        near(r.lines.earnings, 0.0);

        let mut bank = series(2, Kind::Bank, d(2027, 3, 1), &[(d(2027, 3, 1), 10.0)]);
        bank.manual = false;
        let mut acc2 = series(1, Kind::Invest, d(2025, 6, 1), &[(a, 1_000.0), (b, 1_100.0)]);
        acc2.flows = vec![];
        let r = analyse(&[acc2, bank], 2026, b);
        assert_eq!(r.no_bank_before.as_deref(), Some("2027-03-01"));
        near(r.lines.unsplit, 100.0);
        near(r.headline, 100.0);
    }

    #[test]
    fn negative_baseline_moves_the_start() {
        let (a, b) = (d(2025, 12, 31), d(2026, 12, 31));
        let mut bank = series(1, Kind::Bank, a, &[(a, 100.0), (b, 200.0)]);
        bank.manual = false;
        let mut card = series(2, Kind::Bank, d(2026, 4, 1), &[(d(2026, 4, 1), -300.0), (b, -250.0)]);
        card.manual = false;
        let r = analyse(&[bank, card], 2026, b);
        assert_eq!(r.split_from.as_deref(), Some("2026-04-01"));
        assert_eq!(r.split_by.as_deref(), Some("acc2"));
    }

    #[test]
    fn current_year_ends_at_the_cut_date() {
        let s = worked_example();
        let r = analyse(&s, 2026, d(2026, 11, 30));
        assert_eq!(r.end, "2026-11-30");
        assert_eq!(r.months.len(), 11);
        // Early January: the cut date is still last year, so this year is empty.
        let r = analyse(&s, 2027, d(2026, 12, 28));
        assert!(r.months.is_empty());
        near(r.headline, 0.0);
    }

    #[test]
    fn edge_notes_name_stale_manual_accounts() {
        let r = analyse(&worked_example(), 2026, d(2026, 12, 31));
        assert!(r.edges.is_empty(), "every entry is dated on the edges");
        let mut s = worked_example();
        s[2].values = vec![(d(2025, 12, 12), 20_000.0), (d(2026, 12, 31), 21_150.0)];
        let r = analyse(&s, 2026, d(2026, 12, 31));
        assert_eq!(r.edges.len(), 1);
        assert_eq!(r.edges[0].last.as_deref(), Some("2025-12-12"));
    }

    #[test]
    fn dividends_split_the_gain_into_price_and_dividends() {
        let mut s = worked_example();
        s[3].dividends = vec![(d(2026, 4, 1), 100.0)];
        let r = analyse(&s, 2026, d(2026, 12, 31));
        near(r.lines.gain, 950.0);
        near(r.lines.dividends, 100.0);
        near(r.lines.price, 850.0);
    }
}

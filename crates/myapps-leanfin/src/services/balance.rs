use anyhow::Result;
use chrono::{Duration, Local, NaiveDate};
use sqlx::SqlitePool;
use std::collections::HashMap;

use crate::models::Account;
use myapps_core::config::Config;

/// Determine the timestamp to store for a given balance type.
/// - ITAV, XPCD, ITBD → now (intraday snapshots)
/// - CLAV, CLBD, INDEXA → close of business ({reference_date}T23:59:59Z or today)
///
/// INDEXA valuations are struck once per day by the fund depositary, so they
/// behave like a closing balance rather than an intraday one.
pub fn timestamp_for_balance_type(balance_type: &str, reference_date: Option<&str>) -> String {
    match balance_type {
        "CLAV" | "CLBD" | "INDEXA" => {
            let date = reference_date.unwrap_or_else(|| {
                // Leak is fine for a short-lived string; avoids lifetime issues.
                // In practice reference_date is almost always Some.
                Box::leak(Local::now().format("%Y-%m-%d").to_string().into_boxed_str())
            });
            format!("{date}T23:59:59Z")
        }
        // Local time with its offset, so the date prefix (which becomes the
        // snapshot's `date`) is the bank's day, not UTC's.
        _ => Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
    }
}

/// Extract the date portion (YYYY-MM-DD) from a full ISO 8601 timestamp.
pub fn date_from_timestamp(ts: &str) -> &str {
    if ts.len() >= 10 { &ts[..10] } else { ts }
}

/// Insert a balance snapshot, or update the existing row for the same
/// (account, balance_type, date). Keeping the row id stable across same-day
/// re-syncs preserves the snapshot_id link on previously inserted transactions.
pub async fn record_balance_snapshot(
    pool: impl sqlx::SqliteExecutor<'_>,
    account_id: i64,
    balance: f64,
    balance_type: &str,
    timestamp: &str,
) -> Result<i64> {
    let date = date_from_timestamp(timestamp);

    let id: i64 = sqlx::query_scalar(
        r#"INSERT INTO leanfin_balance_snapshots (account_id, timestamp, date, balance, balance_type)
           VALUES (?, ?, ?, ?, ?)
           ON CONFLICT(account_id, balance_type, date)
           DO UPDATE SET timestamp = excluded.timestamp, balance = excluded.balance
           RETURNING id"#,
    )
    .bind(account_id)
    .bind(timestamp)
    .bind(date)
    .bind(balance)
    .bind(balance_type)
    .fetch_one(pool)
    .await?;

    Ok(id)
}

/// Compare previous ITAV balance + new transactions (linked to this snapshot)
/// vs the new ITAV balance. If the discrepancy exceeds 0.01, send a push notification.
/// Only runs when both old and new balances are ITAV.
pub async fn check_reconciliation(
    pool: &SqlitePool,
    config: &Config,
    account: &Account,
    new_balance: f64,
    balance_type: &str,
    snapshot_id: Option<i64>,
) -> Result<Option<String>> {
    if balance_type != "ITAV" {
        return Ok(None);
    }

    let today = Local::now().format("%Y-%m-%d").to_string();

    let prev: Option<PrevBalance> = sqlx::query_as(
        r#"SELECT date, balance FROM leanfin_balance_snapshots
           WHERE account_id = ? AND balance_type = 'ITAV' AND date < ?
           ORDER BY date DESC LIMIT 1"#,
    )
    .bind(account.id)
    .bind(&today)
    .fetch_optional(pool)
    .await?;

    let Some(prev) = prev else {
        return Ok(None);
    };

    // Sum only the transactions that are new in this snapshot
    let txn_sum: Option<f64> = if let Some(sid) = snapshot_id {
        sqlx::query_scalar("SELECT SUM(amount) FROM leanfin_transactions WHERE snapshot_id = ?")
            .bind(sid)
            .fetch_one(pool)
            .await?
    } else {
        // Fallback: date-based (legacy, when snapshot_id is unavailable)
        sqlx::query_scalar(
            r#"SELECT SUM(amount) FROM leanfin_transactions
               WHERE account_id = ? AND date > ? AND date <= ?"#,
        )
        .bind(account.id)
        .bind(&prev.date)
        .bind(&today)
        .fetch_one(pool)
        .await?
    };

    let txn_sum = txn_sum.unwrap_or(0.0);
    let expected = prev.balance + txn_sum;
    let diff = (expected - new_balance).abs();

    if diff > 0.01 {
        let msg = format!(
            "Balance discrepancy for '{}' ({}): expected {:.2} but got {:.2} (diff: {:.2})",
            account.bank_name,
            account.iban.as_deref().unwrap_or("—"),
            expected,
            new_balance,
            diff,
        );
        tracing::warn!("{msg}");
        myapps_core::services::notify::send(config, account.user_id, "LeanFin", &msg).await;
        return Ok(Some(msg));
    }

    Ok(None)
}

/// Fill gaps in a sparse balance series by carrying forward the previous day's value.
/// Used for manual accounts that have sparse reported entries.
pub fn fill_balance_gaps(series: &[BalancePoint], days: i64) -> Vec<BalancePoint> {
    if series.is_empty() {
        return Vec::new();
    }

    let today = Local::now().date_naive();
    let cutoff = today - Duration::days(days);

    let mut point_map: HashMap<NaiveDate, &BalancePoint> = HashMap::new();
    for p in series {
        if let Ok(d) = NaiveDate::parse_from_str(&p.date, "%Y-%m-%d") {
            point_map.insert(d, p);
        }
    }

    let first_date = series
        .iter()
        .filter_map(|p| NaiveDate::parse_from_str(&p.date, "%Y-%m-%d").ok())
        .min()
        .unwrap_or(cutoff);
    let start = first_date.max(cutoff);

    let mut result = Vec::new();
    let mut date = start;
    let mut last_balance: Option<f64> = None;

    // Check if there's a balance before `start` to carry forward
    for p in series {
        if let Ok(d) = NaiveDate::parse_from_str(&p.date, "%Y-%m-%d")
            && d < start
        {
            last_balance = Some(p.balance);
        }
    }

    while date <= today {
        let date_str = date.format("%Y-%m-%d").to_string();
        if let Some(point) = point_map.get(&date) {
            last_balance = Some(point.balance);
            result.push(BalancePoint {
                date: date_str,
                balance: point.balance,
            });
        } else if let Some(bal) = last_balance {
            result.push(BalancePoint {
                date: date_str,
                balance: bal,
            });
        }
        date += Duration::days(1);
    }

    result
}

/// Query daily balance series for a single account.
/// For bank accounts, computes balances on the fly from the most recent reported
/// balance and transaction sums. For every other account type (manual, indexa),
/// uses stored reported rows with gap-filling — they have snapshots but no
/// transactions to walk, so the backward-walk path would yield nothing.
pub async fn get_balance_series(
    pool: &SqlitePool,
    account_id: i64,
    days: i64,
) -> Result<Vec<BalancePoint>> {
    let today_date = Local::now().date_naive();
    let cutoff_date = today_date - Duration::days(days);
    let cutoff = cutoff_date.format("%Y-%m-%d").to_string();

    let account_type: String =
        sqlx::query_scalar("SELECT account_type FROM leanfin_accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(pool)
            .await?;

    if account_type != "bank" {
        let mut rows: Vec<BalancePoint> = sqlx::query_as(
            r#"SELECT date, balance FROM leanfin_balance_snapshots
               WHERE account_id = ? AND date >= ?
               ORDER BY date ASC"#,
        )
        .bind(account_id)
        .bind(&cutoff)
        .fetch_all(pool)
        .await?;

        // An account without recent entries still holds its last known balance,
        // so seed the window with the most recent entry before the cutoff.
        // Without this, an account with no entries during the window would
        // produce an empty series and vanish from the aggregated total.
        let pre_cutoff: Option<BalancePoint> = sqlx::query_as(
            r#"SELECT date, balance FROM leanfin_balance_snapshots
               WHERE account_id = ? AND date < ?
               ORDER BY date DESC LIMIT 1"#,
        )
        .bind(account_id)
        .bind(&cutoff)
        .fetch_optional(pool)
        .await?;

        if let Some(point) = pre_cutoff {
            rows.insert(0, point);
        }

        return Ok(fill_balance_gaps(&rows, days));
    }

    // Bank account: fetch all snapshots in range, ordered by date
    let snapshots: Vec<Snapshot> = sqlx::query_as(
        r#"SELECT id, date, balance FROM leanfin_balance_snapshots
           WHERE account_id = ? AND date >= ?
           ORDER BY date ASC"#,
    )
    .bind(account_id)
    .bind(&cutoff)
    .fetch_all(pool)
    .await?;

    // Also fetch the most recent snapshot before cutoff (for backward walk)
    let pre_cutoff: Option<Snapshot> = sqlx::query_as(
        r#"SELECT id, date, balance FROM leanfin_balance_snapshots
           WHERE account_id = ? AND date < ?
           ORDER BY date DESC LIMIT 1"#,
    )
    .bind(account_id)
    .bind(&cutoff)
    .fetch_optional(pool)
    .await?;

    let all_snapshots: Vec<&Snapshot> = pre_cutoff.iter().chain(snapshots.iter()).collect();

    if all_snapshots.is_empty() {
        return Ok(Vec::new());
    }

    let mut result: Vec<BalancePoint> = Vec::new();

    // Walk backwards from the first snapshot using its linked transactions.
    // This covers the initial sync case where all historical transactions
    // are linked to the first (and only) snapshot.
    let first = all_snapshots[0];
    let first_date = NaiveDate::parse_from_str(&first.date, "%Y-%m-%d")?;
    if first_date > cutoff_date {
        let backward_sums: Vec<DailySum> = sqlx::query_as(
            r#"SELECT date, SUM(amount) as total FROM leanfin_transactions
               WHERE snapshot_id = ? AND date <= ?
               GROUP BY date"#,
        )
        .bind(first.id)
        .bind(&first.date)
        .fetch_all(pool)
        .await?;

        if !backward_sums.is_empty() {
            let bw_map: HashMap<String, f64> = backward_sums
                .into_iter()
                .map(|ds| (ds.date, ds.total))
                .collect();

            let mut balance = first.balance;
            let mut date = first_date;
            // Walk backwards: subtract each day's transactions to get prior balance
            while date > cutoff_date {
                let date_str = date.format("%Y-%m-%d").to_string();
                if let Some(&day_total) = bw_map.get(&date_str) {
                    balance -= day_total;
                }
                date -= Duration::days(1);
                let prev_str = date.format("%Y-%m-%d").to_string();
                if date >= cutoff_date {
                    result.push(BalancePoint {
                        date: prev_str,
                        balance,
                    });
                }
            }
        }
    }

    // For each pair of consecutive snapshots, interpolate using linked transactions
    for i in 0..all_snapshots.len() {
        let s = all_snapshots[i];
        let s_date = NaiveDate::parse_from_str(&s.date, "%Y-%m-%d")?;

        // Determine the end date for this segment
        let end_date = if i + 1 < all_snapshots.len() {
            let next = all_snapshots[i + 1];
            NaiveDate::parse_from_str(&next.date, "%Y-%m-%d")?
        } else {
            today_date
        };

        // Fetch daily sums of NEW transactions in the next snapshot (if any)
        let next_snapshot_id = if i + 1 < all_snapshots.len() {
            Some(all_snapshots[i + 1].id)
        } else {
            None
        };

        let sum_map: HashMap<String, f64> = if let Some(nsid) = next_snapshot_id {
            let sums: Vec<DailySum> = sqlx::query_as(
                r#"SELECT date, SUM(amount) as total FROM leanfin_transactions
                   WHERE snapshot_id = ?
                   GROUP BY date"#,
            )
            .bind(nsid)
            .fetch_all(pool)
            .await?;
            sums.into_iter().map(|ds| (ds.date, ds.total)).collect()
        } else {
            // After the last snapshot, use all transactions without a snapshot
            // that fall after this snapshot's date (legacy/future data)
            let sums: Vec<DailySum> = sqlx::query_as(
                r#"SELECT date, SUM(amount) as total FROM leanfin_transactions
                   WHERE account_id = ? AND date > ? AND snapshot_id IS NULL
                   GROUP BY date"#,
            )
            .bind(account_id)
            .bind(&s.date)
            .fetch_all(pool)
            .await?;
            sums.into_iter().map(|ds| (ds.date, ds.total)).collect()
        };

        // Walk from s_date to end_date (exclusive of end_date if there's a next snapshot)
        let mut balance = s.balance;
        let mut date = s_date;
        let walk_end = if next_snapshot_id.is_some() {
            end_date
        } else {
            end_date + Duration::days(1)
        };

        while date < walk_end {
            let date_str = date.format("%Y-%m-%d").to_string();
            if date >= cutoff_date && date <= today_date {
                result.push(BalancePoint {
                    date: date_str.clone(),
                    balance,
                });
            }
            // Accumulate transactions for the next day
            let next_date = (date + Duration::days(1)).format("%Y-%m-%d").to_string();
            if let Some(&day_total) = sum_map.get(&next_date) {
                balance += day_total;
            }
            date += Duration::days(1);
        }
    }

    // Deduplicate by date (in case of overlapping segments, keep last)
    let mut seen = HashMap::new();
    for p in &result {
        seen.insert(p.date.clone(), p.balance);
    }
    let mut deduped: Vec<BalancePoint> = seen
        .into_iter()
        .map(|(date, balance)| BalancePoint { date, balance })
        .collect();
    deduped.sort_by(|a, b| a.date.cmp(&b.date));

    Ok(deduped)
}

/// Query aggregated daily balance series across all accounts for a user.
///
/// Only EUR accounts are summed (the app shows totals in euros and converts
/// nothing); an account in another currency is still charted on its own.
/// A bank account not yet synced has no currency and counts as EUR.
pub async fn get_aggregated_balance_series(
    pool: &SqlitePool,
    user_id: i64,
    days: i64,
) -> Result<Vec<BalancePoint>> {
    let account_ids: Vec<(i64,)> = sqlx::query_as(
        r#"SELECT id FROM leanfin_accounts
           WHERE user_id = ? AND archived = 0
             AND COALESCE(balance_currency, 'EUR') = 'EUR'"#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    let mut date_totals: HashMap<String, f64> = HashMap::new();

    for (account_id,) in &account_ids {
        let filled = get_balance_series(pool, *account_id, days).await?;
        for point in &filled {
            *date_totals.entry(point.date.clone()).or_insert(0.0) += point.balance;
        }
    }

    let mut result: Vec<BalancePoint> = date_totals
        .into_iter()
        .map(|(date, balance)| BalancePoint { date, balance })
        .collect();

    result.sort_by(|a, b| a.date.cmp(&b.date));

    Ok(result)
}

#[derive(sqlx::FromRow)]
struct DailySum {
    date: String,
    total: f64,
}

#[derive(sqlx::FromRow)]
struct PrevBalance {
    date: String,
    balance: f64,
}

#[derive(sqlx::FromRow)]
struct Snapshot {
    id: i64,
    date: String,
    balance: f64,
}

#[derive(sqlx::FromRow, Clone)]
pub struct BalancePoint {
    pub date: String,
    pub balance: f64,
}

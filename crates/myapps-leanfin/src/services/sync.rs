use anyhow::Result;
use chrono::{Duration, Utc};
use sqlx::SqlitePool;

use super::super::settings::{self, EnableBankingCredentials};
use super::enable_banking;
use super::indexa;
use crate::models::Account;
use myapps_core::config::Config;

/// Result of a sync operation, used to report status in the UI.
pub struct SyncResult {
    pub total_new: u64,
    pub accounts_synced: u64,
    pub accounts_skipped: u64,
    pub errors: Vec<String>,
    pub reconciliation_warnings: Vec<String>,
}

/// How long raw provider responses are kept. They back the "More details"
/// view and debugging; older ones only grow the database.
const PAYLOAD_RETENTION_DAYS: i64 = 120;

/// Delete stored API payloads older than the retention window.
pub async fn prune_api_payloads(pool: &SqlitePool) -> Result<u64> {
    let deleted =
        sqlx::query("DELETE FROM leanfin_api_payloads WHERE created_at < datetime('now', ?)")
            .bind(format!("-{PAYLOAD_RETENTION_DAYS} days"))
            .execute(pool)
            .await?
            .rows_affected();
    Ok(deleted)
}

pub async fn run(pool: &SqlitePool, config: &Config) -> Result<()> {
    tracing::info!("Starting transaction sync");

    match prune_api_payloads(pool).await {
        Ok(n) if n > 0 => tracing::info!("Pruned {n} old API payloads"),
        Ok(_) => {}
        Err(e) => tracing::warn!("Pruning API payloads failed: {e:#}"),
    }

    let accounts: Vec<Account> = sqlx::query_as(
        "SELECT id, user_id, bank_name, bank_country, iban, session_id, account_uid, session_expires_at, balance_amount, balance_currency, account_type, account_name, asset_category, color, archived, created_at FROM leanfin_accounts WHERE account_type = 'bank' AND archived = 0",
    )
    .fetch_all(pool)
    .await?;

    if accounts.is_empty() {
        tracing::info!("No linked bank accounts");
    }

    // Group accounts by user_id to fetch credentials once per user
    let mut by_user: std::collections::HashMap<i64, Vec<&Account>> =
        std::collections::HashMap::new();
    for account in &accounts {
        by_user.entry(account.user_id).or_default().push(account);
    }

    let mut total_new = 0u64;
    let now = Utc::now().naive_utc();

    for (user_id, user_accounts) in &by_user {
        let creds = match settings::get_credentials(pool, config, *user_id).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(
                    "User {user_id}: skipping sync — Enable Banking credentials not available: {e:#}"
                );
                continue;
            }
        };

        for account in user_accounts {
            let days_until_expiry = (account.session_expires_at - now).num_days();

            if days_until_expiry <= 0 {
                tracing::warn!(
                    "Account '{}' ({}): session expired, skipping",
                    account.bank_name,
                    account.id
                );
                myapps_core::services::notify::send(
                    pool,
                    config,
                    account.user_id,
                    "LeanFin",
                    &format!(
                        "Bank session expired for '{}'. Please re-authorize.",
                        account.bank_name
                    ),
                )
                .await;
                continue;
            }

            if days_until_expiry <= 7 {
                myapps_core::services::notify::send(
                    pool,
                    config,
                    account.user_id,
                    "LeanFin",
                    &format!(
                        "Bank session for '{}' expires in {} days. Re-authorize soon.",
                        account.bank_name, days_until_expiry
                    ),
                )
                .await;
            }

            match sync_account(pool, config, &creds, account, None).await {
                Ok((count, _warning)) => {
                    tracing::info!(
                        "Account '{}': {} new transactions",
                        account.bank_name,
                        count
                    );
                    total_new += count;
                }
                Err(e) => {
                    tracing::error!("Account '{}': sync failed: {e:#}", account.bank_name);
                    myapps_core::services::notify::send(
                        pool,
                        config,
                        account.user_id,
                        "LeanFin",
                        &format!("Sync failed for '{}': {e:#}", account.bank_name),
                    )
                    .await;
                }
            }
        }
    }

    // Indexa Capital accounts: independent of Enable Banking credentials and of
    // consent expiry, so they sync even when no bank account is linked.
    let indexa_users: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT user_id FROM leanfin_accounts WHERE account_type = 'indexa' AND archived = 0",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    let mut indexa_result = SyncResult {
        total_new: 0,
        accounts_synced: 0,
        accounts_skipped: 0,
        errors: Vec::new(),
        reconciliation_warnings: Vec::new(),
    };
    for user_id in indexa_users {
        sync_indexa_for_user(pool, user_id, config, &mut indexa_result, true).await;
    }

    tracing::info!(
        "Sync complete: {total_new} new transactions across {} bank accounts, {} Indexa accounts valued ({} failed)",
        accounts.len(),
        indexa_result.accounts_synced,
        indexa_result.accounts_skipped,
    );

    Ok(())
}

/// Returns (inserted_count, optional reconciliation warning).
///
/// `lookback_override` forces the transaction fetch window (in days) instead of the
/// default incremental heuristic; used by the one-off backfill to recover history
/// gaps that the routine 5-day window would miss.
async fn sync_account(
    pool: &SqlitePool,
    config: &Config,
    creds: &EnableBankingCredentials,
    account: &Account,
    lookback_override: Option<i64>,
) -> Result<(u64, Option<String>)> {
    let account_uid = &account.account_uid;

    // 1. Fetch and store balance snapshot first (non-fatal)
    let mut snapshot_id: Option<i64> = None;
    let mut best_balance: Option<(f64, String)> = None; // (amount, balance_type)
    match enable_banking::get_balances(pool, creds, account_uid, Some(account.id)).await {
        Ok(balances) => {
            if let Some(best) = enable_banking::pick_best_balance(&balances)
                && let Ok(amount) = best.balance_amount.amount.parse::<f64>()
            {
                let currency = &best.balance_amount.currency;
                best_balance = Some((amount, best.balance_type.clone()));

                if let Err(e) = sqlx::query(
                        "UPDATE leanfin_accounts SET balance_amount = ?, balance_currency = ? WHERE id = ?",
                    )
                    .bind(amount)
                    .bind(currency)
                    .bind(account.id)
                    .execute(pool)
                    .await
                    {
                        tracing::warn!("Failed to update balance for '{}': {e:#}", account.bank_name);
                    }

                let timestamp = super::balance::timestamp_for_balance_type(
                    &best.balance_type,
                    best.reference_date.as_deref(),
                );
                match super::balance::record_balance_snapshot(
                    pool,
                    account.id,
                    amount,
                    &best.balance_type,
                    &timestamp,
                )
                .await
                {
                    Ok(id) => snapshot_id = Some(id),
                    Err(e) => tracing::warn!(
                        "Failed to record balance snapshot for '{}': {e:#}",
                        account.bank_name
                    ),
                }
            }
        }
        Err(e) => {
            anyhow::bail!(
                "Failed to fetch balances for '{}': {e:#}",
                account.bank_name
            );
        }
    }

    // 2. Fetch and insert transactions, linking to the snapshot
    let has_transactions: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM leanfin_transactions WHERE account_id = ?)",
    )
    .bind(account.id)
    .fetch_one(pool)
    .await?;

    let lookback_days = lookback_override.unwrap_or(if has_transactions { 5 } else { 90 });
    let date_from = (chrono::Local::now().date_naive() - Duration::days(lookback_days))
        .format("%Y-%m-%d")
        .to_string();

    let transactions =
        enable_banking::get_transactions(pool, creds, account_uid, &date_from, Some(account.id))
            .await?;

    let mut inserted = 0u64;

    let external_ids = enable_banking::external_ids(&transactions);
    for (tx, external_id) in transactions.iter().zip(&external_ids) {
        let Some(date) = tx.date() else {
            tracing::warn!(
                "Skipping a transaction without a date for '{}' ({})",
                account.bank_name,
                external_id
            );
            continue;
        };
        let raw_amount: f64 = tx.transaction_amount.amount.parse().unwrap_or(0.0);
        let amount = match tx.credit_debit_indicator.as_deref() {
            Some("DBIT") => -raw_amount.abs(),
            Some("CRDT") => raw_amount.abs(),
            _ => raw_amount,
        };
        let currency = &tx.transaction_amount.currency;
        let description = tx.description();
        let counterparty = tx.counterparty();
        let balance_after: Option<f64> = tx
            .balance_after_transaction
            .as_ref()
            .and_then(|b| b.amount.as_deref())
            .and_then(|a| a.parse().ok());

        let result = sqlx::query(
            r#"INSERT OR IGNORE INTO leanfin_transactions
               (account_id, external_id, date, amount, currency, description, counterparty, balance_after, snapshot_id)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(account.id)
        .bind(external_id)
        .bind(date)
        .bind(amount)
        .bind(currency)
        .bind(&description)
        .bind(&counterparty)
        .bind(balance_after)
        .bind(snapshot_id)
        .execute(pool)
        .await?;

        inserted += result.rows_affected();
    }

    // 3. Reconciliation (ITAV only, using snapshot-linked transactions)
    let mut reconciliation_warning: Option<String> = None;
    if let Some((balance, ref balance_type)) = best_balance {
        match super::balance::check_reconciliation(
            pool,
            config,
            account,
            balance,
            balance_type,
            snapshot_id,
        )
        .await
        {
            Ok(warning) => reconciliation_warning = warning,
            Err(e) => tracing::warn!(
                "Reconciliation check failed for '{}': {e:#}",
                account.bank_name
            ),
        }
    }

    // Labeling rules are deliberately NOT applied here. A rule only suggests a
    // label in the allocation editor; nothing is allocated until the user
    // presses "Done", so a sync never reconciles transactions behind their back.

    Ok((inserted, reconciliation_warning))
}

// ── Indexa Capital ────────────────────────────────────────────────

/// Sync one Indexa-backed account: fetch the current portfolio valuation,
/// update the cached balance and record a daily snapshot.
///
/// Only `/portfolio` is called. It is the sole Indexa endpoint that carries
/// both the valuation and no personal data, so the routine sync never touches
/// the PII-bearing `/users/me` or `/accounts/{n}`.
async fn sync_indexa_account(pool: &SqlitePool, token: &str, account: &Account) -> Result<()> {
    let portfolio =
        indexa::get_portfolio(pool, token, &account.account_uid, Some(account.id)).await?;

    sqlx::query(
        "UPDATE leanfin_accounts SET balance_amount = ?, balance_currency = 'EUR' WHERE id = ?",
    )
    .bind(portfolio.total_amount)
    .bind(account.id)
    .execute(pool)
    .await?;

    let timestamp = super::balance::timestamp_for_balance_type("INDEXA", Some(&portfolio.date));
    super::balance::record_balance_snapshot(
        pool,
        account.id,
        portfolio.total_amount,
        "INDEXA",
        &timestamp,
    )
    .await?;

    Ok(())
}

/// Backfill an Indexa account's full valuation history into
/// `leanfin_balance_snapshots`, so the balance-evolution chart shows the
/// account from its opening date rather than from the day it was linked.
///
/// Unlike PSD2 (90 days at best), Indexa returns the whole series, so this only
/// needs to run once at link time. Returns the number of snapshots written.
pub async fn backfill_indexa_history(
    pool: &SqlitePool,
    token: &str,
    account: &Account,
) -> Result<u64> {
    let performance =
        indexa::get_performance(pool, token, &account.account_uid, Some(account.id)).await?;

    let mut written = 0u64;
    for point in &performance.portfolios {
        let timestamp = super::balance::timestamp_for_balance_type("INDEXA", Some(&point.date));
        match super::balance::record_balance_snapshot(
            pool,
            account.id,
            point.total_amount,
            "INDEXA",
            &timestamp,
        )
        .await
        {
            Ok(_) => written += 1,
            Err(e) => tracing::warn!(
                "Indexa backfill: failed to record snapshot for {}: {e:#}",
                point.date
            ),
        }
    }

    Ok(written)
}

/// Sync every Indexa account belonging to `user_id`, folding outcomes into `result`.
async fn sync_indexa_for_user(
    pool: &SqlitePool,
    user_id: i64,
    config: &Config,
    result: &mut SyncResult,
    notify: bool,
) {
    let token = match settings::get_indexa_token(pool, config, user_id).await {
        Ok(t) => t,
        Err(_) => return, // Not configured for this user — nothing to do.
    };

    let accounts: Vec<Account> = sqlx::query_as(
        "SELECT id, user_id, bank_name, bank_country, iban, session_id, account_uid, session_expires_at, balance_amount, balance_currency, account_type, account_name, asset_category, color, archived, created_at FROM leanfin_accounts WHERE user_id = ? AND account_type = 'indexa' AND archived = 0",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    for account in &accounts {
        match sync_indexa_account(pool, &token, account).await {
            Ok(()) => {
                result.accounts_synced += 1;
                tracing::info!("Indexa account '{}': valuation updated", account.bank_name);
            }
            Err(e) => {
                result.accounts_skipped += 1;
                result
                    .errors
                    .push(format!("'{}': {e:#}", account.bank_name));
                tracing::error!("Indexa account '{}': sync failed: {e:#}", account.bank_name);
                if notify {
                    myapps_core::services::notify::send(
                        pool,
                        config,
                        account.user_id,
                        "LeanFin",
                        &format!("Indexa sync failed for '{}': {e:#}", account.bank_name),
                    )
                    .await;
                }
            }
        }
    }
}

/// Run sync for a single user's accounts, returning a structured result for UI display.
pub async fn run_for_user(pool: &SqlitePool, config: &Config, user_id: i64) -> SyncResult {
    run_for_user_inner(pool, config, user_id, None).await
}

/// One-off backfill: re-sync a single user's accounts forcing a wider `days`
/// lookback window, to recover history the routine incremental sync skips.
pub async fn backfill_for_user(
    pool: &SqlitePool,
    config: &Config,
    user_id: i64,
    days: i64,
) -> SyncResult {
    tracing::info!("Starting {days}-day backfill for user {user_id}");
    run_for_user_inner(pool, config, user_id, Some(days)).await
}

async fn run_for_user_inner(
    pool: &SqlitePool,
    config: &Config,
    user_id: i64,
    lookback_override: Option<i64>,
) -> SyncResult {
    tracing::info!("Starting sync for user {user_id}");

    let mut result = SyncResult {
        total_new: 0,
        accounts_synced: 0,
        accounts_skipped: 0,
        errors: Vec::new(),
        reconciliation_warnings: Vec::new(),
    };

    // Enable Banking credentials are optional: a user may have only Indexa
    // accounts linked, which need no Enable Banking setup at all.
    let creds = match settings::get_credentials(pool, config, user_id).await {
        Ok(c) => Some(c),
        Err(_) => {
            tracing::info!(
                "User {user_id}: no Enable Banking credentials configured, skipping bank sync"
            );
            None
        }
    };

    if let Some(creds) = &creds {
        let accounts: Vec<Account> = sqlx::query_as(
            "SELECT id, user_id, bank_name, bank_country, iban, session_id, account_uid, session_expires_at, balance_amount, balance_currency, account_type, account_name, asset_category, color, archived, created_at FROM leanfin_accounts WHERE user_id = ? AND account_type = 'bank' AND archived = 0",
        )
        .bind(user_id)
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| {
            tracing::error!("DB query failed: {e:#}");
            Default::default()
        });

        let now = Utc::now().naive_utc();

        for account in &accounts {
            let days_until_expiry = (account.session_expires_at - now).num_days();

            if days_until_expiry <= 0 {
                result.accounts_skipped += 1;
                result
                    .errors
                    .push(format!("'{}': session expired", account.bank_name,));
                continue;
            }

            match sync_account(pool, config, creds, account, lookback_override).await {
                Ok((count, warning)) => {
                    result.total_new += count;
                    result.accounts_synced += 1;
                    if let Some(w) = warning {
                        result.reconciliation_warnings.push(w);
                    }
                }
                Err(e) => {
                    result.accounts_skipped += 1;
                    result
                        .errors
                        .push(format!("'{}': {e:#}", account.bank_name,));
                }
            }
        }
    }

    // Indexa accounts sync regardless of Enable Banking configuration.
    sync_indexa_for_user(pool, user_id, config, &mut result, false).await;

    tracing::info!(
        "User {user_id} sync complete: {} new transactions, {} accounts synced, {} errors",
        result.total_new,
        result.accounts_synced,
        result.errors.len(),
    );

    result
}

use chrono::NaiveDate;
use myapps_core::command::{CommandAction, CommandParam, CommandResult, ParamType, text_param};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashMap;

// ── Reusable action functions ───────────────────────────────

pub async fn add_transaction(
    pool: &SqlitePool,
    account_id: i64,
    description: &str,
    amount: f64,
) -> Result<(), sqlx::Error> {
    let external_id = format!("cmd-{}", uuid::Uuid::new_v4());
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();

    sqlx::query(
        "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
         VALUES (?, ?, ?, ?, 'EUR', ?)",
    )
    .bind(account_id)
    .bind(&external_id)
    .bind(&today)
    .bind(amount)
    .bind(description)
    .execute(pool)
    .await?;
    Ok(())
}

/// Find the user's first active manual account, if any.
pub async fn first_manual_account(
    pool: &SqlitePool,
    user_id: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM leanfin_accounts WHERE user_id = ? AND account_type = 'manual' AND archived = 0 LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| r.0))
}

// ── Investment flows ────────────────────────────────────────

/// Why an investment action was refused. Handlers map these to translated
/// messages; the command bar prints the English `Display`.
#[derive(Debug)]
pub enum InvestError {
    /// No such account for this user, or it is not tracked.
    NotTracked,
    /// Indexa flows come from the API; a typed one would be counted twice.
    IndexaManaged,
    /// Only manual accounts opt in by hand.
    NotManual,
    /// The engine sums EUR only, so a tracked account in another currency would
    /// vanish from every figure and its deposits would read as costs.
    NotEur,
    /// Imported flows are read-only.
    ReadOnly,
    ZeroAmount,
    TaxOnDeposit,
    TaxTooLarge,
    Invalid,
    Db(sqlx::Error),
}

impl std::fmt::Display for InvestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotTracked => {
                "That account is not an investment account you track. Start tracking it first."
            }
            Self::IndexaManaged => {
                "Indexa deposits and withdrawals are imported; they cannot be typed."
            }
            Self::NotManual => "Only manual accounts can be tracked by hand.",
            Self::NotEur => {
                "Only EUR accounts can be tracked; other currencies are left out of the figures."
            }
            Self::ReadOnly => "Imported flows cannot be changed.",
            Self::ZeroAmount => "The amount cannot be 0.",
            Self::TaxOnDeposit => "Tax can only be withheld on a withdrawal.",
            Self::TaxTooLarge => "The tax cannot be more than the amount withdrawn.",
            Self::Invalid => "The amount or tax is not a valid number.",
            Self::Db(_) => "Database error.",
        })
    }
}

impl From<sqlx::Error> for InvestError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

/// One flow to record. `amount` is gross: positive in, negative out.
#[derive(Clone, Copy)]
pub struct NewFlow<'a> {
    pub account_id: i64,
    pub date: NaiveDate,
    pub amount: f64,
    pub tax: f64,
    pub source: &'a str,
    pub note: Option<&'a str>,
}

/// Record money crossing an investment account's boundary: positive into it,
/// negative out of it and gross (before `tax`). `source` is `manual` (the Money
/// moved card, the command bar) or `form` (the Update value form, which passes
/// its open transaction so snapshot and flow are written both or neither; it
/// replaces that date's `form` flow, so saving twice cannot double a deposit).
/// The rules live here once, whoever calls.
pub async fn record_investment_flow(
    conn: &mut SqliteConnection,
    user_id: i64,
    flow: &NewFlow<'_>,
) -> Result<(), InvestError> {
    let NewFlow {
        account_id,
        date,
        amount,
        tax,
        source,
        note,
    } = *flow;
    if !amount.is_finite() || !tax.is_finite() || tax < 0.0 {
        return Err(InvestError::Invalid);
    }
    if amount.abs() < 0.005 {
        return Err(InvestError::ZeroAmount);
    }
    if tax > 0.0 && amount > 0.0 {
        return Err(InvestError::TaxOnDeposit);
    }
    // Exactly the table's CHECK (`tax <= -amount`), so nothing slips past to fail there.
    if tax > 0.0 && tax > -amount {
        return Err(InvestError::TaxTooLarge);
    }
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT a.account_type FROM leanfin_accounts a \
         JOIN leanfin_investments i ON i.account_id = a.id \
         WHERE a.id = ? AND a.user_id = ?",
    )
    .bind(account_id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?;
    match kind.as_deref() {
        None => return Err(InvestError::NotTracked),
        Some("indexa") => return Err(InvestError::IndexaManaged),
        _ => {}
    }
    let day = date.format("%Y-%m-%d").to_string();
    if source == "form" {
        sqlx::query(
            "DELETE FROM leanfin_investment_flows WHERE account_id = ? AND date = ? AND source = 'form'",
        )
        .bind(account_id)
        .bind(&day)
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query(
        "INSERT INTO leanfin_investment_flows (account_id, date, amount, tax, source, note) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(account_id)
    .bind(&day)
    .bind(amount)
    .bind(tax)
    .bind(source)
    .bind(note.filter(|n| !n.is_empty()))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Delete one typed flow. Imported ones (`indexa`) are read-only.
pub async fn delete_investment_flow(
    pool: &SqlitePool,
    user_id: i64,
    flow_id: i64,
) -> Result<(), InvestError> {
    let source: Option<String> = sqlx::query_scalar(
        "SELECT f.source FROM leanfin_investment_flows f \
         JOIN leanfin_accounts a ON a.id = f.account_id WHERE f.id = ? AND a.user_id = ?",
    )
    .bind(flow_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    match source.as_deref() {
        None => Err(InvestError::NotTracked),
        Some("indexa") => Err(InvestError::ReadOnly),
        Some(_) => {
            sqlx::query("DELETE FROM leanfin_investment_flows WHERE id = ?")
                .bind(flow_id)
                .execute(pool)
                .await?;
            Ok(())
        }
    }
}

/// What `track_investment` did.
#[derive(Debug, PartialEq)]
pub enum Tracking {
    Done,
    /// No entry on or before the date: the app cannot tell an account opened
    /// after it from one you only started typing into LeanFin, so it asks.
    /// Carries the account's first entry date.
    NeedsAnswer(NaiveDate),
}

/// Opt a manual account in, from `since`, or move that date ("Change start
/// date"; nothing is deleted: older flows are only ignored until it reaches
/// them). `funded_after` answers "was this account funded from your bank after
/// this date?" when there is no entry on or before it: yes tracks it from the
/// day before its first entry and records that first value as a deposit; no
/// takes the first entry as the baseline and writes no flow.
pub async fn track_investment(
    pool: &SqlitePool,
    user_id: i64,
    account_id: i64,
    since: NaiveDate,
    funded_after: Option<bool>,
) -> Result<Tracking, InvestError> {
    let kind: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT account_type, balance_currency FROM leanfin_accounts WHERE id = ? AND user_id = ?",
    )
    .bind(account_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    match kind {
        None => return Err(InvestError::NotTracked),
        Some((t, _)) if t != "manual" => return Err(InvestError::NotManual),
        Some((_, Some(c))) if !c.eq_ignore_ascii_case("EUR") => return Err(InvestError::NotEur),
        Some(_) => {}
    }
    let fmt = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    let has_before: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM leanfin_balance_snapshots WHERE account_id = ? AND date <= ?)",
    )
    .bind(account_id)
    .bind(fmt(since))
    .fetch_one(pool)
    .await?;
    let first: Option<(String, f64)> = sqlx::query_as(
        "SELECT date, balance FROM leanfin_balance_snapshots WHERE account_id = ? ORDER BY date ASC LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await?;

    let (tracked_since, opening) = match (has_before, first, funded_after) {
        (true, _, _) | (false, None, _) => (since, None),
        (false, Some((f, _)), None) => {
            let f = NaiveDate::parse_from_str(&f, "%Y-%m-%d").map_err(|_| InvestError::Invalid)?;
            return Ok(Tracking::NeedsAnswer(f));
        }
        (false, Some((f, _)), Some(false)) => {
            let f = NaiveDate::parse_from_str(&f, "%Y-%m-%d").map_err(|_| InvestError::Invalid)?;
            (f, None)
        }
        (false, Some((f, v)), Some(true)) => {
            let f = NaiveDate::parse_from_str(&f, "%Y-%m-%d").map_err(|_| InvestError::Invalid)?;
            (f - chrono::Duration::days(1), Some((f, v)))
        }
    };

    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO leanfin_investments (account_id, tracked_since) VALUES (?, ?) \
         ON CONFLICT(account_id) DO UPDATE SET tracked_since = excluded.tracked_since",
    )
    .bind(account_id)
    .bind(fmt(tracked_since))
    .execute(&mut *tx)
    .await?;
    if let Some((first_date, value)) = opening {
        // Re-answering "yes" must not stack a second opening deposit.
        sqlx::query("DELETE FROM leanfin_investment_flows WHERE account_id = ? AND note = ?")
            .bind(account_id)
            .bind(OPENING_NOTE)
            .execute(&mut *tx)
            .await?;
        if value > 0.0 {
            let flow = NewFlow {
                account_id,
                date: first_date,
                amount: value,
                tax: 0.0,
                source: "manual",
                note: Some(OPENING_NOTE),
            };
            record_investment_flow(&mut tx, user_id, &flow).await?;
        }
    }
    tx.commit().await?;
    Ok(Tracking::Done)
}

/// Stop tracking a manual account: its flows go with the row (foreign key),
/// so its deposits read as costs again in every year since the baseline.
pub async fn untrack_investment(
    pool: &SqlitePool,
    user_id: i64,
    account_id: i64,
) -> Result<(), InvestError> {
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT a.account_type FROM leanfin_accounts a \
         JOIN leanfin_investments i ON i.account_id = a.id WHERE a.id = ? AND a.user_id = ?",
    )
    .bind(account_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    match kind.as_deref() {
        None => return Err(InvestError::NotTracked),
        Some("manual") => {}
        // The import would track it again at the next run.
        Some(_) => return Err(InvestError::NotManual),
    }
    sqlx::query("DELETE FROM leanfin_investments WHERE account_id = ?")
        .bind(account_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Marks the deposit made when tracking starts; distinct enough that a typed note never collides.
pub(crate) const OPENING_NOTE: &str = "opening deposit (added when tracking started)";
/// Note of a flow confirmed from a bank-transfer suggestion.
pub(crate) const TRANSFER_NOTE: &str = "bank transfer";

/// Find a tracked manual account of the user by name, case-insensitively.
async fn tracked_account_by_name(
    pool: &SqlitePool,
    user_id: i64,
    name: &str,
) -> Result<Option<i64>, sqlx::Error> {
    // Compared in Rust: SQLite's lower() folds ASCII only.
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT a.id, COALESCE(a.account_name, a.bank_name) FROM leanfin_accounts a \
         JOIN leanfin_investments i ON i.account_id = a.id \
         WHERE a.user_id = ? AND a.archived = 0 ORDER BY a.id",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let name = name.to_lowercase();
    Ok(rows
        .into_iter()
        .find(|(_, n)| n.to_lowercase() == name)
        .map(|(id, _)| id))
}

// ── Command integration ─────────────────────────────────────

static ADD_TXN_PARAMS: &[CommandParam] = &[
    CommandParam {
        name: "description",
        description: "Transaction description",
        param_type: ParamType::Text,
        required: true,
    },
    CommandParam {
        name: "amount",
        description: "Transaction amount (negative for expenses)",
        param_type: ParamType::Number,
        required: true,
    },
];

static INVEST_FLOW_PARAMS: &[CommandParam] = &[
    CommandParam {
        name: "account",
        description: "Name of the tracked investment account",
        param_type: ParamType::Text,
        required: true,
    },
    CommandParam {
        name: "amount",
        description: "Money moved: positive deposited, negative withdrawn (before tax)",
        param_type: ParamType::Number,
        required: true,
    },
    CommandParam {
        name: "tax",
        description: "Tax withheld on a withdrawal (optional)",
        param_type: ParamType::Number,
        required: false,
    },
];

pub fn commands() -> Vec<CommandAction> {
    vec![
        CommandAction {
            app: "leanfin",
            name: "add_transaction",
            description: "Add a manual expense transaction",
            params: ADD_TXN_PARAMS,
        },
        CommandAction {
            app: "leanfin",
            name: "record_investment_flow",
            description: "Record money deposited into (or withdrawn from) a tracked investment account, dated today",
            params: INVEST_FLOW_PARAMS,
        },
    ]
}

pub async fn dispatch(
    pool: &SqlitePool,
    user_id: i64,
    action: &str,
    params: &HashMap<String, serde_json::Value>,
    _base_path: &str,
) -> Result<CommandResult, String> {
    match action {
        "add_transaction" => {
            let description =
                text_param(params, "description").ok_or("Missing description parameter")?;
            let amount = params
                .get("amount")
                .and_then(|v| v.as_f64())
                .ok_or("Missing amount parameter")?;

            let account_id = first_manual_account(pool, user_id)
                .await
                .map_err(|e| format!("Database error: {e}"))?
                .ok_or("No manual account found. Create a manual account in LeanFin first.")?;

            add_transaction(pool, account_id, description, amount)
                .await
                .map_err(|e| format!("Database error: {e}"))?;

            Ok(CommandResult::message(format!(
                "Transaction added: \"{description}\" ({amount:.2})"
            )))
        }
        "record_investment_flow" => {
            let name = text_param(params, "account").ok_or("Missing account parameter")?;
            let amount = params
                .get("amount")
                .and_then(|v| v.as_f64())
                .ok_or("Missing amount parameter")?;
            let tax = params.get("tax").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let account_id = tracked_account_by_name(pool, user_id, name)
                .await
                .map_err(|e| format!("Database error: {e}"))?
                .ok_or_else(|| format!("No tracked investment account called \"{name}\"."))?;
            let today = chrono::Local::now().date_naive();
            let mut conn = pool
                .acquire()
                .await
                .map_err(|e| format!("Database error: {e}"))?;
            let flow = NewFlow {
                account_id,
                date: today,
                amount,
                tax,
                source: "manual",
                note: None,
            };
            record_investment_flow(&mut conn, user_id, &flow)
                .await
                .map_err(|e| e.to_string())?;
            Ok(CommandResult::message(format!(
                "Recorded {amount:.2} {} \"{name}\"",
                if amount >= 0.0 { "into" } else { "out of" }
            )))
        }
        _ => Err(format!("Unknown LeanFin action: {action}")),
    }
}

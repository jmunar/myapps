use anyhow::{Context, Result};
use chrono::{Duration, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::time::Instant;

use super::super::settings::EnableBankingCredentials;

const API_BASE: &str = "https://api.enablebanking.com";

// ── JWT auth ──────────────────────────────────────────────────────

fn make_jwt(creds: &EnableBankingCredentials) -> Result<String> {
    let key =
        EncodingKey::from_rsa_pem(creds.key_pem.as_bytes()).context("invalid RSA private key")?;

    let now = Utc::now().timestamp();
    let claims = JwtClaims {
        iss: "enablebanking.com".into(),
        aud: "api.enablebanking.com".into(),
        iat: now,
        exp: now + 3600,
    };

    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(creds.app_id.clone());

    jsonwebtoken::encode(&header, &claims, &key).context("failed to sign JWT")
}

#[derive(Serialize)]
struct JwtClaims {
    iss: String,
    aud: String,
    iat: i64,
    exp: i64,
}

fn client(creds: &EnableBankingCredentials) -> Result<reqwest::Client> {
    let token = make_jwt(creds)?;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .context("failed to build HTTP client")
}

// ── API types ─────────────────────────────────────────────────────

#[derive(Serialize)]
struct AuthRequest {
    access: AuthAccess,
    aspsp: AuthAspsp,
    state: String,
    redirect_url: String,
    psu_type: String,
}

#[derive(Serialize)]
struct AuthAccess {
    valid_until: String,
    balances: bool,
    transactions: bool,
}

#[derive(Serialize)]
struct AuthAspsp {
    name: String,
    country: String,
}

#[derive(Deserialize)]
pub struct AuthResponse {
    pub url: String,
}

#[derive(Serialize)]
struct SessionRequest {
    code: String,
}

#[derive(Deserialize)]
pub struct SessionResponse {
    pub session_id: String,
    pub accounts: Vec<SessionAccount>,
    pub access: SessionAccess,
}

#[derive(Deserialize)]
pub struct SessionAccount {
    pub uid: String,
    pub account_id: Option<AccountId>,
}

#[derive(Deserialize)]
pub struct AccountId {
    pub iban: Option<String>,
}

#[derive(Deserialize)]
pub struct SessionAccess {
    pub valid_until: String,
}

#[derive(Deserialize)]
pub struct TransactionsResponse {
    pub transactions: Vec<BankTransaction>,
    pub continuation_key: Option<String>,
}

#[derive(Deserialize)]
pub struct BankTransaction {
    pub transaction_id: Option<String>,
    pub entry_reference: Option<String>,
    pub booking_date: Option<String>,
    pub value_date: Option<String>,
    pub transaction_amount: TransactionAmount,
    pub credit_debit_indicator: Option<String>,
    pub creditor: Option<Party>,
    pub debtor: Option<Party>,
    pub remittance_information: Option<Vec<String>>,
    pub balance_after_transaction: Option<BalanceAmount>,
}

impl BankTransaction {
    /// Booking date, else value date. `None` means the bank sent neither, and
    /// the transaction cannot be placed on a day at all.
    pub fn date(&self) -> Option<&str> {
        self.booking_date.as_deref().or(self.value_date.as_deref())
    }

    pub fn description(&self) -> String {
        self.remittance_information
            .as_ref()
            .map(|v| v.join(" "))
            .unwrap_or_default()
    }

    pub fn counterparty(&self) -> Option<String> {
        self.creditor
            .as_ref()
            .or(self.debtor.as_ref())
            .and_then(|p| p.name.clone())
    }
}

/// The `external_id` to store for each transaction, index-aligned with `txns`.
///
/// The bank's own id when it sends one. Otherwise a hash of what the
/// transaction says (date, amount, currency, direction, description,
/// counterparty) plus how many identical ones came before it in this response,
/// so two identical coffees on one day stay two rows, and the next sync — whose
/// window holds whole days — derives the same ids again instead of duplicates.
pub fn external_ids(txns: &[BankTransaction]) -> Vec<String> {
    let mut seen: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    txns.iter()
        .map(|tx| {
            if let Some(id) = tx
                .transaction_id
                .as_deref()
                .or(tx.entry_reference.as_deref())
            {
                return id.to_string();
            }
            let key = format!(
                "{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}",
                tx.date().unwrap_or(""),
                tx.transaction_amount.amount,
                tx.transaction_amount.currency,
                tx.credit_debit_indicator.as_deref().unwrap_or(""),
                tx.description(),
                tx.counterparty().unwrap_or_default(),
            );
            let hash = fnv1a(key.as_bytes());
            let n = seen.entry(hash).or_insert(0);
            let id = format!("h:{hash:016x}:{n}");
            *n += 1;
            id
        })
        .collect()
}

/// 64-bit FNV-1a: stable across Rust versions and runs, unlike `DefaultHasher`,
/// which matters because the result is persisted as an id.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[derive(Deserialize)]
pub struct TransactionAmount {
    pub currency: String,
    pub amount: String,
}

#[derive(Deserialize)]
pub struct Party {
    pub name: Option<String>,
}

#[derive(Deserialize)]
pub struct BalanceAmount {
    pub amount: Option<String>,
}

#[derive(Deserialize)]
pub struct BalancesResponse {
    pub balances: Vec<BankBalance>,
}

#[derive(Deserialize)]
pub struct BankBalance {
    pub balance_amount: BalanceAmountFull,
    pub balance_type: String,
    #[serde(default)]
    pub reference_date: Option<String>,
}

#[derive(Deserialize)]
pub struct BalanceAmountFull {
    pub amount: String,
    pub currency: String,
}

/// Pick the most useful balance by type priority.
pub fn pick_best_balance(balances: &[BankBalance]) -> Option<&BankBalance> {
    const PRIORITY: &[&str] = &["ITAV", "CLAV", "XPCD", "ITBD", "CLBD"];
    for prio in PRIORITY {
        if let Some(b) = balances.iter().find(|b| b.balance_type == *prio) {
            return Some(b);
        }
    }
    balances.first()
}

// ── Payload logging ──────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
async fn save_payload(
    pool: &SqlitePool,
    account_id: Option<i64>,
    method: &str,
    endpoint: &str,
    request_body: Option<&str>,
    response_body: &str,
    status_code: u16,
    duration_ms: u64,
) {
    if let Err(e) = sqlx::query(
        r#"INSERT INTO leanfin_api_payloads (account_id, method, endpoint, request_body, response_body, status_code, duration_ms)
           VALUES (?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(account_id)
    .bind(method)
    .bind(endpoint)
    .bind(request_body)
    .bind(response_body)
    .bind(status_code as i32)
    .bind(duration_ms as i64)
    .execute(pool)
    .await
    {
        tracing::warn!("Failed to save API payload: {e:#}");
    }
}

// ── API calls ─────────────────────────────────────────────────────

/// Start bank authorization. Returns the URL to redirect the user to.
pub async fn start_auth(
    pool: &SqlitePool,
    creds: &EnableBankingCredentials,
    bank_name: &str,
    country: &str,
    state: &str,
    valid_days: i64,
) -> Result<AuthResponse> {
    let valid_until = (Utc::now() + Duration::days(valid_days))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let body = AuthRequest {
        access: AuthAccess {
            valid_until,
            balances: true,
            transactions: true,
        },
        aspsp: AuthAspsp {
            name: bank_name.to_string(),
            country: country.to_string(),
        },
        state: state.to_string(),
        redirect_url: creds.redirect_uri.clone(),
        psu_type: "personal".to_string(),
    };

    let request_json = serde_json::to_string(&body).unwrap_or_default();
    let start = Instant::now();

    let resp = client(creds)?
        .post(format!("{API_BASE}/auth"))
        .json(&body)
        .send()
        .await
        .context("failed to send auth request")?;

    let status_code = resp.status().as_u16();
    let text = resp.text().await.context("failed to read auth response")?;
    let duration_ms = start.elapsed().as_millis() as u64;

    save_payload(
        pool,
        None,
        "POST",
        "/auth",
        Some(&request_json),
        &text,
        status_code,
        duration_ms,
    )
    .await;

    if status_code >= 400 {
        anyhow::bail!("Enable Banking auth failed ({status_code}): {text}");
    }

    serde_json::from_str(&text).context("failed to parse auth response")
}

/// Exchange authorization code for a session with account list.
pub async fn create_session(
    pool: &SqlitePool,
    creds: &EnableBankingCredentials,
    code: &str,
) -> Result<SessionResponse> {
    let request_body = SessionRequest {
        code: code.to_string(),
    };
    let request_json = serde_json::to_string(&request_body).unwrap_or_default();
    let start = Instant::now();

    let resp = client(creds)?
        .post(format!("{API_BASE}/sessions"))
        .json(&request_body)
        .send()
        .await
        .context("failed to send session request")?;

    let status_code = resp.status().as_u16();
    let text = resp
        .text()
        .await
        .context("failed to read session response")?;
    let duration_ms = start.elapsed().as_millis() as u64;

    save_payload(
        pool,
        None,
        "POST",
        "/sessions",
        Some(&request_json),
        &text,
        status_code,
        duration_ms,
    )
    .await;

    if status_code >= 400 {
        anyhow::bail!("Enable Banking session failed ({status_code}): {text}");
    }

    serde_json::from_str(&text).context("failed to parse session response")
}

/// Fetch transactions for an account. Handles pagination automatically.
pub async fn get_transactions(
    pool: &SqlitePool,
    creds: &EnableBankingCredentials,
    account_uid: &str,
    date_from: &str,
    account_id: Option<i64>,
) -> Result<Vec<BankTransaction>> {
    let http = client(creds)?;
    let mut all = Vec::new();
    let mut continuation_key: Option<String> = None;

    let mut page = 0u32;

    loop {
        page += 1;

        let url = format!("{API_BASE}/accounts/{account_uid}/transactions");
        let req = match &continuation_key {
            Some(key) => http.get(&url).query(&[("continuation_key", key.as_str())]),
            None => http.get(&url).query(&[("date_from", date_from)]),
        };

        let start = Instant::now();

        let raw = req
            .send()
            .await
            .context("failed to send transactions request")?;

        let status_code = raw.status().as_u16();
        let text = raw
            .text()
            .await
            .context("failed to read transactions response")?;
        let duration_ms = start.elapsed().as_millis() as u64;

        save_payload(
            pool,
            account_id,
            "GET",
            "/accounts/{uid}/transactions",
            None,
            &text,
            status_code,
            duration_ms,
        )
        .await;

        if status_code >= 400 {
            anyhow::bail!("Enable Banking transactions failed ({status_code}): {text}");
        }

        let resp: TransactionsResponse =
            serde_json::from_str(&text).context("failed to parse transactions response")?;

        tracing::info!(
            "Transactions page {page}: {} items (total so far: {})",
            resp.transactions.len(),
            all.len() + resp.transactions.len(),
        );

        all.extend(resp.transactions);

        match resp.continuation_key {
            Some(key) if !key.is_empty() => continuation_key = Some(key),
            _ => break,
        }
    }

    Ok(all)
}

/// Fetch balances for an account.
pub async fn get_balances(
    pool: &SqlitePool,
    creds: &EnableBankingCredentials,
    account_uid: &str,
    account_id: Option<i64>,
) -> Result<Vec<BankBalance>> {
    let start = Instant::now();

    let resp = client(creds)?
        .get(format!("{API_BASE}/accounts/{account_uid}/balances"))
        .send()
        .await
        .context("failed to send balances request")?;

    let status_code = resp.status().as_u16();
    let text = resp
        .text()
        .await
        .context("failed to read balances response")?;
    let duration_ms = start.elapsed().as_millis() as u64;

    save_payload(
        pool,
        account_id,
        "GET",
        "/accounts/{uid}/balances",
        None,
        &text,
        status_code,
        duration_ms,
    )
    .await;

    if status_code >= 400 {
        anyhow::bail!("Enable Banking balances failed ({status_code}): {text}");
    }

    let data: BalancesResponse =
        serde_json::from_str(&text).context("failed to parse balances response")?;
    Ok(data.balances)
}

/// Persist a re-authorized bank session onto existing account rows.
///
/// A single bank consent covers ALL of the bank's accounts, and Enable Banking
/// rotates the per-account `uid` on every new session — so the UIDs returned here
/// never match what we previously stored and cannot be used as the match key.
/// We match on the IBAN (stable across sessions) instead, and refresh every account
/// the session returned, not just the one whose "re-authorize" button was clicked,
/// so no sibling account of the same bank is left with a stale/expired session.
///
/// Returns the number of account rows updated.
pub async fn apply_reauth_session(
    pool: &SqlitePool,
    user_id: i64,
    reauth_account_id: i64,
    session_id: &str,
    expires_at: chrono::NaiveDateTime,
    accounts: &[SessionAccount],
) -> u64 {
    let mut updated = 0u64;
    let mut unmatched: Vec<&SessionAccount> = Vec::new();

    for account in accounts {
        let iban = account
            .account_id
            .as_ref()
            .and_then(|id| id.iban.as_deref());

        let matched = match iban {
            Some(iban) => {
                let result = sqlx::query(IBAN_ROW_UPDATE)
                    .bind(session_id)
                    .bind(&account.uid)
                    .bind(expires_at)
                    .bind(user_id)
                    .bind(iban)
                    .execute(pool)
                    .await;

                match result {
                    Ok(r) => {
                        updated += r.rows_affected();
                        r.rows_affected() > 0
                    }
                    Err(e) => {
                        tracing::error!("Failed to update account {}: {e}", account.uid);
                        false
                    }
                }
            }
            None => false,
        };

        if !matched {
            unmatched.push(account);
        }
    }

    // Fallback for a row that has no stored IBAN to match on (e.g. an older link
    // where the bank didn't return one): update the specific account that was
    // reauthed, using the first session account we couldn't otherwise place.
    // COALESCE keeps any existing IBAN rather than overwriting it.
    if updated == 0
        && let Some(first) = unmatched.first()
    {
        let iban = first.account_id.as_ref().and_then(|id| id.iban.as_deref());
        match sqlx::query(
            "UPDATE leanfin_accounts SET session_id = ?, account_uid = ?, iban = COALESCE(iban, ?), session_expires_at = ? WHERE id = ? AND user_id = ?",
        )
        .bind(session_id)
        .bind(&first.uid)
        .bind(iban)
        .bind(expires_at)
        .bind(reauth_account_id)
        .bind(user_id)
        .execute(pool)
        .await
        {
            Ok(r) => updated += r.rows_affected(),
            Err(e) => {
                tracing::error!("Reauth fallback failed for account {reauth_account_id}: {e}")
            }
        }
    }

    updated
}

/// Move a session onto the user's one bank row for an IBAN. `account_uid` is
/// UNIQUE, so updating every row with that IBAN fails exactly when there are
/// several (duplicates left by the old re-link bug, or an archived copy):
/// take one, preferring a live row over an archived one.
const IBAN_ROW_UPDATE: &str =
    "UPDATE leanfin_accounts SET session_id = ?, account_uid = ?, session_expires_at = ?
     WHERE id = (SELECT id FROM leanfin_accounts
                 WHERE user_id = ? AND account_type = 'bank' AND iban = ?
                 ORDER BY archived ASC, id ASC LIMIT 1)";

/// Persist the accounts of a fresh "Link bank" session.
///
/// Linking a bank the user already has (instead of re-authorizing it) returns
/// the same accounts under rotated uids, so inserting by uid would duplicate
/// every account and re-import its 90 days of transactions. An account whose
/// IBAN the user already has takes the new session onto that row instead.
///
/// Returns the number of account rows inserted or refreshed.
pub async fn apply_new_link(
    pool: &SqlitePool,
    user_id: i64,
    bank_name: &str,
    country: &str,
    session_id: &str,
    expires_at: chrono::NaiveDateTime,
    accounts: &[SessionAccount],
) -> u64 {
    let mut linked = 0u64;
    for account in accounts {
        let iban = account
            .account_id
            .as_ref()
            .and_then(|id| id.iban.as_deref());

        let refreshed = match iban {
            Some(iban) => sqlx::query(IBAN_ROW_UPDATE)
                .bind(session_id)
                .bind(&account.uid)
                .bind(expires_at)
                .bind(user_id)
                .bind(iban)
                .execute(pool)
                .await
                .map(|r| r.rows_affected()),
            None => Ok(0),
        };

        let result = match refreshed {
            Ok(0) => sqlx::query(
                r#"INSERT OR IGNORE INTO leanfin_accounts
                   (user_id, bank_name, bank_country, iban, session_id, account_uid, session_expires_at, account_type)
                   VALUES (?, ?, ?, ?, ?, ?, ?, 'bank')"#,
            )
            .bind(user_id)
            .bind(bank_name)
            .bind(country)
            .bind(iban)
            .bind(session_id)
            .bind(&account.uid)
            .bind(expires_at)
            .execute(pool)
            .await
            .map(|r| r.rows_affected()),
            other => other,
        };

        match result {
            Ok(n) => linked += n,
            Err(e) => tracing::error!("Failed to store account {}: {e}", account.uid),
        }
    }
    linked
}

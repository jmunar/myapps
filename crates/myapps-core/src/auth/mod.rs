use anyhow::{Context, Result};
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use axum::{
    extract::Request,
    http::HeaderName,
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use rand::Rng;
use sqlx::SqlitePool;
use tower_cookies::Cookies;

use crate::models::user_settings;

const SESSION_COOKIE: &str = "session";
const SESSION_DURATION_DAYS: i64 = 30;
// One second is the smallest time travel that still sorts correctly.
const ONE_HOUR_SECS: u64 = 3_600;
const ONE_DAY_SECS: u64 = 86_400;

/// "now" as the TEXT timestamp every table stores, in the format chrono wrote
/// before it was dropped (`NaiveDateTime`'s default), so stored rows and these
/// strings compare identically as strings.
pub fn now() -> String {
    sqlite_timestamp(std::time::SystemTime::now())
}

/// A `SystemTime` in the stored format, to the second: a sub-second part that
/// chrono omitted would sort after all existing rows for that second.
pub fn sqlite_timestamp(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!(
        "{}",
        jiff::Timestamp::from_second(secs as i64).unwrap_or_default()
    )
    .replace('T', " ")
    .replace('Z', "")
}

fn in_seconds(secs: u64) -> std::time::SystemTime {
    std::time::SystemTime::now() + std::time::Duration::from_secs(secs)
}

pub async fn create_user(pool: &SqlitePool, username: &str, password: &str) -> Result<i64> {
    let salt = SaltString::generate(&mut rand_core_06::OsRng);
    let password_hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("failed to hash password: {e}"))?
        .to_string();

    let result =
        sqlx::query("INSERT INTO users (username, password_hash) VALUES (?, ?) RETURNING id")
            .bind(username)
            .bind(&password_hash)
            .fetch_one(pool)
            .await
            .context("failed to create user")?;

    Ok(sqlx::Row::get(&result, "id"))
}

pub async fn verify_password(pool: &SqlitePool, username: &str, password: &str) -> Result<i64> {
    let row = sqlx::query_as::<_, crate::models::User>(
        "SELECT id, username, password_hash, created_at FROM users WHERE username = ?",
    )
    .bind(username)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| anyhow::anyhow!("invalid credentials"))?;

    let parsed_hash = PasswordHash::new(&row.password_hash)
        .map_err(|e| anyhow::anyhow!("invalid hash in database: {e}"))?;

    Argon2::default()
        .verify_password(password.as_bytes(), &parsed_hash)
        .map_err(|_| anyhow::anyhow!("invalid credentials"))?;

    Ok(row.id)
}

pub async fn create_session(pool: &SqlitePool, user_id: i64) -> Result<String> {
    let token: String = hex::encode(rand::rng().random::<[u8; 32]>());
    let expires_at = sqlite_timestamp(in_seconds(SESSION_DURATION_DAYS as u64 * ONE_DAY_SECS));

    sqlx::query("INSERT INTO sessions (token, user_id, expires_at) VALUES (?, ?, ?)")
        .bind(&token)
        .bind(user_id)
        .bind(expires_at)
        .execute(pool)
        .await?;

    Ok(token)
}

pub async fn delete_session(pool: &SqlitePool, token: &str) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE token = ?")
        .bind(token)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_user_id_from_session(pool: &SqlitePool, token: &str) -> Result<Option<i64>> {
    let now = now();
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT user_id FROM sessions WHERE token = ? AND expires_at > ?")
            .bind(token)
            .bind(now)
            .fetch_optional(pool)
            .await?;

    Ok(row.map(|r| r.0))
}

/// Axum middleware that redirects to /login if the user is not authenticated.
/// Also injects `Lang` into request extensions based on user preferences.
pub async fn require_auth(
    cookies: Cookies,
    state: axum::extract::State<crate::routes::AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    // SSO: check trusted header from reverse proxy.
    // Extract the username synchronously (no borrow of `request` across await).
    let sso_username = state
        .config
        .auth_sso_header
        .as_deref()
        .and_then(|h| HeaderName::try_from(h).ok())
        .and_then(|h| request.headers().get(&h).cloned())
        .and_then(|v| v.to_str().ok().map(|s| s.to_string()))
        .filter(|u| !u.is_empty());

    if let Some(username) = sso_username {
        match get_or_create_sso_user(&state.pool, &username).await {
            Ok(user_id) => {
                touch_last_active(&state.pool, user_id).await;
                let lang = user_settings::get_language(&state.pool, user_id).await;
                request.extensions_mut().insert(UserId(user_id));
                request.extensions_mut().insert(lang);
                record_user_in_span(user_id);
                let mut response = next.run(request).await;
                // The request is gone by the time the response line is written.
                response.extensions_mut().insert(UserId(user_id));
                return response;
            }
            Err(e) => {
                tracing::error!("SSO user lookup/create failed for {username:?}: {e}");
            }
        }
    }

    // Cookie-based session authentication
    let has_cookie = cookies.get(SESSION_COOKIE).is_some();
    let authenticated = async {
        let cookie = cookies.get(SESSION_COOKIE)?;
        let user_id = get_user_id_from_session(&state.pool, cookie.value())
            .await
            .ok()
            .flatten()?;
        Some(user_id)
    }
    .await;

    match authenticated {
        Some(user_id) => {
            touch_last_active(&state.pool, user_id).await;
            let lang = user_settings::get_language(&state.pool, user_id).await;
            request.extensions_mut().insert(UserId(user_id));
            request.extensions_mut().insert(lang);
            record_user_in_span(user_id);
            let mut response = next.run(request).await;
            // The request is gone by the time the response line is written.
            response.extensions_mut().insert(UserId(user_id));
            response
        }
        None => {
            if has_cookie {
                tracing::warn!("Auth failed: session cookie is expired or invalid");
            } else {
                tracing::debug!("Unauthenticated request, redirecting to login");
            }
            let login_url = format!("{}/login", state.config.base_path);
            Redirect::to(&login_url).into_response()
        }
    }
}

/// Attach the authenticated user to the per-request trace span created by
/// `routes::build_router`. Only the numeric id is recorded: usernames (which may
/// be email addresses) stay out of the logs, and the id still ties every request
/// line of one session together.
fn record_user_in_span(user_id: i64) {
    tracing::Span::current().record("user_id", user_id);
}

/// Look up a user by username, creating them if they don't exist.
/// SSO-created users get a placeholder password hash that can never match,
/// so password login is impossible for them.
async fn get_or_create_sso_user(pool: &SqlitePool, username: &str) -> Result<i64> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT id FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(pool)
        .await?;

    if let Some((id,)) = row {
        return Ok(id);
    }

    // Create with a placeholder hash that Argon2 verification will never accept
    let result =
        sqlx::query("INSERT INTO users (username, password_hash) VALUES (?, ?) RETURNING id")
            .bind(username)
            .bind("!sso")
            .fetch_one(pool)
            .await
            .context("failed to create SSO user")?;

    let user_id: i64 = sqlx::Row::get(&result, "id");
    tracing::info!("Auto-created SSO user {username:?} (id={user_id})");
    Ok(user_id)
}

#[derive(Clone, Copy)]
pub struct UserId(pub i64);

pub async fn create_invite(pool: &SqlitePool) -> Result<String> {
    let token: String = hex::encode(rand::rng().random::<[u8; 32]>());
    let expires_at = sqlite_timestamp(in_seconds(48 * ONE_HOUR_SECS));

    sqlx::query("INSERT INTO invites (token, expires_at) VALUES (?, ?)")
        .bind(&token)
        .bind(expires_at)
        .execute(pool)
        .await?;

    Ok(token)
}

#[derive(Debug)]
pub enum InviteError {
    NotFound,
    Expired,
    AlreadyUsed,
}

impl std::fmt::Display for InviteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "not_found"),
            Self::Expired => write!(f, "expired"),
            Self::AlreadyUsed => write!(f, "already_used"),
        }
    }
}

pub async fn validate_invite(
    pool: &SqlitePool,
    token: &str,
) -> std::result::Result<(), InviteError> {
    let invite = sqlx::query_as::<_, crate::models::Invite>(
        "SELECT token, expires_at, used_at, created_at FROM invites WHERE token = ?",
    )
    .bind(token)
    .fetch_optional(pool)
    .await
    .map_err(|_| InviteError::NotFound)?
    .ok_or(InviteError::NotFound)?;

    if invite.used_at.is_some() {
        return Err(InviteError::AlreadyUsed);
    }
    if invite.expires_at < now() {
        return Err(InviteError::Expired);
    }
    Ok(())
}

pub async fn mark_invite_used(pool: &SqlitePool, token: &str) -> Result<()> {
    let now = now();
    sqlx::query("UPDATE invites SET used_at = ? WHERE token = ?")
        .bind(now)
        .bind(token)
        .execute(pool)
        .await?;
    Ok(())
}

/// Update the user's last_active_at timestamp, at most once per hour to avoid
/// excessive writes on every request.
pub async fn touch_last_active(pool: &SqlitePool, user_id: i64) {
    let now = now();
    // Only update if the last recorded activity is older than 1 hour (or NULL)
    let cutoff = sqlite_timestamp(
        std::time::SystemTime::now() - std::time::Duration::from_secs(ONE_HOUR_SECS),
    );
    let _ = sqlx::query(
        "UPDATE users SET last_active_at = ? WHERE id = ? AND (last_active_at IS NULL OR last_active_at < ?)",
    )
    .bind(&now)
    .bind(user_id)
    .bind(cutoff)
    .execute(pool)
    .await;
}

/// Delete users who have been inactive for more than `days` days.
/// Returns the number of deleted users.
pub async fn cleanup_inactive_users(pool: &SqlitePool, days: i64) -> Result<u64> {
    let cutoff = sqlite_timestamp(
        std::time::SystemTime::now() - std::time::Duration::from_secs(days as u64 * ONE_DAY_SECS),
    );
    let result =
        sqlx::query("DELETE FROM users WHERE last_active_at IS NOT NULL AND last_active_at < ?")
            .bind(cutoff)
            .execute(pool)
            .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> std::time::SystemTime {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(s.parse().unwrap())
    }

    #[test]
    fn timestamps_keep_chronos_stored_format() {
        // NaiveDateTime's Display, which chrono's SQLite encoding wrote: a
        // space before the time, UTC, no offset, no sub-second part.
        assert_eq!(sqlite_timestamp(at("1700000000")), "2023-11-14 22:13:20");
        assert_eq!(now().len(), "2023-11-14 22:13:20".len());
    }

    #[test]
    fn stored_timestamps_still_order_against_new_ones() {
        assert!("2024-02-01 00:00:00" < now().as_str());
    }
}

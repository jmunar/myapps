use std::str::FromStr;

use sqlx::ConnectOptions;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use web_push::{
    ContentEncoding, IsahcWebPushClient, SubscriptionInfo, VapidSignatureBuilder, WebPushClient,
    WebPushMessageBuilder,
};

use crate::config::Config;

/// Log a notification for `user_id` and push it to every browser that user
/// subscribed. Logs errors but does not fail. Only that user's devices: the
/// message can carry bank names, balances and file names.
///
/// Takes no pool on purpose. Callers hold their app's scoped pool, whose
/// authorizer refuses writes to core tables, so the log insert (and the
/// stale-subscription delete) used to be denied. Notifications are a core
/// service and rare (a few a day), so this opens its own connection.
pub async fn send(config: &Config, user_id: i64, title: &str, body: &str) {
    deliver(
        &config.database_url,
        config.vapid_private_key.as_deref(),
        config.vapid_subject.as_deref(),
        user_id,
        title,
        body,
    )
    .await
}

async fn deliver(
    database_url: &str,
    private_key: Option<&str>,
    subject: Option<&str>,
    user_id: i64,
    title: &str,
    body: &str,
) {
    let mut conn = match open(database_url).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("Failed to open database for push notification: {e}");
            return;
        }
    };

    // Logged before delivery, so the alert is on record even when VAPID is
    // unconfigured or every push fails.
    if let Err(e) =
        sqlx::query("INSERT INTO push_notifications (user_id, title, body) VALUES (?, ?, ?)")
            .bind(user_id)
            .bind(title)
            .bind(body)
            .execute(&mut conn)
            .await
    {
        tracing::warn!("Failed to log push notification: {e}");
    }

    let Some(private_key) = private_key else {
        tracing::debug!("VAPID not configured, skipping push notification");
        return;
    };

    let subs = match subscriptions_for(&mut conn, user_id).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Failed to query push subscriptions: {e}");
            return;
        }
    };

    if subs.is_empty() {
        tracing::debug!("No push subscriptions, skipping notification");
        return;
    }

    let partial_builder = match VapidSignatureBuilder::from_base64_no_sub(private_key) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("Failed to parse VAPID private key: {e}");
            return;
        }
    };

    let client = match IsahcWebPushClient::new() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("Failed to create push client: {e}");
            return;
        }
    };

    let payload = serde_json::json!({ "title": title, "body": body }).to_string();

    let subject = subject.unwrap_or("mailto:noreply@example.com");

    for sub in &subs {
        let info = SubscriptionInfo::new(&sub.endpoint, &sub.p256dh, &sub.auth);

        let mut sig_builder = partial_builder.clone().add_sub_info(&info);
        sig_builder.add_claim("sub", subject);

        let sig = match sig_builder.build() {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("Failed to build VAPID signature: {e}");
                continue;
            }
        };

        let mut msg_builder = WebPushMessageBuilder::new(&info);
        msg_builder.set_payload(ContentEncoding::Aes128Gcm, payload.as_bytes());
        msg_builder.set_vapid_signature(sig);

        let message = match msg_builder.build() {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("Failed to build push message: {e}");
                continue;
            }
        };

        match client.send(message).await {
            Ok(()) => {
                tracing::debug!("Push notification sent to {}", sub.endpoint);
            }
            Err(e) => {
                let err_str = format!("{e}");
                let is_gone = err_str.contains("410")
                    || err_str.contains("404")
                    || err_str.contains("Gone")
                    || err_str.contains("Not Found");
                if is_gone {
                    tracing::info!("Removing stale subscription: {}", sub.endpoint);
                    let _ = sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = ?")
                        .bind(&sub.endpoint)
                        .execute(&mut conn)
                        .await;
                } else {
                    tracing::warn!("Push notification failed for {}: {e}", sub.endpoint);
                }
            }
        }
    }
}

/// The browsers subscribed by `user_id`: whoever last subscribed from a browser
/// owns it (the subscribe upsert moves the row to them).
async fn subscriptions_for(
    conn: &mut SqliteConnection,
    user_id: i64,
) -> sqlx::Result<Vec<Subscription>> {
    sqlx::query_as("SELECT endpoint, p256dh, auth FROM push_subscriptions WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(conn)
        .await
}

/// An unscoped connection: foreign keys on, like every pool in `db`.
async fn open(database_url: &str) -> sqlx::Result<SqliteConnection> {
    SqliteConnectOptions::from_str(database_url)?
        .foreign_keys(true)
        .connect()
        .await
}

#[derive(sqlx::FromRow)]
struct Subscription {
    endpoint: String,
    p256dh: String,
    auth: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "sqlite:file:notify_test?mode=memory&cache=shared";

    /// Each user's alerts go only to the browsers that user subscribed.
    #[tokio::test]
    async fn subscriptions_are_filtered_by_user() {
        // The pool keeps the shared in-memory database alive.
        let pool = crate::db::init(URL, &[]).await.unwrap();
        let a = crate::auth::create_user(&pool, "a", "pw").await.unwrap();
        let b = crate::auth::create_user(&pool, "b", "pw").await.unwrap();
        for (user, endpoint) in [(a, "https://push.example/a"), (b, "https://push.example/b")] {
            sqlx::query(
                "INSERT INTO push_subscriptions (user_id, endpoint, p256dh, auth) VALUES (?, ?, 'k', 'x')",
            )
            .bind(user)
            .bind(endpoint)
            .execute(&pool)
            .await
            .unwrap();
        }

        let mut conn = open(URL).await.unwrap();
        let for_a = subscriptions_for(&mut conn, a).await.unwrap();
        assert_eq!(for_a.len(), 1);
        assert_eq!(for_a[0].endpoint, "https://push.example/a");
    }

    /// Every notification is logged against its user, even with VAPID off,
    /// and the log goes with the user.
    #[tokio::test]
    async fn notifications_are_logged_per_user() {
        let url = "sqlite:file:notify_log_test?mode=memory&cache=shared";
        let pool = crate::db::init(url, &[]).await.unwrap();
        let a = crate::auth::create_user(&pool, "a", "pw").await.unwrap();

        deliver(url, None, None, a, "LeanFin", "Sync failed").await;

        let logged: Vec<(i64, String, String)> =
            sqlx::query_as("SELECT user_id, title, body FROM push_notifications")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(logged, vec![(a, "LeanFin".into(), "Sync failed".into())]);

        sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(a)
            .execute(&pool)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM push_notifications")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }
}

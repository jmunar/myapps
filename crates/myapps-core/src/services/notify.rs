use sqlx::SqlitePool;
use web_push::{
    ContentEncoding, IsahcWebPushClient, SubscriptionInfo, VapidSignatureBuilder, WebPushClient,
    WebPushMessageBuilder,
};

use crate::config::Config;

/// Send a push notification to every browser `user_id` subscribed. Logs errors
/// but does not fail. Only that user's devices: the message can carry bank
/// names, balances and file names.
pub async fn send(pool: &SqlitePool, config: &Config, user_id: i64, title: &str, body: &str) {
    let Some(private_key) = config.vapid_private_key.as_deref() else {
        tracing::debug!("VAPID not configured, skipping push notification");
        return;
    };

    let subs = match subscriptions_for(pool, user_id).await {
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

    let subject = config
        .vapid_subject
        .as_deref()
        .unwrap_or("mailto:noreply@example.com");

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
                        .execute(pool)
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
async fn subscriptions_for(pool: &SqlitePool, user_id: i64) -> sqlx::Result<Vec<Subscription>> {
    sqlx::query_as("SELECT endpoint, p256dh, auth FROM push_subscriptions WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(pool)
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

    /// Each user's alerts go only to the browsers that user subscribed.
    #[tokio::test]
    async fn subscriptions_are_filtered_by_user() {
        let pool = crate::db::init("sqlite:file:notify_test?mode=memory&cache=shared", &[])
            .await
            .unwrap();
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

        let for_a = subscriptions_for(&pool, a).await.unwrap();
        assert_eq!(for_a.len(), 1);
        assert_eq!(for_a[0].endpoint, "https://push.example/a");
    }
}

#[tokio::test]
async fn dashboard_shows_sync_button() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;
    app.seed_and_login(&myapps_leanfin::LeanFinApp).await;

    let response = app.server.get("/leanfin").await;
    let body = response.text();
    assert!(body.contains(r#"id="sync-container"#));
    assert!(body.contains("sync-container"));
    assert!(body.contains(r#"hx-post="/leanfin/sync"#));
    assert!(body.contains("sync-icon"));
}

#[tokio::test]
async fn accounts_page_shows_sync_button() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;
    app.seed_and_login(&myapps_leanfin::LeanFinApp).await;

    let response = app.server.get("/leanfin/accounts").await;
    let body = response.text();
    assert!(body.contains(r#"id="sync-container"#));
    assert!(body.contains(r#"hx-post="/leanfin/sync"#));
    assert!(body.contains("sync-icon"));
}

#[tokio::test]
async fn sync_endpoint_requires_auth() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;

    let response = app.server.post("/leanfin/sync").expect_failure().await;
    // Unauthenticated requests redirect to login
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn sync_with_no_accounts() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;
    app.login_as("user", "pass").await;

    let response = app.server.post("/leanfin/sync").await;
    let body = response.text();
    assert!(body.contains("No accounts to sync"));
    assert!(body.contains("sync-status-ok"));
}

#[tokio::test]
async fn sync_with_seeded_accounts_no_credentials() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;
    app.seed_and_login(&myapps_leanfin::LeanFinApp).await;

    // Seeded user has no Enable Banking credentials configured, so sync skips gracefully
    let response = app.server.post("/leanfin/sync").await;
    let body = response.text();
    assert!(body.contains("sync-status-ok"));
    assert!(body.contains("No accounts to sync"));
}

#[tokio::test]
async fn sync_response_includes_hx_trigger_header() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;
    app.login_as("user", "pass").await;

    let response = app.server.post("/leanfin/sync").await;
    let binding = response.header("HX-Trigger");
    let hx_trigger = binding.to_str().unwrap();
    assert_eq!(hx_trigger, "sync-done");
}

#[tokio::test]
async fn dashboard_txn_table_has_sync_done_trigger() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;
    app.seed_and_login(&myapps_leanfin::LeanFinApp).await;

    let response = app.server.get("/leanfin").await;
    let body = response.text();
    assert!(body.contains(r#"hx-trigger="load, sync-done from:body"#));
}

// Without a bank id, every such transaction used to be stored as "unknown",
// so UNIQUE(external_id, account_id) dropped all but the first.
#[test]
fn transactions_without_bank_ids_get_distinct_stable_ids() {
    use myapps_leanfin::services::enable_banking::{TransactionsResponse, external_ids};

    let coffee = serde_json::json!({
        "booking_date": "2026-12-01",
        "transaction_amount": {"currency": "EUR", "amount": "2.50"},
        "credit_debit_indicator": "DBIT",
        "remittance_information": ["Coffee"],
    });
    let mut tea = coffee.clone();
    tea["remittance_information"] = serde_json::json!(["Tea"]);
    let mut with_id = coffee.clone();
    with_id["transaction_id"] = serde_json::json!("bank-42");
    let response: TransactionsResponse = serde_json::from_value(serde_json::json!({
        "transactions": [coffee, coffee, tea, with_id],
    }))
    .unwrap();

    let ids = external_ids(&response.transactions);

    assert_eq!(ids[3], "bank-42");
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), 4, "ids collided: {ids:?}");
    assert_eq!(
        ids,
        external_ids(&response.transactions),
        "ids must be stable"
    );
    // Pinned, so a change to the hash (which would duplicate every stored
    // id-less transaction on the next sync) fails here first.
    assert_eq!(ids[0], "h:6fdbbc6e8850bfd6:0");
    assert_eq!(ids[1], "h:6fdbbc6e8850bfd6:1");
}

#[tokio::test]
async fn pruning_drops_only_api_payloads_past_retention() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_leanfin::LeanFinApp)]).await;
    for (endpoint, age) in [("old", "-200 days"), ("recent", "-10 days")] {
        sqlx::query(
            "INSERT INTO leanfin_api_payloads (method, endpoint, status_code, duration_ms, created_at)
             VALUES ('GET', ?, 200, 1, datetime('now', ?))",
        )
        .bind(endpoint)
        .bind(age)
        .execute(&app.pool)
        .await
        .unwrap();
    }

    let deleted = myapps_leanfin::services::sync::prune_api_payloads(&app.pool)
        .await
        .unwrap();

    let left: Vec<String> = sqlx::query_scalar("SELECT endpoint FROM leanfin_api_payloads")
        .fetch_all(&app.pool)
        .await
        .unwrap();
    assert_eq!(deleted, 1);
    assert_eq!(left, vec!["recent".to_string()]);
}

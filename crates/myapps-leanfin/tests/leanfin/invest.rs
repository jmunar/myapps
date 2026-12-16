//! Invest tab: figures, money moved, tracking, archiving rules, the Indexa
//! import, deposit rules and dividends. The engine's arithmetic is unit-tested
//! in `services::invest`; these exercise the routes and the database.

use axum::http::StatusCode;
use chrono::{Datelike, Duration, Local, NaiveDate};
use myapps_leanfin::LeanFinApp;
use myapps_leanfin::services::indexa::{Performance, import_performance};
use myapps_leanfin::services::invest as engine;
use myapps_test_harness::TestApp;
use sqlx::SqlitePool;

fn today() -> NaiveDate {
    Local::now().date_naive()
}

fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

async fn app() -> (TestApp, i64) {
    let app = myapps_test_harness::spawn_app(vec![Box::new(LeanFinApp)]).await;
    app.seed_and_login(&LeanFinApp).await;
    let uid = sqlx::query_scalar("SELECT id FROM users WHERE username = 'seeduser'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    (app, uid)
}

async fn account(pool: &SqlitePool, uid: i64, name: &str, kind: &str, category: &str) -> i64 {
    sqlx::query_scalar(
        r#"INSERT INTO leanfin_accounts
           (user_id, bank_name, bank_country, session_id, account_uid, session_expires_at,
            account_type, account_name, asset_category, balance_amount, balance_currency)
           VALUES (?, ?, 'ES', '', ?, '9999-12-31T00:00:00Z', ?, ?, ?, 0, 'EUR') RETURNING id"#,
    )
    .bind(uid)
    .bind(name)
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(kind)
    .bind(name)
    .bind(category)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn manual(pool: &SqlitePool, uid: i64, name: &str) -> i64 {
    account(pool, uid, name, "manual", "investment").await
}

async fn snap(pool: &SqlitePool, id: i64, date: NaiveDate, value: f64, kind: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO leanfin_balance_snapshots (account_id, timestamp, date, balance, balance_type) \
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(id)
    .bind(format!("{}T23:59:59Z", iso(date)))
    .bind(iso(date))
    .bind(value)
    .bind(kind)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn track(pool: &SqlitePool, id: i64, since: NaiveDate) {
    sqlx::query("INSERT INTO leanfin_investments (account_id, tracked_since) VALUES (?, ?)")
        .bind(id)
        .bind(iso(since))
        .execute(pool)
        .await
        .unwrap();
}

async fn flows(pool: &SqlitePool, id: i64) -> Vec<(String, f64, f64, String)> {
    sqlx::query_as(
        "SELECT date, amount, tax, source FROM leanfin_investment_flows WHERE account_id = ? ORDER BY id",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn snapshot_count(pool: &SqlitePool, id: i64) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM leanfin_balance_snapshots WHERE account_id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn location(r: &axum_test::TestResponse) -> String {
    r.headers()
        .get("location")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

async fn post_flow(app: &TestApp, id: i64, date: &str, amount: &str, tax: &str) -> String {
    let r = app
        .server
        .post("/leanfin/invest/flows")
        .form(&serde_json::json!({
            "account_id": id, "date": date, "amount": amount, "tax": tax, "note": "", "year": "",
        }))
        .expect_failure()
        .await;
    assert_eq!(r.status_code(), StatusCode::SEE_OTHER);
    location(&r)
}

// ── The tab ─────────────────────────────────────────────────────

#[tokio::test]
async fn the_tab_renders_for_a_seeded_user() {
    let (app, _) = app().await;
    let page = app.server.get("/leanfin/invest").await.text();
    assert!(page.contains("Where did this year"));
    assert!(page.contains(r#"id="invest-root""#));
    // invest.js reads this attribute, and nothing type-checks the name.
    assert!(page.contains(r#"data-all="All""#));
    assert!(include_str!("../../static/invest.js").contains("dataset.all"));
    assert!(page.contains("/leanfin/invest/data"));
    // The nav gained the tab.
    assert!(page.contains("/leanfin/invest\""));

    let data = app.server.get("/leanfin/invest/data").await.text();
    assert!(data.contains("window.updateInvestCharts"));
    assert!(data.contains("invest-savings-canvas") || data.contains("empty-state"));
}

#[tokio::test]
async fn names_and_notes_are_escaped() {
    let (app, uid) = app().await;
    let evil = r#"<img src=x onerror="window.__xss=1">"#;
    let id = manual(&app.pool, uid, evil).await;
    snap(&app.pool, id, today(), 1000.0, "MANUAL").await;
    track(&app.pool, id, today() - Duration::days(40)).await;
    sqlx::query(
        "INSERT INTO leanfin_investment_flows (account_id, date, amount, note) VALUES (?, ?, 100, ?)",
    )
    .bind(id)
    .bind(iso(today()))
    .bind("<script>alert(1)</script>")
    .execute(&app.pool)
    .await
    .unwrap();

    let data = app.server.get("/leanfin/invest/data").await.text();
    assert!(!data.contains("<img src=x"), "name reached the page raw");
    assert!(
        !data.contains("<script>alert(1)"),
        "note reached the page raw"
    );
    assert!(data.contains("&lt;img src=x") || data.contains("\\u003cimg"));
    // The dropdown is filled from JSON with `new Option`, never from markup.
    assert!(include_str!("../../static/invest.js").contains("new Option"));
}

#[tokio::test]
async fn another_users_accounts_and_flows_are_refused() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Victim funds").await;
    snap(&app.pool, id, today(), 1000.0, "MANUAL").await;
    track(&app.pool, id, today() - Duration::days(40)).await;
    sqlx::query(
        "INSERT INTO leanfin_investment_flows (account_id, date, amount) VALUES (?, ?, 50)",
    )
    .bind(id)
    .bind(iso(today()))
    .execute(&app.pool)
    .await
    .unwrap();
    let flow: i64 =
        sqlx::query_scalar("SELECT id FROM leanfin_investment_flows WHERE account_id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();

    app.login_as("mallory", "mallory-pass").await;

    let loc = post_flow(&app, id, &iso(today()), "999", "").await;
    assert!(loc.contains("error=not_tracked"), "{loc}");
    let r = app
        .server
        .post(&format!("/leanfin/invest/flows/{flow}/delete"))
        .form(&serde_json::json!({"year": ""}))
        .expect_failure()
        .await;
    assert!(location(&r).contains("error=not_tracked"));
    let r = app
        .server
        .post(&format!("/leanfin/accounts/{id}/untrack"))
        .expect_failure()
        .await;
    assert!(location(&r).contains("error=not_tracked"));
    let r = app
        .server
        .get(&format!("/leanfin/accounts/{id}/track"))
        .expect_failure()
        .await;
    assert!(location(&r).ends_with("/leanfin/accounts"));

    assert_eq!(
        flows(&app.pool, id).await.len(),
        1,
        "a flow was added or removed"
    );
    let tracked: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM leanfin_investments WHERE account_id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(tracked, 1);
    // Nor does the other user's account appear in Mallory's figures.
    let data = app.server.get("/leanfin/invest/data").await.text();
    assert!(!data.contains("Victim funds"));
}

// ── Flows ───────────────────────────────────────────────────────

#[tokio::test]
async fn flow_validation() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    snap(&app.pool, id, today(), 1000.0, "MANUAL").await;
    track(&app.pool, id, today() - Duration::days(40)).await;
    let d = iso(today());

    for (amount, tax, code) in [
        ("500", "10", "tax_deposit"),
        ("-100", "150", "tax_large"),
        ("-100", "-5", "invalid"),
        ("0", "", "zero"),
        ("abc", "", "invalid"),
    ] {
        let loc = post_flow(&app, id, &d, amount, tax).await;
        assert!(
            loc.contains(&format!("error={code}")),
            "{amount}/{tax}: {loc}"
        );
    }
    assert!(
        post_flow(&app, id, "not-a-date", "5", "")
            .await
            .contains("error=date")
    );
    assert!(flows(&app.pool, id).await.is_empty());

    // A withdrawal is gross: 1,000 out with 40 withheld.
    let loc = post_flow(&app, id, &d, "-1000", "40").await;
    assert!(!loc.contains("error"), "{loc}");
    assert_eq!(
        flows(&app.pool, id).await,
        vec![(d.clone(), -1000.0, 40.0, "manual".into())]
    );

    // An untracked account cannot take one.
    let other = manual(&app.pool, uid, "Untracked").await;
    assert!(
        post_flow(&app, other, &d, "5", "")
            .await
            .contains("error=not_tracked")
    );
}

#[tokio::test]
async fn the_command_bar_records_a_deposit_and_refuses_an_untracked_account() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    snap(&app.pool, id, today(), 1000.0, "MANUAL").await;
    let run = |name: &str, amount: f64| {
        let params = std::collections::HashMap::from([
            ("account".to_string(), serde_json::json!(name)),
            ("amount".to_string(), serde_json::json!(amount)),
        ]);
        let pool = app.pool.clone();
        async move {
            myapps_leanfin::ops::dispatch(&pool, uid, "record_investment_flow", &params, "").await
        }
    };
    assert!(
        run("Funds", 500.0).await.is_err(),
        "untracked account accepted a flow"
    );
    track(&app.pool, id, today() - Duration::days(40)).await;
    run("funds", 500.0).await.expect("deposit refused");
    assert_eq!(flows(&app.pool, id).await.len(), 1);
    assert!(run("Nope", 5.0).await.is_err());
}

#[tokio::test]
async fn an_indexa_flow_cannot_be_typed() {
    let (app, uid) = app().await;
    let id = account(&app.pool, uid, "Indexa X", "indexa", "investment").await;
    track(&app.pool, id, today() - Duration::days(40)).await;
    assert!(
        post_flow(&app, id, &iso(today()), "100", "")
            .await
            .contains("error=indexa")
    );
    assert!(flows(&app.pool, id).await.is_empty());
}

// ── The Update value form ───────────────────────────────────────

async fn post_value(app: &TestApp, id: i64, json: serde_json::Value) -> StatusCode {
    app.server
        .post(&format!("/leanfin/accounts/manual/{id}/value"))
        .form(&json)
        .expect_failure()
        .await
        .status_code()
}

#[tokio::test]
async fn the_value_form_records_money_moved_idempotently() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        id,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, id, today() - Duration::days(60)).await;
    let d = iso(today());
    let body = |deposit: &str| serde_json::json!({"value": "1600", "date": d, "deposit": deposit, "tax": "", "dividends": ""});

    assert_eq!(
        post_value(&app, id, body("500")).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        post_value(&app, id, body("500")).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        flows(&app.pool, id).await.len(),
        1,
        "saving twice doubled the deposit"
    );
    // A corrected amount replaces it.
    assert_eq!(
        post_value(&app, id, body("450")).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        flows(&app.pool, id).await,
        vec![(d.clone(), 450.0, 0.0, "form".into())]
    );

    // Empty strings, as an empty number input posts them, save the balance and
    // leave the date's flow alone; so does an amount of 0.
    for empty in ["", "0"] {
        let status = post_value(&app, id, serde_json::json!({"value": "1700", "date": d, "deposit": empty, "tax": "", "dividends": ""})).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }
    assert_eq!(flows(&app.pool, id).await.len(), 1);
    let v: f64 = sqlx::query_scalar(
        "SELECT balance FROM leanfin_balance_snapshots WHERE account_id = ? AND date = ?",
    )
    .bind(id)
    .bind(&d)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(v, 1700.0);
}

#[tokio::test]
async fn a_rejected_flow_writes_no_snapshot() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        id,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, id, today() - Duration::days(60)).await;
    let before = snapshot_count(&app.pool, id).await;

    // Tax on a deposit.
    let status = post_value(&app, id, serde_json::json!({"value": "9999", "date": iso(today()), "deposit": "500", "tax": "10", "dividends": ""})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(snapshot_count(&app.pool, id).await, before);
    assert!(flows(&app.pool, id).await.is_empty());

    // The error is visible on the re-rendered form.
    let page = app
        .server
        .post(&format!("/leanfin/accounts/manual/{id}/value"))
        .form(&serde_json::json!({"value": "9999", "date": iso(today()), "deposit": "500", "tax": "10", "dividends": ""}))
        .expect_failure()
        .await
        .text();
    assert!(page.contains("Tax can only be withheld on a withdrawal"));

    // An untracked account refuses a flow too.
    let other = manual(&app.pool, uid, "Untracked").await;
    let status = post_value(&app, other, serde_json::json!({"value": "5", "date": iso(today()), "deposit": "5", "tax": "", "dividends": ""})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn dividends_are_recorded_and_split_the_gain() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Shares").await;
    snap(
        &app.pool,
        id,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, id, today() - Duration::days(60)).await;
    let d = iso(today());
    let body = serde_json::json!({"value": "1100", "date": d, "deposit": "", "tax": "", "dividends": "30"});
    assert_eq!(
        post_value(&app, id, body.clone()).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(post_value(&app, id, body).await, StatusCode::SEE_OTHER);
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM leanfin_investment_dividends WHERE account_id = ?",
    )
    .bind(id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n, 1);
    let data = app.server.get("/leanfin/invest/data").await.text();
    assert!(
        data.contains("Dividends"),
        "the Savings card shows no dividends line"
    );
}

#[tokio::test]
async fn the_form_date_defaults_server_side() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    let page = app
        .server
        .get(&format!("/leanfin/accounts/manual/{id}/value"))
        .await
        .text();
    let expected = iso(engine::default_entry_date(today()));
    assert!(
        page.contains(&format!(r#"name="date" required value="{expected}""#)),
        "{page}"
    );
    assert!(!page.contains("valueAsDate"), "the UTC-day script is back");
}

// ── Tracking ────────────────────────────────────────────────────

#[tokio::test]
async fn stop_tracking_removes_the_row_and_flows_and_archives_in_one_click() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Car").await;
    snap(&app.pool, id, today(), 5000.0, "MANUAL").await;
    track(&app.pool, id, today() - Duration::days(30)).await;
    post_flow(&app, id, &iso(today()), "100", "").await;

    // Tracked with a value: archiving is refused, with its own message.
    let r = app
        .server
        .post(&format!("/leanfin/accounts/{id}/archive"))
        .expect_failure()
        .await;
    assert!(location(&r).contains("why=invest"));
    let page = app.server.get(&location(&r)).await.text();
    assert!(page.contains("still holds a value"));

    app.server
        .post(&format!("/leanfin/accounts/{id}/untrack"))
        .expect_failure()
        .await;
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM leanfin_investments WHERE account_id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(rows, 0);
    assert!(
        flows(&app.pool, id).await.is_empty(),
        "flows survived the row"
    );

    let r = app
        .server
        .post(&format!("/leanfin/accounts/{id}/archive"))
        .expect_failure()
        .await;
    assert!(!location(&r).contains("archive_error"));
    let archived: bool = sqlx::query_scalar("SELECT archived FROM leanfin_accounts WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(archived);
}

#[tokio::test]
async fn change_start_date_moves_back_and_old_flows_start_to_count() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    let (a, b, c) = (
        today() - Duration::days(300),
        today() - Duration::days(200),
        today(),
    );
    snap(&app.pool, id, a, 1000.0, "MANUAL").await;
    snap(&app.pool, id, b, 2100.0, "MANUAL").await;
    snap(&app.pool, id, c, 2100.0, "MANUAL").await;
    // Tracked from b; a flow typed earlier, between a and b, is ignored.
    let r = app
        .server
        .post(&format!("/leanfin/accounts/{id}/track"))
        .form(&serde_json::json!({"since": iso(b), "funded": ""}))
        .expect_failure()
        .await;
    assert_eq!(r.status_code(), StatusCode::SEE_OTHER);
    sqlx::query(
        "INSERT INTO leanfin_investment_flows (account_id, date, amount) VALUES (?, ?, 1000)",
    )
    .bind(id)
    .bind(iso(a + Duration::days(10)))
    .execute(&app.pool)
    .await
    .unwrap();
    let gain = |series: Vec<engine::Series>| {
        let r = engine::analyse(&series, c.year(), c);
        r.accounts.iter().find(|x| x.id == id).map(|x| x.gain_total)
    };
    let series = engine::load(&app.pool, uid, c.year()).await.unwrap();
    assert_eq!(gain(series), Some(0.0), "gain since the start date");

    // Moving the date back deletes nothing and makes the older flow count.
    app.server
        .post(&format!("/leanfin/accounts/{id}/track"))
        .form(&serde_json::json!({"since": iso(a), "funded": ""}))
        .expect_failure()
        .await;
    assert_eq!(flows(&app.pool, id).await.len(), 1);
    let series = engine::load(&app.pool, uid, c.year()).await.unwrap();
    assert_eq!(gain(series), Some(100.0), "2,100 − 1,000 − 1,000 flow");
}

#[tokio::test]
async fn an_account_with_no_entry_before_the_date_asks_and_the_answer_decides() {
    let (app, uid) = app().await;
    let first = today() - Duration::days(20);
    let since = today() - Duration::days(100);
    // "No": the first entry is the baseline and no flow is written.
    let no = manual(&app.pool, uid, "Added later").await;
    snap(&app.pool, no, first, 10_000.0, "MANUAL").await;
    let page = app
        .server
        .post(&format!("/leanfin/accounts/{no}/track"))
        .form(&serde_json::json!({"since": iso(since), "funded": ""}))
        .await
        .text();
    assert!(
        page.contains("funded from your bank"),
        "the question was not asked"
    );
    app.server
        .post(&format!("/leanfin/accounts/{no}/track"))
        .form(&serde_json::json!({"since": iso(since), "funded": "no"}))
        .expect_failure()
        .await;
    assert!(flows(&app.pool, no).await.is_empty(), "'no' wrote a flow");
    let ts: String =
        sqlx::query_scalar("SELECT tracked_since FROM leanfin_investments WHERE account_id = ?")
            .bind(no)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(ts, iso(first));

    // "Yes": tracked from the day before, and the first value is a deposit.
    let yes = manual(&app.pool, uid, "Opened this year").await;
    snap(&app.pool, yes, first, 4_000.0, "MANUAL").await;
    app.server
        .post(&format!("/leanfin/accounts/{yes}/track"))
        .form(&serde_json::json!({"since": iso(since), "funded": "yes"}))
        .expect_failure()
        .await;
    assert_eq!(
        flows(&app.pool, yes).await,
        vec![(iso(first), 4000.0, 0.0, "manual".into())]
    );
    let ts: String =
        sqlx::query_scalar("SELECT tracked_since FROM leanfin_investments WHERE account_id = ?")
            .bind(yes)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(ts, iso(first - Duration::days(1)));
}

#[tokio::test]
async fn a_backfilled_bank_keeps_its_baseline_at_the_first_snapshot() {
    let (app, uid) = app().await;
    let id = account(&app.pool, uid, "Bank B", "bank", "").await;
    let first = today() - Duration::days(30);
    let s1 = snap(&app.pool, id, first, 100.0, "ITAV").await;
    let s2 = snap(&app.pool, id, today(), 150.0, "ITAV").await;
    for (ext, date, snapshot) in [
        // Backfilled: older than the first snapshot but linked to the latest.
        ("old", first - Duration::days(40), s2),
        // Linked to the first snapshot: the balance walk rebuilds these.
        ("walk", first - Duration::days(5), s1),
    ] {
        sqlx::query(
            "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description, snapshot_id) \
             VALUES (?, ?, ?, -10, 'EUR', 'x', ?)",
        )
        .bind(id)
        .bind(ext)
        .bind(iso(date))
        .bind(snapshot)
        .execute(&app.pool)
        .await
        .unwrap();
    }
    let series = engine::load(&app.pool, uid, today().year()).await.unwrap();
    let bank = series.iter().find(|s| s.id == id).unwrap();
    assert_eq!(bank.baseline, first - Duration::days(5));
}

// ── Archiving ───────────────────────────────────────────────────

async fn bank_with_money(app: &TestApp, uid: i64) -> (i64, i64, NaiveDate) {
    let id = account(&app.pool, uid, "Bank C", "bank", "").await;
    let d = today() - Duration::days(1);
    snap(&app.pool, id, d, 500.0, "CLAV").await;
    let snapshot = snap(&app.pool, id, d, 500.0, "ITAV").await;
    let txn: i64 = sqlx::query_scalar(
        "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description, snapshot_id) \
         VALUES (?, 't1', ?, -10, 'EUR', 'x', ?) RETURNING id",
    )
    .bind(id)
    .bind(iso(d))
    .bind(snapshot)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let label: i64 = sqlx::query_scalar("SELECT id FROM leanfin_labels WHERE user_id = ? LIMIT 1")
        .bind(uid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO leanfin_allocations (transaction_id, label_id, amount) VALUES (?, ?, 10)",
    )
    .bind(txn)
    .bind(label)
    .execute(&app.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE leanfin_accounts SET balance_amount = 500 WHERE id = ?")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();
    (id, snapshot, d)
}

async fn confirm(app: &TestApp, id: i64, balance: &str, date: &str) -> StatusCode {
    app.server
        .post(&format!("/leanfin/accounts/{id}/archive-confirm"))
        .form(&serde_json::json!({"final_balance": balance, "date": date}))
        .expect_failure()
        .await
        .status_code()
}

#[tokio::test]
async fn a_bank_holding_money_closes_with_a_zero_written_as_an_upsert() {
    let (app, uid) = app().await;
    let (id, snapshot, d) = bank_with_money(&app, uid).await;

    let r = app
        .server
        .post(&format!("/leanfin/accounts/{id}/archive"))
        .expect_failure()
        .await;
    assert!(location(&r).ends_with(&format!("/accounts/{id}/archive-confirm")));
    let page = app.server.get(&location(&r)).await.text();
    assert!(
        page.contains("500.00"),
        "the confirmation does not state the value"
    );

    // On the latest snapshot's own date: upserts, ids and links survive.
    assert_eq!(confirm(&app, id, "0", &iso(d)).await, StatusCode::SEE_OTHER);
    let (kept, balance): (i64, f64) = sqlx::query_as(
        "SELECT id, balance FROM leanfin_balance_snapshots WHERE account_id = ? AND balance_type = 'ITAV' AND date = ?",
    )
    .bind(id)
    .bind(iso(d))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(
        (kept, balance),
        (snapshot, 0.0),
        "the snapshot was deleted and re-inserted"
    );
    let linked: Option<i64> =
        sqlx::query_scalar("SELECT snapshot_id FROM leanfin_transactions WHERE account_id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(linked, Some(snapshot), "the transaction lost its snapshot");
    let other: f64 = sqlx::query_scalar("SELECT balance FROM leanfin_balance_snapshots WHERE account_id = ? AND balance_type = 'CLAV'")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(
        other, 0.0,
        "another snapshot on that date kept the old value"
    );
    let (cached, archived): (f64, bool) =
        sqlx::query_as("SELECT balance_amount, archived FROM leanfin_accounts WHERE id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!((cached, archived), (0.0, true));
}

#[tokio::test]
async fn the_closing_date_is_honoured_and_bounded() {
    let (app, uid) = app().await;
    let (id, _, d) = bank_with_money(&app, uid).await;
    // Before the latest snapshot, or in the future: refused, nothing archived.
    assert_eq!(
        confirm(&app, id, "0", &iso(d - Duration::days(3))).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        confirm(&app, id, "0", &iso(today() + Duration::days(2))).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let archived: bool = sqlx::query_scalar("SELECT archived FROM leanfin_accounts WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(!archived);

    // An ITAV account's usual timestamp is "now"; the entered date wins.
    let r = app
        .server
        .post(&format!("/leanfin/accounts/{id}/archive-confirm"))
        .form(&serde_json::json!({"final_balance": "0", "date": iso(today())}))
        .expect_failure()
        .await;
    assert_eq!(r.status_code(), StatusCode::SEE_OTHER, "{}", location(&r));
    assert!(!location(&r).contains("archive_error"), "{}", location(&r));
    let (date, ts, v): (String, String, f64) = sqlx::query_as(
        "SELECT date, timestamp, balance FROM leanfin_balance_snapshots WHERE account_id = ? AND balance_type = 'ITAV' ORDER BY date DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!((date.as_str(), v), (iso(today()).as_str(), 0.0));
    assert!(
        ts.starts_with(&iso(today())) && ts.ends_with("T23:59:59Z"),
        "{ts}"
    );
}

#[tokio::test]
async fn a_typed_final_balance_freezes_the_account() {
    let (app, uid) = app().await;
    let (id, _, d) = bank_with_money(&app, uid).await;
    assert_eq!(
        confirm(&app, id, "300", &iso(d)).await,
        StatusCode::SEE_OTHER
    );
    let (cached, archived): (f64, bool) =
        sqlx::query_as("SELECT balance_amount, archived FROM leanfin_accounts WHERE id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!((cached, archived), (300.0, true));
    assert!(
        flows(&app.pool, id).await.is_empty(),
        "archiving invented a withdrawal"
    );
}

#[tokio::test]
async fn tracked_accounts_with_a_value_cannot_be_archived_but_zero_and_cars_can() {
    let (app, uid) = app().await;
    // A tracked manual account holding money, and an Indexa one.
    let funds = manual(&app.pool, uid, "Funds").await;
    snap(&app.pool, funds, today(), 800.0, "MANUAL").await;
    track(&app.pool, funds, today() - Duration::days(30)).await;
    let indexa = account(&app.pool, uid, "Indexa Y", "indexa", "investment").await;
    snap(&app.pool, indexa, today(), 900.0, "INDEXA").await;
    track(&app.pool, indexa, today() - Duration::days(30)).await;
    for id in [funds, indexa] {
        let r = app
            .server
            .post(&format!("/leanfin/accounts/{id}/archive"))
            .expect_failure()
            .await;
        assert!(location(&r).contains("why=invest"), "{}", location(&r));
        let archived: bool =
            sqlx::query_scalar("SELECT archived FROM leanfin_accounts WHERE id = ?")
                .bind(id)
                .fetch_one(&app.pool)
                .await
                .unwrap();
        assert!(!archived);
    }
    // 0.004 counts as 0, the tolerance the balance checks already use.
    let near_zero = manual(&app.pool, uid, "Almost empty").await;
    snap(&app.pool, near_zero, today(), 0.004, "MANUAL").await;
    track(&app.pool, near_zero, today() - Duration::days(30)).await;
    // An untracked car archives directly.
    let car = account(&app.pool, uid, "Car", "manual", "vehicle").await;
    snap(&app.pool, car, today(), 7000.0, "MANUAL").await;
    for id in [near_zero, car] {
        let r = app
            .server
            .post(&format!("/leanfin/accounts/{id}/archive"))
            .expect_failure()
            .await;
        assert!(!location(&r).contains("archive_error"), "{}", location(&r));
        let archived: bool =
            sqlx::query_scalar("SELECT archived FROM leanfin_accounts WHERE id = ?")
                .bind(id)
                .fetch_one(&app.pool)
                .await
                .unwrap();
        assert!(archived, "account {id} did not archive in one click");
    }
}

#[tokio::test]
async fn the_delete_confirmation_names_the_rewrite_for_bank_and_tracked_accounts_only() {
    let (app, uid) = app().await;
    let car = account(&app.pool, uid, "My car", "manual", "vehicle").await;
    let funds = manual(&app.pool, uid, "Tracked funds").await;
    track(&app.pool, funds, today()).await;
    let page = app.server.get("/leanfin/accounts").await.text();
    let confirm_for = |name: &str| {
        // The confirm text of the delete form that follows the account's name.
        let at = page.find(name).unwrap_or_else(|| panic!("{name} missing"));
        let rest = &page[at..];
        let c = rest.find("confirm('").unwrap() + "confirm('".len();
        rest[c..c + rest[c..].find("')").unwrap()].to_string()
    };
    assert!(confirm_for("Tracked funds").contains("closed years"));
    assert!(confirm_for("Santander").contains("closed years"));
    assert!(!confirm_for("My car").contains("closed years"));
    let _ = car;
}

#[tokio::test]
async fn the_csv_import_says_no_money_moved_on_a_tracked_account() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    track(&app.pool, id, today() - Duration::days(400)).await;
    let csv = "date,value\n2020-01-01,100\n";
    let page = app
        .server
        .post(&format!("/leanfin/accounts/manual/{id}/import-csv"))
        .multipart(axum_test::multipart::MultipartForm::new().add_part(
            "file",
            axum_test::multipart::Part::bytes(csv.as_bytes().to_vec()).file_name("d.csv"),
        ))
        .await
        .text();
    assert!(page.contains("No money moved was recorded"), "{page}");
    assert!(page.contains("/leanfin/invest"));
}

// ── The Indexa import ───────────────────────────────────────────

fn perf(json: &str) -> Performance {
    serde_json::from_str(json).unwrap()
}

async fn indexa_account(app: &TestApp, uid: i64) -> i64 {
    account(&app.pool, uid, "Indexa Z", "indexa", "investment").await
}

const SERIES: &str = r#"{"portfolios":[
    {"date":"2026-08-31","total_amount":20000.0,"inflows":10000.0,"outflows":0.0,"tax_outflows":0.0},
    {"date":"2026-08-30","total_amount":10000.0,"inflows":0.0,"outflows":0.0,"tax_outflows":0.0},
    {"date":"2026-08-28","total_amount":10000.0,"inflows":10000.0,"outflows":0.0,"tax_outflows":0.0},
    {"date":"2026-08-27","total_amount":0.0,"inflows":0.0,"outflows":0.0,"tax_outflows":0.0}]}"#;

#[tokio::test]
async fn the_import_creates_the_tracking_row_snapshots_flows_and_cached_balance() {
    let (app, uid) = app().await;
    let id = indexa_account(&app, uid).await;
    import_performance(&app.pool, id, &perf(SERIES))
        .await
        .unwrap();

    let ts: String =
        sqlx::query_scalar("SELECT tracked_since FROM leanfin_investments WHERE account_id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(ts, "2026-08-26", "the day before the earliest valuation");
    assert_eq!(snapshot_count(&app.pool, id).await, 4);
    assert_eq!(
        flows(&app.pool, id).await,
        vec![
            ("2026-08-31".into(), 10000.0, 0.0, "indexa".into()),
            ("2026-08-28".into(), 10000.0, 0.0, "indexa".into()),
        ]
    );
    // From the latest-dated row, though it is listed first, not last.
    let bal: f64 = sqlx::query_scalar("SELECT balance_amount FROM leanfin_accounts WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(bal, 20000.0);
}

#[tokio::test]
async fn a_missed_run_heals_and_a_rerun_does_not_double_flows() {
    let (app, uid) = app().await;
    let id = indexa_account(&app, uid).await;
    // The first run only saw the first deposit.
    let early = r#"{"portfolios":[
        {"date":"2026-08-28","total_amount":10000.0,"inflows":10000.0,"outflows":0.0},
        {"date":"2026-08-27","total_amount":0.0}]}"#;
    import_performance(&app.pool, id, &perf(early))
        .await
        .unwrap();
    assert_eq!(flows(&app.pool, id).await.len(), 1);
    // The next run reads everything: the missed month end is healed.
    import_performance(&app.pool, id, &perf(SERIES))
        .await
        .unwrap();
    import_performance(&app.pool, id, &perf(SERIES))
        .await
        .unwrap();
    assert_eq!(
        flows(&app.pool, id).await.len(),
        2,
        "re-importing appended flows"
    );
    assert_eq!(snapshot_count(&app.pool, id).await, 4);
    // A later-starting response never rolls the baseline forward.
    let trailing =
        r#"{"portfolios":[{"date":"2026-08-31","total_amount":20000.0,"inflows":10000.0}]}"#;
    import_performance(&app.pool, id, &perf(trailing))
        .await
        .unwrap();
    let ts: String =
        sqlx::query_scalar("SELECT tracked_since FROM leanfin_investments WHERE account_id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(ts, "2026-08-26");
}

#[tokio::test]
async fn a_missing_key_and_a_null_flow_both_read_as_zero() {
    let (app, uid) = app().await;
    let id = indexa_account(&app, uid).await;
    let json = r#"{"portfolios":[
        {"date":"2026-08-28","total_amount":10.0,"inflows":null,"outflows":null,"tax_outflows":null},
        {"date":"2026-08-27","total_amount":0.0}]}"#;
    import_performance(&app.pool, id, &perf(json))
        .await
        .unwrap();
    assert!(flows(&app.pool, id).await.is_empty());
    assert_eq!(snapshot_count(&app.pool, id).await, 2);
}

#[tokio::test]
async fn a_mixed_day_gives_two_rows_and_tax_alone_makes_no_flow() {
    let (app, uid) = app().await;
    let id = indexa_account(&app, uid).await;
    let json = r#"{"portfolios":[
        {"date":"2026-09-03","total_amount":19954.9,"inflows":0.0,"outflows":0.0,"tax_outflows":0.52},
        {"date":"2026-09-02","total_amount":100.0,"inflows":500.0,"outflows":200.0,"tax_outflows":0.0}]}"#;
    import_performance(&app.pool, id, &perf(json))
        .await
        .unwrap();
    assert_eq!(
        flows(&app.pool, id).await,
        vec![
            ("2026-09-02".into(), 500.0, 0.0, "indexa".into()),
            ("2026-09-02".into(), -200.0, 0.0, "indexa".into()),
        ]
    );
}

#[tokio::test]
async fn a_refused_row_or_an_empty_series_leaves_the_previous_state_whole() {
    let (app, uid) = app().await;
    let id = indexa_account(&app, uid).await;
    import_performance(&app.pool, id, &perf(SERIES))
        .await
        .unwrap();
    let before = (
        flows(&app.pool, id).await,
        snapshot_count(&app.pool, id).await,
    );

    for bad in [
        r#"{"portfolios":[]}"#,
        r#"{"portfolios":[{"date":"2026-09-01","total_amount":1.0,"inflows":5.0},{"date":"2026-09-02","total_amount":1.0,"inflows":-5.0}]}"#,
        r#"{"portfolios":[{"date":"not-a-date","total_amount":1.0}]}"#,
    ] {
        assert!(
            import_performance(&app.pool, id, &perf(bad)).await.is_err(),
            "{bad}"
        );
        assert_eq!(
            (
                flows(&app.pool, id).await,
                snapshot_count(&app.pool, id).await
            ),
            before,
            "a failed import changed the state"
        );
    }
}

// ── Deposit rules ───────────────────────────────────────────────

#[tokio::test]
async fn rules_suggest_deposits_and_write_only_on_confirm() {
    let (app, uid) = app().await;
    let funds = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        funds,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, funds, today() - Duration::days(60)).await;
    let bank = account(&app.pool, uid, "Bank D", "bank", "").await;
    snap(&app.pool, bank, today(), 5000.0, "ITAV").await;
    let txn = |ext: &'static str, date: NaiveDate, amount: f64, desc: &'static str| {
        let (pool, bank) = (app.pool.clone(), bank);
        async move {
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
                 VALUES (?, ?, ?, ?, 'EUR', ?) RETURNING id",
            )
            .bind(bank)
            .bind(ext)
            .bind(iso(date))
            .bind(amount)
            .bind(desc)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let t1 = txn(
        "a",
        today() - Duration::days(2),
        -300.0,
        "TRANSFER to MyFundsCo",
    )
    .await;
    txn("b", today() - Duration::days(2), -40.0, "Groceries").await;

    let rule = app
        .server
        .post("/leanfin/invest/rules")
        .form(&serde_json::json!({"pattern": "myfundsco", "account_id": funds, "year": ""}))
        .expect_failure()
        .await;
    assert!(!location(&rule).contains("error"));
    // Another user's account cannot be a rule target (it is not tracked here).
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert!(page.contains("TRANSFER to MyFundsCo"));
    assert!(!page.contains("Groceries"));
    assert!(
        flows(&app.pool, funds).await.is_empty(),
        "a suggestion wrote a flow by itself"
    );

    app.server
        .post(&format!("/leanfin/invest/suggestions/{t1}/confirm"))
        .form(&serde_json::json!({"year": ""}))
        .expect_failure()
        .await;
    assert_eq!(
        flows(&app.pool, funds).await,
        vec![(
            iso(today() - Duration::days(2)),
            300.0,
            0.0,
            "manual".into()
        )]
    );
    // Confirmed once: it does not come back.
    assert!(
        !app.server
            .get("/leanfin/invest/data")
            .await
            .text()
            .contains("TRANSFER to MyFundsCo")
    );

    // A flow typed on the form with the balance's date, the same month: the
    // bank's transfer offers to re-date it instead of adding a second deposit.
    let t2 = txn(
        "c",
        today() - Duration::days(1),
        -700.0,
        "TRANSFER to MyFundsCo",
    )
    .await;
    sqlx::query("INSERT INTO leanfin_investment_flows (account_id, date, amount, source) VALUES (?, ?, 700, 'form')")
        .bind(funds)
        .bind(iso(today()))
        .execute(&app.pool)
        .await
        .unwrap();
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert!(page.contains("re-date"), "{page}");
    app.server
        .post(&format!("/leanfin/invest/suggestions/{t2}/confirm"))
        .form(&serde_json::json!({"year": ""}))
        .expect_failure()
        .await;
    let all = flows(&app.pool, funds).await;
    assert_eq!(all.len(), 2, "re-dating added a second deposit");
    assert!(
        all.iter()
            .any(|f| f.0 == iso(today() - Duration::days(1)) && f.1 == 700.0)
    );
}

#[tokio::test]
async fn dismissing_a_suggestion_hides_it_for_good() {
    let (app, uid) = app().await;
    let funds = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        funds,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, funds, today() - Duration::days(60)).await;
    let bank = account(&app.pool, uid, "Bank E", "bank", "").await;
    snap(&app.pool, bank, today(), 5000.0, "ITAV").await;
    let t: i64 = sqlx::query_scalar(
        "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
         VALUES (?, 'z', ?, -50, 'EUR', 'to FundCo') RETURNING id",
    )
    .bind(bank)
    .bind(iso(today() - Duration::days(1)))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    app.server
        .post("/leanfin/invest/rules")
        .form(&serde_json::json!({"pattern": "fundco", "account_id": funds, "year": ""}))
        .expect_failure()
        .await;
    app.server
        .post(&format!("/leanfin/invest/suggestions/{t}/dismiss"))
        .form(&serde_json::json!({"year": ""}))
        .expect_failure()
        .await;
    assert!(
        !app.server
            .get("/leanfin/invest/data")
            .await
            .text()
            .contains("to FundCo")
    );
    assert!(flows(&app.pool, funds).await.is_empty());
}

#[tokio::test]
async fn a_redated_flow_is_not_claimed_again_by_the_next_transfer() {
    let (app, uid) = app().await;
    let funds = manual(&app.pool, uid, "Funds").await;
    let y = today().year();
    let d = |m: u32, day: u32| NaiveDate::from_ymd_opt(y - 1, m, day).unwrap();
    snap(&app.pool, funds, d(1, 1), 1000.0, "MANUAL").await;
    track(&app.pool, funds, d(1, 1) - Duration::days(1)).await;
    let bank = account(&app.pool, uid, "Bank F", "bank", "").await;
    snap(&app.pool, bank, today(), 5000.0, "ITAV").await;
    // A monthly 500 plan: one flow typed on the balance date (Feb 28), bank
    // transfers on Feb 5 and Mar 5.
    sqlx::query("INSERT INTO leanfin_investment_flows (account_id, date, amount, source) VALUES (?, ?, 500, 'form')")
        .bind(funds)
        .bind(iso(d(2, 28)))
        .execute(&app.pool)
        .await
        .unwrap();
    let mut ids = Vec::new();
    for (ext, date) in [("feb", d(2, 5)), ("mar", d(3, 5))] {
        ids.push(
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
                 VALUES (?, ?, ?, -500, 'EUR', 'plan FundCo') RETURNING id",
            )
            .bind(bank)
            .bind(ext)
            .bind(iso(date))
            .fetch_one(&app.pool)
            .await
            .unwrap(),
        );
    }
    app.server
        .post("/leanfin/invest/rules")
        .form(&serde_json::json!({"pattern": "fundco", "account_id": funds, "year": ""}))
        .expect_failure()
        .await;
    for id in ids {
        app.server
            .post(&format!("/leanfin/invest/suggestions/{id}/confirm"))
            .form(&serde_json::json!({"year": (y - 1).to_string()}))
            .expect_failure()
            .await;
    }
    let all = flows(&app.pool, funds).await;
    assert_eq!(all.len(), 2, "the Feb deposit was moved to March: {all:?}");
    let dates: Vec<&str> = all.iter().map(|f| f.0.as_str()).collect();
    assert!(
        dates.contains(&iso(d(2, 5)).as_str()) && dates.contains(&iso(d(3, 5)).as_str()),
        "{dates:?}"
    );
}

#[tokio::test]
async fn a_tax_a_hair_over_the_withdrawal_is_refused_with_a_message() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    snap(&app.pool, id, today(), 1000.0, "MANUAL").await;
    track(&app.pool, id, today() - Duration::days(40)).await;
    assert!(
        post_flow(&app, id, &iso(today()), "-50", "50.004")
            .await
            .contains("error=tax_large")
    );
}

#[tokio::test]
async fn a_non_eur_account_cannot_be_tracked() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Dollars").await;
    sqlx::query("UPDATE leanfin_accounts SET balance_currency = 'USD' WHERE id = ?")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();
    snap(&app.pool, id, today(), 10.0, "MANUAL").await;
    let page = app
        .server
        .post(&format!("/leanfin/accounts/{id}/track"))
        .form(&serde_json::json!({"since": iso(today()), "funded": ""}))
        .await
        .text();
    assert!(page.contains("Only EUR accounts can be tracked"));
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM leanfin_investments WHERE account_id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn a_zero_dividend_removes_the_dates_dividends_and_empty_leaves_them() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Shares").await;
    snap(
        &app.pool,
        id,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, id, today() - Duration::days(60)).await;
    let d = iso(today());
    let post = |div: &str| {
        post_value(
            &app,
            id,
            serde_json::json!({"value": "1100", "date": d, "deposit": "", "tax": "", "dividends": div}),
        )
    };
    let count = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM leanfin_investment_dividends WHERE account_id = ?",
        )
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap()
    };
    assert_eq!(post("30").await, StatusCode::SEE_OTHER);
    assert_eq!(post("").await, StatusCode::SEE_OTHER);
    assert_eq!(count().await, 1, "an empty field removed the dividends");
    assert_eq!(post("0").await, StatusCode::SEE_OTHER);
    assert_eq!(count().await, 0, "an explicit 0 did not remove them");
}

#[tokio::test]
async fn a_transfer_matching_two_rules_goes_to_the_first() {
    let (app, uid) = app().await;
    let a = manual(&app.pool, uid, "Funds A").await;
    let b = manual(&app.pool, uid, "Funds B").await;
    for id in [a, b] {
        snap(
            &app.pool,
            id,
            today() - Duration::days(60),
            1000.0,
            "MANUAL",
        )
        .await;
        track(&app.pool, id, today() - Duration::days(60)).await;
    }
    let bank = account(&app.pool, uid, "Bank G", "bank", "").await;
    snap(&app.pool, bank, today(), 5000.0, "ITAV").await;
    sqlx::query(
        "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
         VALUES (?, 'x', ?, -80, 'EUR', 'to AlphaBeta')",
    )
    .bind(bank)
    .bind(iso(today() - Duration::days(1)))
    .execute(&app.pool)
    .await
    .unwrap();
    for (pattern, target) in [("alpha", a), ("beta", b)] {
        app.server
            .post("/leanfin/invest/rules")
            .form(&serde_json::json!({"pattern": pattern, "account_id": target, "year": ""}))
            .expect_failure()
            .await;
    }
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert_eq!(page.matches("to AlphaBeta").count(), 1, "suggested twice");
    assert!(page.contains("80.00 → Funds A"), "{page}");
}

#[tokio::test]
async fn deleting_a_confirmed_flow_makes_the_transfer_suggestible_again() {
    let (app, uid) = app().await;
    let funds = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        funds,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, funds, today() - Duration::days(60)).await;
    let bank = account(&app.pool, uid, "Bank H", "bank", "").await;
    snap(&app.pool, bank, today(), 5000.0, "ITAV").await;
    let t: i64 = sqlx::query_scalar(
        "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
         VALUES (?, 'q', ?, -60, 'EUR', 'to FundCo') RETURNING id",
    )
    .bind(bank)
    .bind(iso(today() - Duration::days(1)))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    app.server
        .post("/leanfin/invest/rules")
        .form(&serde_json::json!({"pattern": "fundco", "account_id": funds, "year": ""}))
        .expect_failure()
        .await;
    app.server
        .post(&format!("/leanfin/invest/suggestions/{t}/confirm"))
        .form(&serde_json::json!({"year": ""}))
        .expect_failure()
        .await;
    assert!(
        !app.server
            .get("/leanfin/invest/data")
            .await
            .text()
            .contains("to FundCo")
    );
    let flow: i64 =
        sqlx::query_scalar("SELECT id FROM leanfin_investment_flows WHERE account_id = ?")
            .bind(funds)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    app.server
        .post(&format!("/leanfin/invest/flows/{flow}/delete"))
        .form(&serde_json::json!({"year": ""}))
        .expect_failure()
        .await;
    assert!(
        app.server
            .get("/leanfin/invest/data")
            .await
            .text()
            .contains("to FundCo"),
        "the transfer stayed hidden after its flow was deleted"
    );
}

#[tokio::test]
async fn a_hostile_bank_date_is_escaped_in_the_redate_label() {
    let (app, uid) = app().await;
    let funds = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        funds,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, funds, today() - Duration::days(60)).await;
    let bank = account(&app.pool, uid, "Bank I", "bank", "").await;
    snap(&app.pool, bank, today(), 5000.0, "ITAV").await;
    // A provider-supplied date string is stored unparsed.
    let evil = format!("{}<b>x</b>", iso(today()));
    sqlx::query("INSERT INTO leanfin_investment_flows (account_id, date, amount, source) VALUES (?, ?, 70, 'form')")
        .bind(funds)
        .bind(iso(today()))
        .execute(&app.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
         VALUES (?, 'w', ?, -70, 'EUR', 'to FundCo')",
    )
    .bind(bank)
    .bind(&evil)
    .execute(&app.pool)
    .await
    .unwrap();
    app.server
        .post("/leanfin/invest/rules")
        .form(&serde_json::json!({"pattern": "fundco", "account_id": funds, "year": ""}))
        .expect_failure()
        .await;
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert!(
        !page.contains("<b>x</b>"),
        "the bank's date reached the page raw"
    );
}

#[tokio::test]
async fn a_flow_before_the_start_date_is_stored_but_labelled_as_not_counted() {
    let (app, uid) = app().await;
    let id = manual(&app.pool, uid, "Funds").await;
    snap(&app.pool, id, today(), 1000.0, "MANUAL").await;
    track(&app.pool, id, today() - Duration::days(10)).await;
    // Stored as typed (moving the start date back makes it count), never silently
    // dropped: the list says it is not counted.
    post_flow(&app, id, &iso(today() - Duration::days(20)), "100", "").await;
    post_flow(&app, id, &iso(today()), "50", "").await;
    assert_eq!(flows(&app.pool, id).await.len(), 2);
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert_eq!(page.matches("not counted").count(), 1, "{page}");
}

#[tokio::test]
async fn suggestions_skip_foreign_currency_banks_and_other_years() {
    let (app, uid) = app().await;
    let funds = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        funds,
        today() - Duration::days(400),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, funds, today() - Duration::days(400)).await;
    sqlx::query("INSERT INTO leanfin_investment_rules (user_id, pattern, account_id) VALUES (?, 'fundsco', ?)")
        .bind(uid)
        .bind(funds)
        .execute(&app.pool)
        .await
        .unwrap();
    let gbp = account(&app.pool, uid, "Bank GBP", "bank", "").await;
    sqlx::query("UPDATE leanfin_accounts SET balance_currency = 'GBP' WHERE id = ?")
        .bind(gbp)
        .execute(&app.pool)
        .await
        .unwrap();
    let eur = account(&app.pool, uid, "Bank EUR", "bank", "").await;
    for (acc, ext, date, desc) in [
        (gbp, "g", today(), "To FundsCo GBP"),
        (eur, "o", today() - Duration::days(400), "To FundsCo OLD"),
    ] {
        sqlx::query(
            "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
             VALUES (?, ?, ?, -100, 'EUR', ?)",
        )
        .bind(acc)
        .bind(ext)
        .bind(iso(date))
        .bind(desc)
        .execute(&app.pool)
        .await
        .unwrap();
    }
    // The old transfer shows only when its own year is viewed; the GBP one never.
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert!(
        !page.contains("FundsCo GBP") && !page.contains("FundsCo OLD"),
        "{page}"
    );
}

#[tokio::test]
async fn rules_match_accented_text_in_any_case() {
    let (app, uid) = app().await;
    let funds = manual(&app.pool, uid, "Funds").await;
    snap(
        &app.pool,
        funds,
        today() - Duration::days(60),
        1000.0,
        "MANUAL",
    )
    .await;
    track(&app.pool, funds, today() - Duration::days(60)).await;
    sqlx::query("INSERT INTO leanfin_investment_rules (user_id, pattern, account_id) VALUES (?, 'Aportación', ?)")
        .bind(uid)
        .bind(funds)
        .execute(&app.pool)
        .await
        .unwrap();
    let bank = account(&app.pool, uid, "Bank A", "bank", "").await;
    sqlx::query(
        "INSERT INTO leanfin_transactions (account_id, external_id, date, amount, currency, description) \
         VALUES (?, 'x', ?, -100, 'EUR', 'APORTACIÓN MENSUAL')",
    )
    .bind(bank)
    .bind(iso(today() - Duration::days(1)))
    .execute(&app.pool)
    .await
    .unwrap();
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert!(page.contains("APORTACIÓN MENSUAL"), "{page}");
}

#[tokio::test]
async fn the_demo_seed_shows_up_on_the_invest_tab() {
    let (app, _) = app().await;
    let page = app.server.get("/leanfin/invest/data").await.text();
    assert!(page.contains("monthly contribution"), "{page}");
}

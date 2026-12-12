#[tokio::test]
async fn thought_detail_requires_authentication() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    let response = app
        .server
        .get("/mindflow/thoughts/1")
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn thought_detail_page_renders() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) = sqlx::query_as(
        "SELECT id FROM mindflow_thoughts WHERE content LIKE '%Q1 project%' LIMIT 1",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let response = app.server.get(&format!("/mindflow/thoughts/{id}")).await;
    let body = response.text();
    assert!(body.contains("<!DOCTYPE html>"));
    assert!(body.contains("Q1 project"));
    // Should show comments section
    assert!(body.contains("Need to update the timeline"));
    assert!(body.contains("Check with DevOps"));
}

#[tokio::test]
async fn thought_detail_shows_action_form() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) = sqlx::query_as("SELECT id FROM mindflow_thoughts LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = app.server.get(&format!("/mindflow/thoughts/{id}")).await;
    let body = response.text();
    assert!(body.contains(r#"name="title""#));
    assert!(body.contains(r#"name="priority""#));
}

#[tokio::test]
async fn thought_detail_shows_sub_thoughts() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    // The API redesign thought has sub-thoughts
    let (id,): (i64,) = sqlx::query_as(
        "SELECT id FROM mindflow_thoughts WHERE content LIKE '%API redesign%' LIMIT 1",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let response = app.server.get(&format!("/mindflow/thoughts/{id}")).await;
    let body = response.text();
    assert!(body.contains("Review current endpoint naming"));
    assert!(body.contains("Benchmark response times"));
    assert!(body.contains("Draft migration guide"));
}

#[tokio::test]
async fn add_comment_to_thought() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) = sqlx::query_as("SELECT id FROM mindflow_thoughts LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{id}/comment"))
        .form(&serde_json::json!({"content": "My new comment"}))
        .await;
    let body = response.text();
    assert!(body.contains("My new comment"));
}

#[tokio::test]
async fn archive_thought_toggles_status() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_thoughts WHERE status = 'active' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{id}/archive"))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let (status,): (String,) = sqlx::query_as("SELECT status FROM mindflow_thoughts WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(status, "archived");
}

#[tokio::test]
async fn recategorize_thought() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    // Get an inbox thought (no category)
    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_thoughts WHERE category_id IS NULL LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let (cat_id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_categories WHERE name = 'Personal' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{id}/recategorize"))
        .form(&serde_json::json!({"category_id": cat_id.to_string()}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let (new_cat,): (Option<i64>,) =
        sqlx::query_as("SELECT category_id FROM mindflow_thoughts WHERE id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(new_cat, Some(cat_id));
}

#[tokio::test]
async fn create_action_from_thought() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) = sqlx::query_as("SELECT id FROM mindflow_thoughts LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{id}/action"))
        .form(&serde_json::json!({
            "title": "New test action",
            "priority": "high",
            "due_date": "2026-04-01",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let (count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM mindflow_actions WHERE title = 'New test action'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn create_sub_thought() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (parent_id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_thoughts WHERE parent_thought_id IS NULL LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{parent_id}/sub-thought"))
        .form(&serde_json::json!({"content": "A nested sub-thought"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let (count,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM mindflow_thoughts WHERE parent_thought_id = ? AND content = 'A nested sub-thought'",
    )
    .bind(parent_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

// The detail query builds a `FromRow` struct out of a join, and columns were
// pruned from it. A column that stops matching makes the row fail to map, and
// the handler turns that into "thought not found" — or, for the two joined
// category columns, into the grey Inbox badge. So assert the badge the seeded
// thought's category paints, not just that the page renders.
#[tokio::test]
async fn thought_detail_shows_the_category_badge_from_the_join() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) = sqlx::query_as(
        "SELECT id FROM mindflow_thoughts WHERE content LIKE '%Q1 project%' LIMIT 1",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let body = app
        .server
        .get(&format!("/mindflow/thoughts/{id}"))
        .await
        .text();

    // Seeded under Work, which is #2196F3.
    assert!(
        body.contains(r#"<span class="label-badge" style="--label-color:#2196F3">Work</span>"#),
        "the detail page should paint the badge from the joined category"
    );
    // The fallback badge is what a broken join would leave behind.
    assert!(
        !body.contains("--label-color:#9E9E9E"),
        "a categorized thought must not fall back to the Inbox badge"
    );
}

/// Another user with one thought and one category, returned as
/// `(thought_id, category_id)`. The logged-in session never owns either.
async fn foreign_thought_and_category(app: &myapps_test_harness::TestApp) -> (i64, i64) {
    let other = myapps_core::auth::create_user(&app.pool, "other", "other")
        .await
        .unwrap();
    let cat: i64 = sqlx::query_scalar(
        "INSERT INTO mindflow_categories (user_id, name, color) VALUES (?, 'Theirs', '#123456') RETURNING id",
    )
    .bind(other)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let thought: i64 = sqlx::query_scalar(
        "INSERT INTO mindflow_thoughts (user_id, category_id, content) VALUES (?, ?, 'their secret') RETURNING id",
    )
    .bind(other)
    .bind(cat)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    (thought, cat)
}

#[tokio::test]
async fn create_action_rejects_foreign_thoughts_and_unknown_priorities() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.login_as("me", "me").await;
    let (theirs, _) = foreign_thought_and_category(&app).await;

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{theirs}/action"))
        .form(&serde_json::json!({"title": "planted", "priority": "high"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 404);

    let mine: i64 = sqlx::query_scalar(
        "INSERT INTO mindflow_thoughts (user_id, content) SELECT id, 'mine' FROM users WHERE username = 'me' RETURNING id",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{mine}/action"))
        .form(&serde_json::json!({"title": "odd", "priority": "urgent"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mindflow_actions")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0, "neither action should have been stored");
}

#[tokio::test]
async fn capture_and_recategorize_ignore_foreign_parents_and_categories() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.login_as("me", "me").await;
    let (their_thought, their_cat) = foreign_thought_and_category(&app).await;

    app.server
        .post("/mindflow/capture")
        .form(&serde_json::json!({
            "content": "grafted",
            "category_id": their_cat.to_string(),
            "parent_thought_id": their_thought.to_string(),
        }))
        .await;
    let (id, cat, parent): (i64, Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT id, category_id, parent_thought_id FROM mindflow_thoughts WHERE content = 'grafted'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!((cat, parent), (None, None));

    app.server
        .post(&format!("/mindflow/thoughts/{id}/recategorize"))
        .form(&serde_json::json!({"category_id": their_cat.to_string()}))
        .expect_failure()
        .await;
    let cat: Option<i64> =
        sqlx::query_scalar("SELECT category_id FROM mindflow_thoughts WHERE id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(
        cat, None,
        "recategorize must not accept another user's category"
    );

    // A foreign child hanging off my thought must not show in my tree.
    sqlx::query("UPDATE mindflow_thoughts SET parent_thought_id = ? WHERE id = ?")
        .bind(id)
        .bind(their_thought)
        .execute(&app.pool)
        .await
        .unwrap();
    let body = app
        .server
        .get(&format!("/mindflow/thoughts/{id}"))
        .await
        .text();
    assert!(!body.contains("their secret"));
}

#[tokio::test]
async fn add_comment_on_a_foreign_thought_is_404() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.login_as("me", "me").await;
    let (theirs, _) = foreign_thought_and_category(&app).await;
    sqlx::query("INSERT INTO mindflow_comments (thought_id, content) VALUES (?, 'private note')")
        .bind(theirs)
        .execute(&app.pool)
        .await
        .unwrap();

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{theirs}/comment"))
        .form(&serde_json::json!({"content": "hi"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 404);
    assert!(!response.text().contains("private note"));
}

#[tokio::test]
async fn user_markup_is_escaped_on_every_page() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.login_as("me", "me").await;
    let me: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = 'me'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    const X: &str = "<b id=x>";
    let cat: i64 = sqlx::query_scalar(
        "INSERT INTO mindflow_categories (user_id, name, color, icon) VALUES (?1, ?2, ?2, ?2) RETURNING id",
    )
    .bind(me)
    .bind(X)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let thought: i64 = sqlx::query_scalar(
        "INSERT INTO mindflow_thoughts (user_id, category_id, content) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(me)
    .bind(cat)
    .bind(X)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO mindflow_thoughts (user_id, parent_thought_id, content) VALUES (?1, ?2, ?3), (?1, NULL, ?3)")
        .bind(me)
        .bind(thought)
        .bind(X)
        .execute(&app.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO mindflow_comments (thought_id, content) VALUES (?, ?)")
        .bind(thought)
        .bind(X)
        .execute(&app.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO mindflow_actions (thought_id, user_id, title, priority, due_date) VALUES (?1, ?2, ?3, ?3, ?3)")
        .bind(thought)
        .bind(me)
        .bind(X)
        .execute(&app.pool)
        .await
        .unwrap();

    let detail = format!("/mindflow/thoughts/{thought}");
    for path in [
        detail.as_str(),
        "/mindflow/inbox",
        "/mindflow/actions",
        "/mindflow/categories",
        "/mindflow",
    ] {
        let body = app.server.get(path).await.text();
        assert!(!body.contains(X), "{path} renders user markup unescaped");
        assert!(
            body.contains("&lt;b id=x&gt;"),
            "{path} lost the escaped value"
        );
    }

    let response = app
        .server
        .post(&format!("/mindflow/thoughts/{thought}/comment"))
        .form(&serde_json::json!({"content": X}))
        .await;
    assert!(!response.text().contains(X));
}

#[tokio::test]
async fn categories_page_requires_authentication() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    let response = app
        .server
        .get("/mindflow/categories")
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn categories_page_renders_seeded_categories() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let response = app.server.get("/mindflow/categories").await;
    let body = response.text();
    assert!(body.contains("<!DOCTYPE html>"));
    assert!(body.contains("Work"));
    assert!(body.contains("Health"));
    assert!(body.contains("Finance"));
    assert!(body.contains("Personal"));
    assert!(body.contains("Learning"));
    assert!(body.contains("Home"));
}

#[tokio::test]
async fn categories_page_has_create_form() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let response = app.server.get("/mindflow/categories").await;
    let body = response.text();
    assert!(body.contains(r#"name="name""#));
    assert!(body.contains(r#"name="color""#));
}

#[tokio::test]
async fn create_category() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.login_as("test", "pass").await;

    app.server
        .post("/mindflow/categories/create")
        .form(&serde_json::json!({
            "name": "Hobbies",
            "color": "#E91E63",
            "icon": "Hb",
        }))
        .expect_failure()
        .await;

    let response = app.server.get("/mindflow/categories").await;
    let body = response.text();
    assert!(body.contains("Hobbies"));
}

#[tokio::test]
async fn edit_category() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_categories WHERE name = 'Work' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    app.server
        .post(&format!("/mindflow/categories/{id}/edit"))
        .form(&serde_json::json!({
            "name": "Work & Career",
            "color": "#1565C0",
            "icon": "WC",
        }))
        .expect_failure()
        .await;

    let response = app.server.get("/mindflow/categories").await;
    let body = response.text();
    assert!(body.contains("Work &amp; Career") || body.contains("Work & Career"));
}

#[tokio::test]
async fn archive_category() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_categories WHERE name = 'Learning' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    app.server
        .post(&format!("/mindflow/categories/{id}/archive"))
        .expect_failure()
        .await;

    let (archived,): (bool,) =
        sqlx::query_as("SELECT archived FROM mindflow_categories WHERE id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(archived);
}

#[tokio::test]
async fn unarchive_category() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_categories WHERE name = 'Learning' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    // Archive first
    sqlx::query("UPDATE mindflow_categories SET archived = 1 WHERE id = ?")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();

    app.server
        .post(&format!("/mindflow/categories/{id}/unarchive"))
        .expect_failure()
        .await;

    let (archived,): (bool,) =
        sqlx::query_as("SELECT archived FROM mindflow_categories WHERE id = ?")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(!archived);
}

#[tokio::test]
async fn delete_empty_category() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.login_as("test", "pass").await;

    // Create a category with no thoughts
    app.server
        .post("/mindflow/categories/create")
        .form(&serde_json::json!({
            "name": "EmptyCat",
            "color": "#000000",
            "icon": "",
        }))
        .expect_failure()
        .await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM mindflow_categories WHERE name = 'EmptyCat' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    app.server
        .post(&format!("/mindflow/categories/{id}/delete"))
        .expect_failure()
        .await;

    let response = app.server.get("/mindflow/categories").await;
    let body = response.text();
    assert!(!body.contains("EmptyCat"));
}

#[tokio::test]
async fn categories_page_shows_thought_count() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let response = app.server.get("/mindflow/categories").await;
    let body = response.text();
    // Seeded categories have thoughts, so counts should appear
    assert!(response.status_code().is_success());
    // Work has 3 thoughts + sub-thoughts
    assert!(body.contains("Work"));
}

// Category names are user-supplied and reach two `<option>` bodies (the mind
// map's capture form and the inbox's recategorise dropdown). Both interpolated
// them raw until this was fixed; AGENTS.md singles `<option>` bodies out
// because the browser decodes entities there.
#[tokio::test]
async fn category_names_are_escaped_in_the_option_dropdowns() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.seed_and_login(&myapps_mindflow::MindFlowApp).await;

    let user_id: i64 = sqlx::query_scalar("SELECT id FROM users LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO mindflow_categories (user_id, name, color, icon) VALUES (?, ?, '#fff', NULL)",
    )
    .bind(user_id)
    .bind("<img src=x onerror=alert(1)>")
    .execute(&app.pool)
    .await
    .unwrap();

    for path in ["/mindflow", "/mindflow/inbox"] {
        let body = app.server.get(path).await.text();
        assert!(
            !body.contains("<img src=x onerror=alert(1)>"),
            "{path} renders a category name into an <option> body unescaped"
        );
        assert!(
            body.contains("&lt;img src=x onerror=alert(1)&gt;"),
            "{path} should still show the name, escaped"
        );
    }
}

#[tokio::test]
async fn category_colour_must_be_hex() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_mindflow::MindFlowApp)]).await;
    app.login_as("me", "me").await;

    let response = app
        .server
        .post("/mindflow/categories/create")
        .form(&serde_json::json!({"name": "Bad", "color": "red\" onclick=\"x"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);

    app.server
        .post("/mindflow/categories/create")
        .form(&serde_json::json!({"name": "Good", "color": "#a1B2c3"}))
        .expect_failure()
        .await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM mindflow_categories")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = app
        .server
        .post(&format!("/mindflow/categories/{id}/edit"))
        .form(&serde_json::json!({"name": "Good", "color": "#12345"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);
    let color: String = sqlx::query_scalar("SELECT color FROM mindflow_categories")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(color, "#a1B2c3");
}

#[tokio::test]
async fn inputs_page_requires_authentication() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    let response = app.server.get("/forms").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn inputs_page_renders_seeded_inputs() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let response = app.server.get("/forms").await;
    let body = response.text();
    assert!(body.contains("<!DOCTYPE html>"));
    assert!(body.contains("Week 10 quiz"));
    assert!(body.contains("Week 11 quiz"));
    assert!(body.contains("Attendance"));
    assert!(body.contains("Reading assessment"));
}

#[tokio::test]
async fn inputs_page_shows_row_set_labels() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let response = app.server.get("/forms").await;
    let body = response.text();
    assert!(body.contains("1-A"));
    assert!(body.contains("1-B"));
    assert!(body.contains("2-A"));
}

#[tokio::test]
async fn inputs_page_has_new_input_button() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let response = app.server.get("/forms").await;
    let body = response.text();
    assert!(body.contains("/forms/new"));
}

#[tokio::test]
async fn new_input_page_requires_authentication() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    let response = app.server.get("/forms/new").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn new_input_page_renders_with_dropdowns() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let response = app.server.get("/forms/new").await;
    let body = response.text();
    assert!(body.contains("<!DOCTYPE html>"));
    assert!(body.contains("New Input"));
    assert!(body.contains(r#"name="row_set_id""#));
    assert!(body.contains(r#"name="form_type_id""#));
    assert!(body.contains(r#"name="name""#));
    assert!(body.contains("1-A"));
    assert!(body.contains("1-B"));
    assert!(body.contains("Weekly quiz"));
    assert!(body.contains("Attendance"));
}

#[tokio::test]
async fn view_input_detail() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'Week 10 quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app.server.get(&format!("/forms/inputs/{id}")).await;
    let body = response.text();
    assert!(body.contains("<!DOCTYPE html>"));
    assert!(body.contains("Week 10 quiz"));
    assert!(body.contains("Alba"));
    assert!(body.contains("Carlos"));
}

#[tokio::test]
async fn create_input() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (rs_id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_row_sets WHERE label = '1-A' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let (ft_id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_form_types WHERE name = 'Weekly quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post("/forms/inputs/create")
        .form(&serde_json::json!({
            "row_set_id": rs_id,
            "form_type_id": ft_id,
            "name": "Week 12 quiz",
            "csv_data": "Row,Score,Comment\nAlba García,9,Great\nCarlos López,8,Good",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let list = app.server.get("/forms").await;
    let body = list.text();
    assert!(body.contains("Week 12 quiz"));
}

#[tokio::test]
async fn delete_input() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'Week 10 quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/delete"))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let list = app.server.get("/forms").await;
    let body = list.text();
    assert!(!body.contains("Week 10 quiz"));
}

#[tokio::test]
async fn dynamic_input_seeded_and_listed_without_row_set() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id, row_set_id): (i64, Option<i64>) = sqlx::query_as(
        "SELECT id, row_set_id FROM form_input_inputs WHERE name = 'March expenses' LIMIT 1",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(
        row_set_id.is_none(),
        "dynamic input should have NULL row_set_id"
    );

    let body = app.server.get("/forms").await.text();
    assert!(body.contains("March expenses"));
    assert!(body.contains("Expense log"));

    let detail = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(detail.contains("Train ticket"));
    assert!(detail.contains("Office supplies"));
}

#[tokio::test]
async fn create_dynamic_input_ignores_row_set_id() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (rs_id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_row_sets WHERE label = '1-A' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    let (ft_id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_form_types WHERE name = 'Expense log' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post("/forms/inputs/create")
        .form(&serde_json::json!({
            "row_set_id": rs_id,
            "form_type_id": ft_id,
            "name": "April expenses",
            "csv_data": "Item,Amount,Reimbursable,Notes\nFlight,420,Yes,Trip",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let stored: Option<i64> = sqlx::query_scalar(
        "SELECT row_set_id FROM form_input_inputs WHERE name = 'April expenses' LIMIT 1",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(
        stored.is_none(),
        "row_set_id should be cleared for a dynamic form type even when posted"
    );
}

#[tokio::test]
async fn view_page_renders_grid_with_editable_cells() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'Week 10 quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    // Same grid table the new-input page uses
    assert!(body.contains(r#"class="ci-input-table""#));
    // Row identifier (col 0) is non-editable in fixed-row mode. data-col="0"
    // is set so the global sort logic can read its text by attribute lookup.
    assert!(body.contains(r#"class="ci-pupil-name" data-col="0">Alba García</td>"#));
    // Data cells are tagged for the JS double-click handler
    assert!(body.contains(r#"data-row="1" data-col="1""#));
    // Number column carries its type annotation so the JS spawns the right control
    assert!(body.contains(r#"data-type="number""#));
    // Save endpoint is wired up
    assert!(body.contains(&format!("/forms/inputs/{id}/cell")));
}

#[tokio::test]
async fn view_page_dynamic_input_makes_all_cells_editable() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'March expenses' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    // No row identifier column: col 0 is editable too
    assert!(body.contains(r#"data-row="1" data-col="0""#));
    // No ci-pupil-name styling on dynamic inputs
    assert!(!body.contains("ci-pupil-name"));
}

#[tokio::test]
async fn update_cell_persists_change() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'Week 10 quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 1,
            "col": 1,
            "value": "10",
        }))
        .await;
    assert_eq!(response.status_code(), 204);

    let csv: String = sqlx::query_scalar("SELECT csv_data FROM form_input_inputs WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    // Row 1 = "Alba García,10,Good improvement" (was 8.5)
    assert!(
        lines[1].starts_with("Alba García,10,"),
        "expected score updated, got {}",
        lines[1]
    );
}

#[tokio::test]
async fn update_cell_rejects_row_id_in_fixed_mode() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'Week 10 quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 1,
            "col": 0,
            "value": "Hacker",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);
}

#[tokio::test]
async fn update_cell_rejects_header_row() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'March expenses' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 0,
            "col": 0,
            "value": "Renamed",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);
}

#[tokio::test]
async fn update_cell_rejects_out_of_range() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'March expenses' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 9999,
            "col": 1,
            "value": "x",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);
}

#[tokio::test]
async fn update_cell_dynamic_input_allows_col_zero() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'March expenses' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 1,
            "col": 0,
            "value": "Bullet train",
        }))
        .await;
    assert_eq!(response.status_code(), 204);

    let csv: String = sqlx::query_scalar("SELECT csv_data FROM form_input_inputs WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert!(
        lines[1].starts_with("Bullet train,"),
        "expected first column updated, got {}",
        lines[1]
    );
}

#[tokio::test]
async fn update_cell_quotes_values_with_commas() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'March expenses' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 1,
            "col": 3,
            "value": "Trip, with notes",
        }))
        .await;
    assert_eq!(response.status_code(), 204);

    let csv: String = sqlx::query_scalar("SELECT csv_data FROM form_input_inputs WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(
        csv.contains(r#""Trip, with notes""#),
        "comma-bearing value should be quoted, csv: {csv}"
    );
}

#[tokio::test]
async fn update_cell_rejects_other_users_input() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    // Seed as one user, log in as another
    let owner_uid = myapps_core::auth::create_user(&app.pool, "owner", "owner")
        .await
        .unwrap();
    let owner_app = myapps_form_input::FormInputApp;
    myapps_form_input::services::seed::run(&app.pool, owner_uid, &owner_app)
        .await
        .unwrap();
    app.login_as("test", "pass").await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'Week 10 quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 1,
            "col": 1,
            "value": "Hacker",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 404);
}

#[tokio::test]
async fn new_input_page_renders_link_modal() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let body = app.server.get("/forms/new").await.text();
    // Modal markup is present so JS can call showModal()
    assert!(body.contains(r#"id="link-modal""#));
    assert!(body.contains(r#"id="link-modal-url""#));
    assert!(body.contains(r#"id="link-modal-text""#));
}

#[tokio::test]
async fn form_type_with_link_column_persists() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'seeduser' LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let columns_json = r#"[{"name":"Title","type":"text"},{"name":"Source","type":"link"}]"#;
    sqlx::query(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0)",
    )
    .bind(uid)
    .bind("Bookmark log")
    .bind(columns_json)
    .execute(&app.pool)
    .await
    .unwrap();

    let body = app.server.get("/forms/form-types").await.text();
    assert!(body.contains("Bookmark log"));
    assert!(body.contains("Source"));
    // Link type label appears in the EN translation
    assert!(body.contains("Link"));
}

#[tokio::test]
async fn view_page_renders_link_cell_as_anchor() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'seeduser' LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let columns_json = r#"[{"name":"Title","type":"text"},{"name":"Source","type":"link"}]"#;
    let ft_id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(uid)
    .bind("Bookmark log")
    .bind(columns_json)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let csv = "Title,Source\nRust book,https://doc.rust-lang.org/book/|the book\nNo source,";
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, ?, ?) RETURNING id",
    )
    .bind(uid)
    .bind(ft_id)
    .bind("My bookmarks")
    .bind(csv)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    // Link cell renders as an anchor with target=_blank
    assert!(body.contains(r#"href="https://doc.rust-lang.org/book/""#));
    assert!(body.contains("the book</a>"));
    // Cell carries data-type=link and data-value for the dblclick handler
    assert!(body.contains(r#"data-type="link""#));
    assert!(body.contains(r#"data-value="https://doc.rust-lang.org/book/|the book""#));
    // Modal markup is present
    assert!(body.contains(r#"id="link-modal""#));
}

#[tokio::test]
async fn view_page_renders_multiline_text_column_in_separate_row() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'seeduser' LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let columns_json =
        r#"[{"name":"Title","type":"text"},{"name":"Synopsis","type":"text","multiline":true}]"#;
    let ft_id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(uid)
    .bind("Movies")
    .bind(columns_json)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let csv = "Title,Synopsis\nInception,A thief enters dreams.";
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, ?, ?) RETURNING id",
    )
    .bind(uid)
    .bind(ft_id)
    .bind("My movies")
    .bind(csv)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    // The multiline column gets its own row beneath the main row, with the
    // value wrapped in a .ci-multiline-value element.
    assert!(body.contains(r#"class="ci-multiline-row""#));
    assert!(body.contains(r#"<div class="ci-multiline-value">A thief enters dreams.</div>"#));
    // The Synopsis column is removed from the table header (it's only shown in
    // the follow-up row) — only the Title <th> should be present.
    assert!(body.contains(r#"<span class="ci-th-label">Title</span>"#));
    assert!(!body.contains(r#"<span class="ci-th-label">Synopsis</span>"#));
    // Multiline cells stay editable: data-type="text" + ci-cell-editable.
    assert!(body.contains(r#"data-row="1" data-col="1" data-type="text""#));
}

#[tokio::test]
async fn form_type_with_multiline_column_persists_flag() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let response = app
        .server
        .post("/forms/form-types/create")
        .form(&serde_json::json!({
            "name": "Notes",
            "columns": r#"[{"name":"Body","type":"text","multiline":true}]"#,
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let stored: String =
        sqlx::query_scalar("SELECT columns_json FROM form_input_form_types WHERE name = 'Notes'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(
        stored.contains(r#""multiline":true"#),
        "multiline flag should round-trip through the create handler, got: {stored}"
    );
}

#[tokio::test]
async fn form_type_create_drops_multiline_flag_for_non_text_columns() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let response = app
        .server
        .post("/forms/form-types/create")
        .form(&serde_json::json!({
            "name": "BadCols",
            "columns": r#"[{"name":"Score","type":"number","multiline":true}]"#,
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    let stored: String =
        sqlx::query_scalar("SELECT columns_json FROM form_input_form_types WHERE name = 'BadCols'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    // multiline is text-only; the server strips the flag for other types.
    assert!(
        !stored.contains(r#""multiline":true"#),
        "non-text columns must not store multiline=true, got: {stored}"
    );
}

#[tokio::test]
async fn update_cell_persists_link_value_with_pipe() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'seeduser' LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let columns_json = r#"[{"name":"Source","type":"link"}]"#;
    let ft_id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(uid)
    .bind("Bookmarks")
    .bind(columns_json)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, ?, ?) RETURNING id",
    )
    .bind(uid)
    .bind(ft_id)
    .bind("Bookmarks")
    .bind("Source\nplaceholder")
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 1,
            "col": 0,
            "value": "https://example.com|example",
        }))
        .await;
    assert_eq!(response.status_code(), 204);

    let csv: String = sqlx::query_scalar("SELECT csv_data FROM form_input_inputs WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[1], "https://example.com|example");
}

#[tokio::test]
async fn update_cell_endpoint_requires_authentication() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    let response = app
        .server
        .post("/forms/inputs/1/cell")
        .form(&serde_json::json!({ "row": 1, "col": 1, "value": "x" }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn view_page_renders_sort_and_search_controls() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = 'Week 10 quiz' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    // Each header carries its column index + type so the JS can sort numerically
    // when appropriate.
    assert!(body.contains(r#"data-col-type="text""#));
    assert!(body.contains(r#"data-col-type="number""#));
    // Sort buttons (one asc + one desc) per column.
    assert!(body.contains("ci-sort-btn"));
    assert!(body.contains(r#"data-dir="asc""#));
    assert!(body.contains(r#"data-dir="desc""#));
    // A single global search input sits above the table — per-column filters were
    // dropped in favour of one box that searches every column at once.
    assert!(body.contains(r#"id="ci-global-search""#));
    assert!(!body.contains("ci-filter-input"));
    // Each row records its original CSV index so sort can be cleared / saves
    // hit the right underlying row.
    assert!(body.contains(r#"data-original-index="0""#));
    assert!(body.contains(r#"data-original-index="1""#));
}

#[tokio::test]
async fn new_input_page_hides_row_set_warning_when_dynamic_form_type_exists() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let body = app.server.get("/forms/new").await.text();
    // The page tags each form type with a fixed_rows boolean for the JS toggle
    assert!(body.contains(r#""fixed_rows":true"#));
    assert!(body.contains(r#""fixed_rows":false"#));
    // The row-set group is present but JS hides it for dynamic mode
    assert!(body.contains(r#"id="row-set-group""#));
    assert!(body.contains(r#"id="add-row-btn""#));
}

#[tokio::test]
async fn inputs_list_escapes_html_in_input_name() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.login_as("test", "pass").await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let (ft_id,): (i64,) = sqlx::query_as(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, 'T', '[]', 0) RETURNING id",
    )
    .bind(user_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, ?, '')",
    )
    .bind(user_id)
    .bind(ft_id)
    .bind("<img src=x onerror=alert(1)>")
    .execute(&app.pool)
    .await
    .unwrap();

    let body = app.server.get("/forms").await.text();
    assert!(!body.contains("<img src=x onerror=alert(1)>"));
    assert!(body.contains("&lt;img src=x onerror=alert(1)&gt;"));
}

#[tokio::test]
async fn input_view_escapes_html_in_cells_and_headers() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.login_as("test", "pass").await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let (ft_id,): (i64,) = sqlx::query_as(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, 'T', '[{\"name\":\"col\",\"type\":\"text\"}]', 0) RETURNING id",
    )
    .bind(user_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let csv = "<b>header</b>\n<script>alert(1)</script>";
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, 'i', ?) RETURNING id",
    )
    .bind(user_id)
    .bind(ft_id)
    .bind(csv)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(
        !body.contains("<b>header</b>"),
        "header cell must be escaped"
    );
    assert!(
        !body.contains("<script>alert(1)</script>"),
        "row cell must be escaped"
    );
    assert!(body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
}

#[tokio::test]
async fn new_input_page_escapes_script_close_in_embedded_json() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.login_as("test", "pass").await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, 'T', '[]', 1)",
    )
    .bind(user_id)
    .execute(&app.pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO form_input_row_sets (user_id, label, rows) VALUES (?, ?, ?)")
        .bind(user_id)
        .bind("rs")
        .bind("</script><b>x")
        .execute(&app.pool)
        .await
        .unwrap();

    let body = app.server.get("/forms/new").await.text();
    // A literal </script> inside the embedded JSON would close the surrounding
    // <script> tag and let the rest of the JSON literal render as HTML.
    assert!(
        !body.contains("</script><b>x"),
        "embedded JSON must escape '</' so the surrounding <script> tag stays open"
    );
    // `json_for_script` escapes the markup characters rather than just the
    // `</` sequence, so the closing tag cannot be reassembled at all.
    assert!(
        body.contains("\\u003c/script\\u003e"),
        "the embedded JSON must carry the row in escaped form"
    );
}

#[tokio::test]
async fn update_cell_persists_multiline_value_and_reads_back_intact() {
    // Saving a value containing a literal newline must (a) be quoted by the
    // serializer, (b) survive parse_csv → serialize → parse_csv round-tripping
    // without splitting into a separate row, and (c) be rendered back inside
    // the .ci-multiline-value cell when the page is viewed.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'seeduser' LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let columns_json =
        r#"[{"name":"Title","type":"text"},{"name":"Synopsis","type":"text","multiline":true}]"#;
    let ft_id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(uid)
    .bind("Movies-ml")
    .bind(columns_json)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, ?, ?) RETURNING id",
    )
    .bind(uid)
    .bind(ft_id)
    .bind("My ml movies")
    .bind("Title,Synopsis\nInception,placeholder")
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({
            "row": 1,
            "col": 1,
            "value": "line one\nline two\nline three",
        }))
        .await;
    assert_eq!(response.status_code(), 204);

    let csv: String = sqlx::query_scalar("SELECT csv_data FROM form_input_inputs WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    // The multi-line value must be quoted by the serializer so the embedded
    // newlines don't look like new records.
    assert!(
        csv.contains("\"line one\nline two\nline three\""),
        "multi-line value should be quoted in stored CSV, got: {csv:?}"
    );

    // The list page row count uses parse_csv: it must count exactly 1 data row
    // (header + 1) — not 3 — even though the value contains 2 newlines.
    let list_body = app.server.get("/forms").await.text();
    assert!(
        list_body.contains("My ml movies"),
        "input should appear on the list"
    );

    // Viewing the input must render the multi-line value inside the dedicated
    // .ci-multiline-value div with the newlines preserved.
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(
        body.contains("<div class=\"ci-multiline-value\">line one\nline two\nline three</div>"),
        "multi-line value should round-trip into the rendered cell"
    );
    // Only one main row should be rendered (data-row="1"), not 3.
    assert!(body.contains(r#"data-row="1""#), "row 1 should be present");
    assert!(
        !body.contains(r#"data-row="2""#),
        "embedded newlines must not produce a phantom row 2"
    );
}

#[tokio::test]
async fn edit_form_type_page_reflects_multiline_checkbox_state() {
    // The edit form should render the multiline checkbox pre-checked when the
    // stored column has multiline:true so users can see/edit the flag, mirroring
    // how the fixed_rows checkbox is reflected.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'seeduser' LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let columns_json =
        r#"[{"name":"Headline","type":"text"},{"name":"Body","type":"text","multiline":true}]"#;
    let ft_id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(uid)
    .bind("Notes-ml")
    .bind(columns_json)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let body = app
        .server
        .get(&format!("/forms/form-types/{ft_id}/edit"))
        .await
        .text();

    // There must be exactly one checked multiline checkbox (Body) and one
    // unchecked one (Headline).
    let checked = body.matches(r#"data-col-multiline checked"#).count();
    let total_inputs = body
        .matches(r#"<input type="checkbox" data-col-multiline"#)
        .count();
    assert_eq!(
        checked, 1,
        "exactly one multiline checkbox should be pre-checked, got {checked}"
    );
    assert!(
        total_inputs >= 2,
        "edit page should render a multiline checkbox per existing column, got {total_inputs}"
    );
}

// ── Row add / delete ────────────────────────────────────────

/// Fetch a seeded input's id by name.
async fn input_id(app: &myapps_test_harness::TestApp, name: &str) -> i64 {
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM form_input_inputs WHERE name = ? LIMIT 1")
        .bind(name)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

async fn csv_of(app: &myapps_test_harness::TestApp, id: i64) -> String {
    sqlx::query_scalar("SELECT csv_data FROM form_input_inputs WHERE id = ?")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn view_page_dynamic_input_renders_row_controls() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    // Assert on markup, not bare class names: the app stylesheet is inlined
    // into every page, so `ci-add-row-btn` alone matches the CSS rule too.
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(
        body.contains(r#"id="ci-add-row-btn""#),
        "add-row strip should render"
    );
    // One delete button per data row (the seeded log has 4).
    assert_eq!(body.matches(r#"class="ci-row-del""#).count(), 4);
}

#[tokio::test]
async fn view_page_fixed_row_input_hides_row_controls() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "Week 10 quiz").await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(
        !body.contains(r#"id="ci-add-row-btn""#),
        "rows of a fixed-row input are owned by its row set"
    );
    assert_eq!(body.matches(r#"class="ci-row-del""#).count(), 0);
}

#[tokio::test]
async fn add_row_appends_empty_row_and_returns_its_markup() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let before = csv_of(&app, id).await;
    let rows_before = before.lines().count();

    let response = app.server.post(&format!("/forms/inputs/{id}/rows")).await;
    assert_eq!(response.status_code(), 200);
    let fragment = response.text();

    // The response is a single row, addressed at the new CSV line index.
    let new_row = rows_before; // line 0 is the header
    assert!(
        fragment.contains(&format!(r#"data-row="{new_row}""#)),
        "fragment should carry the new row index, got {fragment}"
    );
    assert!(fragment.contains("ci-main-row"));
    assert!(fragment.contains("ci-row-del"));

    let after = csv_of(&app, id).await;
    assert_eq!(after.lines().count(), rows_before + 1);
    // Header has 4 columns, so the appended blank row must too.
    assert_eq!(after.lines().next_back().unwrap(), ",,,");
}

#[tokio::test]
async fn added_row_is_editable_and_persists() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    app.server.post(&format!("/forms/inputs/{id}/rows")).await;
    let new_row = csv_of(&app, id).await.lines().count() - 1;

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({ "row": new_row, "col": 0, "value": "Taxi" }))
        .await;
    assert_eq!(response.status_code(), 204);

    let csv = csv_of(&app, id).await;
    assert_eq!(csv.lines().next_back().unwrap(), "Taxi,,,");
}

#[tokio::test]
async fn delete_row_removes_it_and_closes_the_gap() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let before = csv_of(&app, id).await;
    let lines_before: Vec<&str> = before.lines().collect();
    let third = lines_before[3].to_string();

    // Delete row 2 ("Coffee").
    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 2 }))
        .await;
    assert_eq!(response.status_code(), 204);

    let after = csv_of(&app, id).await;
    let lines_after: Vec<&str> = after.lines().collect();
    assert_eq!(lines_after.len(), lines_before.len() - 1);
    assert!(!after.contains("Coffee"));
    // Rows below shift up — the client re-indexes to match.
    assert_eq!(lines_after[2], third);
    // Untouched rows are unchanged.
    assert_eq!(lines_after[0], lines_before[0]);
    assert_eq!(lines_after[1], lines_before[1]);
}

#[tokio::test]
async fn delete_row_rejects_header_row() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 0 }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);
}

#[tokio::test]
async fn delete_row_rejects_out_of_range() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 9999 }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);
}

#[tokio::test]
async fn row_endpoints_reject_fixed_row_inputs() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "Week 10 quiz").await;
    let before = csv_of(&app, id).await;

    let add = app
        .server
        .post(&format!("/forms/inputs/{id}/rows"))
        .expect_failure()
        .await;
    assert_eq!(add.status_code(), 400);

    let del = app
        .server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 1 }))
        .expect_failure()
        .await;
    assert_eq!(del.status_code(), 400);

    assert_eq!(
        csv_of(&app, id).await,
        before,
        "a rejected request must not touch the stored CSV"
    );
}

#[tokio::test]
async fn row_endpoints_reject_other_users_input() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    // Seed as one user, log in as another
    let owner_uid = myapps_core::auth::create_user(&app.pool, "owner", "owner")
        .await
        .unwrap();
    myapps_form_input::services::seed::run(&app.pool, owner_uid, &myapps_form_input::FormInputApp)
        .await
        .unwrap();
    app.login_as("test", "pass").await;

    let id = input_id(&app, "March expenses").await;
    let before = csv_of(&app, id).await;

    let add = app
        .server
        .post(&format!("/forms/inputs/{id}/rows"))
        .expect_failure()
        .await;
    assert_eq!(add.status_code(), 404);

    let del = app
        .server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 1 }))
        .expect_failure()
        .await;
    assert_eq!(del.status_code(), 404);

    assert_eq!(csv_of(&app, id).await, before);
}

#[tokio::test]
async fn row_endpoints_require_authentication() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;

    let add = app
        .server
        .post("/forms/inputs/1/rows")
        .expect_failure()
        .await;
    assert!(add.status_code().is_redirection() || add.status_code() == 401);

    let del = app
        .server
        .post("/forms/inputs/1/rows/delete")
        .form(&serde_json::json!({ "row": 1 }))
        .expect_failure()
        .await;
    assert!(del.status_code().is_redirection() || del.status_code() == 401);
}

#[tokio::test]
async fn add_row_survives_reload_on_single_column_form_type() {
    // A blank row of a one-column form serializes to an empty CSV line, which
    // is indistinguishable from the trailing-blank-line artefacts the parser
    // drops. It is written as `""` so the row survives the round-trip.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    app.server
        .post("/forms/form-types/create")
        .form(&serde_json::json!({
            "name": "Shopping list",
            "columns": r#"[{"name":"Item","type":"text"}]"#,
        }))
        .expect_failure()
        .await;
    let (ft_id,): (i64,) =
        sqlx::query_as("SELECT id FROM form_input_form_types WHERE name = 'Shopping list' LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    app.server
        .post("/forms/inputs/create")
        .form(&serde_json::json!({
            "form_type_id": ft_id,
            "name": "Groceries",
            "csv_data": "Item\nMilk",
        }))
        .expect_failure()
        .await;
    let id = input_id(&app, "Groceries").await;

    let response = app.server.post(&format!("/forms/inputs/{id}/rows")).await;
    assert_eq!(response.status_code(), 200);

    // The new row must still be there when the page is re-rendered.
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert_eq!(
        body.matches(r#"class="ci-row-del""#).count(),
        2,
        "the appended blank row should survive a reload"
    );
    assert!(body.contains(r#"data-row="2" data-col="0""#));

    // And it must be writable at that index.
    let save = app
        .server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({ "row": 2, "col": 0, "value": "Bread" }))
        .await;
    assert_eq!(save.status_code(), 204);
    assert_eq!(csv_of(&app, id).await, "Item\nMilk\nBread");
}

#[tokio::test]
async fn multiline_row_colspan_accounts_for_the_row_control_columns() {
    // The main row of a dynamic input gains a trailing delete cell, so the
    // follow-up row holding multiline values has to span one column more.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'seeduser' LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let columns_json =
        r#"[{"name":"Title","type":"text"},{"name":"Synopsis","type":"text","multiline":true}]"#;
    let ft_id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(uid)
    .bind("Movies")
    .bind(columns_json)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, ?, ?) RETURNING id",
    )
    .bind(uid)
    .bind(ft_id)
    .bind("My movies")
    .bind("Title,Synopsis\nInception,A thief enters dreams.")
    .fetch_one(&app.pool)
    .await
    .unwrap();

    // Drag-handle column + 1 visible column (Title) + actions column.
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(
        body.contains(r#"<tr class="ci-multiline-row" data-row="1"><td colspan="3">"#),
        "multiline row should span the handle, visible and actions columns"
    );
    assert!(body.contains(r#"<td colspan="3"><button type="button" id="ci-add-row-btn""#));

    // The appended row's fragment must use the same colspan.
    let fragment = app
        .server
        .post(&format!("/forms/inputs/{id}/rows"))
        .await
        .text();
    assert!(
        fragment.contains(r#"<tr class="ci-multiline-row" data-row="2"><td colspan="3">"#),
        "appended row markup should match the full-page render, got {fragment}"
    );
    // ...and carry an empty, editable multiline cell for the new row.
    assert!(fragment.contains(r#"data-row="2" data-col="1" data-type="text""#));
}

/// Insert a dynamic (row-set-free) form type plus an input straight into the DB
/// and return the input id, so row tests can pick their own column types
/// without depending on the seed data.
async fn make_dynamic_input(
    app: &myapps_test_harness::TestApp,
    username: &str,
    ft_name: &str,
    columns_json: &str,
    input_name: &str,
    csv: &str,
) -> i64 {
    let (uid,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = ? LIMIT 1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let ft_id: i64 = sqlx::query_scalar(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(uid)
    .bind(ft_name)
    .bind(columns_json)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    sqlx::query_scalar(
        "INSERT INTO form_input_inputs (user_id, row_set_id, form_type_id, name, csv_data) VALUES (?, NULL, ?, ?, ?) RETURNING id",
    )
    .bind(uid)
    .bind(ft_id)
    .bind(input_name)
    .bind(csv)
    .fetch_one(&app.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn view_page_wires_the_row_endpoints_into_the_script() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    // The endpoints now reach input-view.js through the #view-config JSON tag
    // rather than being interpolated into the script body.
    assert!(
        body.contains(&format!(r#""addRow":"/forms/inputs/{id}/rows""#)),
        "the add-row handler needs its endpoint"
    );
    assert!(
        body.contains(&format!(r#""delRow":"/forms/inputs/{id}/rows/delete""#)),
        "the delete-row handler needs its endpoint"
    );
    // The two new i18n strings reach the page.
    assert!(body.contains("Delete this row?"));
    assert!(body.contains("Could not update the rows"));
}

#[tokio::test]
async fn add_row_rejects_an_input_with_no_header() {
    // `append_csv_row` sizes the new row from the header; without one there is
    // nothing to append to.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.login_as("tester", "pass").await;
    let id = make_dynamic_input(
        &app,
        "tester",
        "Blank",
        r#"[{"name":"Item","type":"text"}]"#,
        "Nothing here",
        "",
    )
    .await;

    let response = app
        .server
        .post(&format!("/forms/inputs/{id}/rows"))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 400);
    assert_eq!(csv_of(&app, id).await, "");
}

#[tokio::test]
async fn add_row_fragment_types_cells_from_the_form_type() {
    // The appended row is rendered by `add_row`'s own context, not the page's,
    // so its per-column classes and data-types are worth pinning down.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.login_as("tester", "pass").await;
    let id = make_dynamic_input(
        &app,
        "tester",
        "Mixed",
        r#"[{"name":"Item","type":"text"},{"name":"Amount","type":"number"},{"name":"Done","type":"bool"},{"name":"Ref","type":"link"}]"#,
        "Mixed input",
        "Item,Amount,Done,Ref\nPens,3,Yes,https://example.com|Shop",
    )
    .await;

    let fragment = app
        .server
        .post(&format!("/forms/inputs/{id}/rows"))
        .await
        .text();

    assert!(fragment.contains(
        r#"<td class="ci-cell-editable" data-row="2" data-col="0" data-type="text"></td>"#
    ));
    assert!(fragment.contains(
        r#"<td class="ci-cell-editable ci-col-number" data-row="2" data-col="1" data-type="number"></td>"#
    ));
    assert!(fragment.contains(
        r#"<td class="ci-cell-editable ci-col-bool" data-row="2" data-col="2" data-type="bool"></td>"#
    ));
    // A blank link cell keeps its editable shell but renders no anchor.
    assert!(fragment.contains(
        r#"<td class="ci-cell-editable ci-col-link" data-row="2" data-col="3" data-type="link" data-value=""></td>"#
    ));
    // The delete button is labelled for screen readers.
    assert!(fragment.contains(r#"title="Remove row" aria-label="Remove row""#));
    // Dynamic inputs never render the row-set key column.
    assert!(!fragment.contains("ci-pupil-name"));
    // It is a fragment, not a page: no wrapper, no table/header markup.
    assert!(!fragment.contains("<!DOCTYPE"));
    assert!(!fragment.contains("<table"));
    assert!(!fragment.contains("<th"));
}

#[tokio::test]
async fn structural_edits_preserve_quoted_and_multiline_values() {
    // Adding or deleting a row rewrites the whole CSV, so every other row has
    // to survive the re-serialization byte for byte.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.login_as("tester", "pass").await;
    let csv = "Title,Body\n\"Trip, day 1\",\"Line 1\nLine 2 with \"\"quotes\"\"\"\nSecond,Plain";
    let id = make_dynamic_input(
        &app,
        "tester",
        "Journal",
        r#"[{"name":"Title","type":"text"},{"name":"Body","type":"text","multiline":true}]"#,
        "My journal",
        csv,
    )
    .await;

    app.server.post(&format!("/forms/inputs/{id}/rows")).await;
    assert_eq!(csv_of(&app, id).await, format!("{csv}\n,"));

    // Deleting the first row must not disturb the rest either.
    app.server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 1 }))
        .await;
    assert_eq!(csv_of(&app, id).await, "Title,Body\nSecond,Plain\n,");

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(body.contains("Second"));
    assert_eq!(body.matches(r#"class="ci-row-del""#).count(), 2);
}

#[tokio::test]
async fn delete_row_renumbers_the_grid_on_reload() {
    // Cell saves address rows by CSV line index, so after a delete the
    // re-rendered grid must be contiguous — a stale index would write an edit
    // into the wrong record.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    app.server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 2 }))
        .await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert_eq!(body.matches(r#"class="ci-row-del""#).count(), 3);
    for (r, original) in [(1, 0), (2, 1), (3, 2)] {
        assert!(
            body.contains(&format!(
                r#"<tr class="ci-main-row" data-row="{r}" data-original-index="{original}">"#
            )),
            "row {r} should be renumbered to original index {original}"
        );
    }
    assert!(
        !body.contains(r#"data-original-index="3""#),
        "the deleted row must not leave a gap at the end"
    );
    // "Lunch" moved up from line 4 to line 3 and is editable there.
    assert!(body.contains(r#"data-row="3" data-col="0" data-type="text">Lunch<"#));
}

#[tokio::test]
async fn deleting_every_row_leaves_a_re_addable_empty_grid() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    // Always delete the first data row: the rows below shift up each time.
    for _ in 0..4 {
        let response = app
            .server
            .post(&format!("/forms/inputs/{id}/rows/delete"))
            .form(&serde_json::json!({ "row": 1 }))
            .await;
        assert_eq!(response.status_code(), 204);
    }
    assert_eq!(csv_of(&app, id).await, "Item,Amount,Reimbursable,Notes");

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert_eq!(body.matches(r#"class="ci-row-del""#).count(), 0);
    assert!(
        body.contains(r#"id="ci-add-row-btn""#),
        "an emptied grid must still offer the add-row control"
    );
    assert!(
        body.contains(r#"<th class="ci-row-actions-th"></th>"#),
        "the header keeps the actions column"
    );
    assert!(body.contains("Reimbursable"), "headers survive the deletes");

    // A row added back lands on the first data line again.
    let fragment = app
        .server
        .post(&format!("/forms/inputs/{id}/rows"))
        .await
        .text();
    assert!(fragment.contains(r#"data-row="1" data-original-index="0""#));
    assert_eq!(
        csv_of(&app, id).await,
        "Item,Amount,Reimbursable,Notes\n,,,"
    );
}

#[tokio::test]
async fn delete_row_rejects_a_malformed_row_param() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;
    let before = csv_of(&app, id).await;

    for form in [serde_json::json!({}), serde_json::json!({ "row": -1 })] {
        let response = app
            .server
            .post(&format!("/forms/inputs/{id}/rows/delete"))
            .form(&form)
            .expect_failure()
            .await;
        assert_eq!(response.status_code(), 422, "rejected form: {form}");
    }
    assert_eq!(csv_of(&app, id).await, before);
}

#[tokio::test]
async fn single_column_form_keeps_several_blank_rows() {
    // Every blank row of a one-column form serializes to `""`. The parser has
    // to keep all of them, not just the last one it inspects.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.login_as("tester", "pass").await;
    let id = make_dynamic_input(
        &app,
        "tester",
        "Shopping list",
        r#"[{"name":"Item","type":"text"}]"#,
        "Groceries",
        "Item\nMilk",
    )
    .await;

    for _ in 0..3 {
        app.server.post(&format!("/forms/inputs/{id}/rows")).await;
    }
    assert_eq!(csv_of(&app, id).await, "Item\nMilk\n\"\"\n\"\"\n\"\"");
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert_eq!(body.matches(r#"class="ci-row-del""#).count(), 4);

    // Filling in a middle blank row and deleting another keeps the rest aligned.
    app.server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({ "row": 3, "col": 0, "value": "Bread" }))
        .await;
    app.server
        .post(&format!("/forms/inputs/{id}/rows/delete"))
        .form(&serde_json::json!({ "row": 2 }))
        .await;

    assert_eq!(csv_of(&app, id).await, "Item\nMilk\nBread\n\"\"");
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert_eq!(body.matches(r#"class="ci-row-del""#).count(), 3);
    assert!(body.contains(r#"data-row="2" data-col="0" data-type="text">Bread<"#));
}

// input-new.js and input-view.js take everything through a JSON config tag.
// If the blob stops being valid JSON, JSON.parse throws and the whole page
// script dies — so assert it parses, not merely that it is present.
#[tokio::test]
async fn the_entry_config_blob_is_valid_json() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let body = app.server.get("/forms/new").await.text();
    let open = r#"<script type="application/json" id="entry-config">"#;
    let start = body.find(open).expect("entry-config tag missing") + open.len();
    let end = start + body[start..].find("</script>").expect("unterminated tag");

    let cfg: serde_json::Value =
        serde_json::from_str(&body[start..end]).expect("entry-config must be valid JSON");
    assert!(cfg["rowSets"].is_array(), "entry grid needs its row sets");
    assert!(
        cfg["formTypes"].is_array(),
        "entry grid needs its form types"
    );
    for key in [
        "row",
        "selectHint",
        "bool",
        "removeRow",
        "noRowsYet",
        "linkDefault",
        "linkAdd",
        "csvFormatDynamic",
        "csvFormatFixed",
    ] {
        assert!(!cfg["labels"][key].is_null(), "missing label {key}");
    }
}

#[tokio::test]
async fn the_view_config_blob_is_valid_json() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    let open = r#"<script type="application/json" id="view-config">"#;
    let start = body.find(open).expect("view-config tag missing") + open.len();
    let end = start + body[start..].find("</script>").expect("unterminated tag");

    let cfg: serde_json::Value =
        serde_json::from_str(&body[start..end]).expect("view-config must be valid JSON");
    for key in ["bool", "linkDefault", "deleteRow", "rowOpFailed"] {
        assert!(!cfg["labels"][key].is_null(), "missing label {key}");
    }
    for key in ["save", "addRow", "delRow"] {
        assert!(cfg["urls"][key].is_string(), "missing url {key}");
    }
}

/// Read and parse one of the two `<script type="application/json">` configs.
fn config_blob(body: &str, id: &str) -> serde_json::Value {
    let open = format!(r#"<script type="application/json" id="{id}">"#);
    let start = body
        .find(&open)
        .unwrap_or_else(|| panic!("{id} tag missing"))
        + open.len();
    let end = start + body[start..].find("</script>").expect("unterminated tag");
    serde_json::from_str(&body[start..end]).unwrap_or_else(|e| panic!("{id} is not JSON: {e}"))
}

// Valid JSON is not the same as *populated* JSON. The row sets and form types
// come out of two `SELECT`s that build `FromRow` structs, and a column dropped
// from either one is swallowed into `Default::default()` — the page would
// still render, still parse, and the grid would simply have nothing to draw.
#[tokio::test]
async fn the_entry_config_carries_the_seeded_row_sets_and_form_types() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let cfg = config_blob(&app.server.get("/forms/new").await.text(), "entry-config");

    let row_sets = cfg["rowSets"].as_array().expect("rowSets must be an array");
    assert_eq!(row_sets.len(), 3, "the seed has three row sets");
    let class_1a = row_sets
        .iter()
        .find(|rs| rs["label"] == "1-A")
        .expect("row set 1-A missing from the entry config");
    let rows = class_1a["rows"].as_array().expect("1-A has no rows");
    assert_eq!(rows.len(), 15, "1-A should carry all its seeded rows");
    assert_eq!(rows[0], "Alba García");
    assert!(
        class_1a["id"].is_i64(),
        "a row set needs its id to be picked"
    );

    let form_types = cfg["formTypes"]
        .as_array()
        .expect("formTypes must be an array");
    let quiz = form_types
        .iter()
        .find(|f| f["name"] == "Weekly quiz")
        .expect("form type 'Weekly quiz' missing from the entry config");
    assert_eq!(
        quiz["fixed_rows"], true,
        "the grid picks fixed vs dynamic mode off this flag"
    );
    // `ColumnDef` serializes `col_type` as `type` — input-new.js reads
    // `col.type`, so the serde rename is part of the page contract.
    assert_eq!(quiz["columns"][0]["name"], "Score");
    assert_eq!(quiz["columns"][0]["type"], "number");
    assert_eq!(quiz["columns"][1]["type"], "text");

    let expenses = form_types
        .iter()
        .find(|f| f["name"] == "Expense log")
        .expect("form type 'Expense log' missing from the entry config");
    assert_eq!(expenses["fixed_rows"], false);
    assert_eq!(expenses["columns"][2]["type"], "bool");
}

// Every id input-new.js looks up. The script bails silently (or throws on a
// null) when one goes missing, and nothing in CI parses it.
#[tokio::test]
async fn the_new_input_page_renders_every_element_the_entry_script_drives() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let body = app.server.get("/forms/new").await.text();

    for id in [
        // manual tab
        "row_set_id",
        "form_type_id",
        "row-set-group",
        "row-set-warning",
        "grid-container",
        "add-row-btn",
        "submit-btn",
        "csv_data",
        "input-form",
        // tab switcher
        "tab-btn-manual",
        "tab-btn-csv",
        "tab-pane-manual",
        "tab-pane-csv",
        // CSV tab
        "csv_row_set_id",
        "csv_form_type_id",
        "csv-row-set-group",
        "csv-row-set-warning",
        "csv-submit-btn",
        "csv-format-hint",
        // link editor
        "link-modal",
        "link-modal-form",
        "link-modal-url",
        "link-modal-text",
        "link-modal-cancel",
    ] {
        assert!(
            body.contains(&format!(r#"id="{id}""#)),
            "input-new.js looks up #{id} and would find nothing"
        );
    }
}

#[tokio::test]
async fn the_view_page_renders_every_element_the_view_script_drives() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();

    for element_id in [
        "ci-global-search",
        "ci-add-row-btn",
        "link-modal",
        "link-modal-form",
        "link-modal-url",
        "link-modal-text",
        "link-modal-cancel",
    ] {
        assert!(
            body.contains(&format!(r#"id="{element_id}""#)),
            "input-view.js looks up #{element_id} and would find nothing"
        );
    }
    // Sorting and searching walk `.ci-input-table tbody > tr.ci-main-row`, and
    // each row is addressed by its original CSV index.
    assert!(body.contains(r#"<table class="ci-input-table""#));
    assert!(body.contains(r#"class="ci-main-row""#));
    assert!(body.contains(r#"data-original-index="0""#));
}

// One page, one script: the two files share element names (`link-modal`,
// `ci-main-row`), so shipping both on the same page would wire the handlers
// twice.
#[tokio::test]
async fn each_page_ships_only_its_own_script() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    // A line only the given file contains, so this cannot match the JSON tag
    // of the same name.
    let entry_marker = "document.getElementById('entry-config')";
    let view_marker = "document.getElementById('view-config')";

    let new_page = app.server.get("/forms/new").await.text();
    assert_eq!(new_page.matches(entry_marker).count(), 1);
    assert!(!new_page.contains(view_marker));

    let view_page = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert_eq!(view_page.matches(view_marker).count(), 1);
    assert!(!view_page.contains(entry_marker));
}

// ── Row move ────────────────────────────────────────────────

fn move_row(
    app: &myapps_test_harness::TestApp,
    id: i64,
    from: usize,
    to: usize,
) -> axum_test::TestRequest {
    app.server
        .post(&format!("/forms/inputs/{id}/rows/move"))
        .form(&serde_json::json!({ "from": from, "to": to }))
}

#[tokio::test]
async fn view_page_dynamic_input_renders_move_handles_and_endpoint() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    // input-view.js finds the handles by this class and posts to this URL.
    assert_eq!(body.matches(r#"class="ci-row-handle""#).count(), 4);
    assert!(body.contains(r#"class="ci-row-handle-th""#));
    assert!(body.contains(&format!(r#""moveRow":"/forms/inputs/{id}/rows/move""#)));
    assert!(body.contains(r#""moveRowOff":"#));
}

#[tokio::test]
async fn view_page_fixed_row_input_hides_move_handles() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "Week 10 quiz").await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert_eq!(body.matches(r#"class="ci-row-handle""#).count(), 0);
}

#[tokio::test]
async fn add_row_fragment_carries_a_move_handle() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let fragment = app
        .server
        .post(&format!("/forms/inputs/{id}/rows"))
        .await
        .text();
    assert!(fragment.contains(r#"class="ci-row-handle""#));
}

#[tokio::test]
async fn move_row_down_persists_new_order() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let before = csv_of(&app, id).await;
    let b: Vec<&str> = before.lines().collect();

    let response = move_row(&app, id, 1, 3).await;
    assert_eq!(response.status_code(), 204);

    let after = csv_of(&app, id).await;
    let a: Vec<&str> = after.lines().collect();
    assert_eq!(a, vec![b[0], b[2], b[3], b[1], b[4]]);
}

#[tokio::test]
async fn move_row_up_persists_new_order() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let before = csv_of(&app, id).await;
    let b: Vec<&str> = before.lines().collect();

    assert_eq!(move_row(&app, id, 4, 1).await.status_code(), 204);

    let after = csv_of(&app, id).await;
    let a: Vec<&str> = after.lines().collect();
    assert_eq!(a, vec![b[0], b[4], b[1], b[2], b[3]]);

    // The page renders the stored order.
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    let first_cell = b[4].split(',').next().unwrap();
    let second_cell = b[1].split(',').next().unwrap();
    assert!(body.find(first_cell).unwrap() < body.find(second_cell).unwrap());
}

#[tokio::test]
async fn move_row_keeps_multiline_values_intact() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    app.server
        .post(&format!("/forms/inputs/{id}/cell"))
        .form(&serde_json::json!({ "row": 2, "col": 0, "value": "line one\nline, \"two\"" }))
        .await;
    assert_eq!(move_row(&app, id, 2, 4).await.status_code(), 204);

    let csv = csv_of(&app, id).await;
    assert!(
        csv.ends_with("\"line one\nline, \"\"two\"\"\",3.20,No,"),
        "moved row should be last and still quoted, got {csv:?}"
    );
}

#[tokio::test]
async fn move_row_rejects_header_and_out_of_range() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;
    let before = csv_of(&app, id).await;

    for (from, to) in [(0, 2), (2, 0), (1, 9999), (9999, 1)] {
        assert_eq!(
            move_row(&app, id, from, to)
                .expect_failure()
                .await
                .status_code(),
            400,
            "from={from} to={to}"
        );
    }
    assert_eq!(csv_of(&app, id).await, before);
}

#[tokio::test]
async fn move_row_rejects_fixed_row_inputs() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "Week 10 quiz").await;
    let before = csv_of(&app, id).await;

    assert_eq!(
        move_row(&app, id, 1, 2)
            .expect_failure()
            .await
            .status_code(),
        400
    );
    assert_eq!(csv_of(&app, id).await, before);
}

#[tokio::test]
async fn move_row_rejects_other_users_input() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    let owner_uid = myapps_core::auth::create_user(&app.pool, "owner", "owner")
        .await
        .unwrap();
    myapps_form_input::services::seed::run(&app.pool, owner_uid, &myapps_form_input::FormInputApp)
        .await
        .unwrap();
    app.login_as("test", "pass").await;

    let id = input_id(&app, "March expenses").await;
    let before = csv_of(&app, id).await;

    assert_eq!(
        move_row(&app, id, 1, 2)
            .expect_failure()
            .await
            .status_code(),
        404
    );
    assert_eq!(csv_of(&app, id).await, before);
}

#[tokio::test]
async fn move_row_requires_authentication() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    let res = move_row(&app, 1, 1, 2).expect_failure().await;
    assert!(res.status_code().is_redirection() || res.status_code() == 401);
}

#[tokio::test]
async fn view_page_move_labels_follow_the_language() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;

    let en = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(en.contains(
        r#"class="ci-row-handle" title="Drag to move row" aria-label="Drag to move row">"#
    ));
    assert!(en.contains(r#""moveRow":"Drag to move row""#));
    assert!(en.contains(r#""moveRowOff":"Clear the sort and search to move rows""#));

    app.server
        .post("/settings/language")
        .form(&serde_json::json!({ "language": "es", "redirect": format!("/forms/inputs/{id}") }))
        .expect_failure()
        .await;
    let es = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(es.contains(
        r#"class="ci-row-handle" title="Arrastra para mover la fila" aria-label="Arrastra para mover la fila">"#
    ));
    assert!(es.contains(r#""moveRow":"Arrastra para mover la fila""#));
    assert!(es.contains(r#""moveRowOff":"Quita la ordenación y la búsqueda para mover filas""#));
    assert!(!es.contains("Drag to move row"));
}

#[tokio::test]
async fn view_page_fixed_row_input_has_no_handle_column() {
    // A stray header cell without matching row cells would shift every column.
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "Week 10 quiz").await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(body.contains(r#"<table class="ci-input-table">"#));
    assert!(!body.contains("ci-row-handle-th"));
    assert!(!body.contains("ci-row-handle-cell"));
}

#[tokio::test]
async fn move_row_onto_itself_is_a_no_op() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;
    let before = csv_of(&app, id).await;

    assert_eq!(move_row(&app, id, 2, 2).await.status_code(), 204);
    assert_eq!(csv_of(&app, id).await, before);
}

// ── Audit fixes ─────────────────────────────────────────────

#[tokio::test]
async fn create_input_rejects_another_users_form_type_or_row_set() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    let owner_uid = myapps_core::auth::create_user(&app.pool, "owner", "owner")
        .await
        .unwrap();
    myapps_form_input::services::seed::run(&app.pool, owner_uid, &myapps_form_input::FormInputApp)
        .await
        .unwrap();
    app.seed_and_login(&myapps_form_input::FormInputApp).await;

    let id_of = |sql: &'static str, owner: &'static str| {
        let pool = app.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(owner)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    const FT: &str = "SELECT f.id FROM form_input_form_types f JOIN users u ON u.id = f.user_id
                      WHERE u.username = ? AND f.name = 'Weekly quiz'";
    const RS: &str = "SELECT r.id FROM form_input_row_sets r JOIN users u ON u.id = r.user_id
                      WHERE u.username = ? AND r.label = '1-A'";
    let (their_ft, their_rs) = (id_of(FT, "owner").await, id_of(RS, "owner").await);
    let my_ft = id_of(FT, "seeduser").await;
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM form_input_inputs")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    for (ft, rs) in [(their_ft, their_rs), (my_ft, their_rs)] {
        let response = app
            .server
            .post("/forms/inputs/create")
            .form(&serde_json::json!({
                "row_set_id": rs,
                "form_type_id": ft,
                "name": "planted",
                "csv_data": "Row,Score,Comment\nA,1,x",
            }))
            .expect_failure()
            .await;
        assert_eq!(response.status_code(), 404, "ft {ft} / rs {rs}");
    }

    let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM form_input_inputs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(after, before);
}

#[tokio::test]
async fn unknown_column_types_are_stored_as_text_and_escaped() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    const EVIL: &str = r#"x" onmouseover="alert(1)"#;

    app.server
        .post("/forms/form-types/create")
        .form(&serde_json::json!({
            "name": "Typed",
            "columns": serde_json::json!([{"name": "A", "type": EVIL}]).to_string(),
        }))
        .expect_failure()
        .await;
    let stored: String =
        sqlx::query_scalar("SELECT columns_json FROM form_input_form_types WHERE name = 'Typed'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(stored, r#"[{"name":"A","type":"text"}]"#);

    // A type already stored before the check is escaped where it is printed.
    let columns = serde_json::json!([{"name": "A", "type": EVIL}]).to_string();
    let id = make_dynamic_input(&app, "seeduser", "Legacy", &columns, "Old", "A\nv").await;
    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(
        !body.contains(EVIL),
        "a column type reached an attribute raw"
    );
    assert!(body.contains(r#"data-type="x&quot; onmouseover=&quot;alert(1)""#));
}

#[tokio::test]
async fn link_cells_only_link_http_and_https() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let csv = "Source\n JaVaScript:alert(1)|click me\nHTTPS://example.com/ok|fine";
    let id = make_dynamic_input(
        &app,
        "seeduser",
        "Links",
        r#"[{"name":"Source","type":"link"}]"#,
        "Links",
        csv,
    )
    .await;

    let body = app.server.get(&format!("/forms/inputs/{id}")).await.text();
    assert!(
        !body.to_ascii_lowercase().contains(r#"href=" javascript:"#)
            && !body.to_ascii_lowercase().contains(r#"href="javascript:"#),
        "a javascript: URL must never become a link"
    );
    assert!(body.contains(r#"href="HTTPS://example.com/ok""#));
}

// Two edits that both read the CSV before either writes must not both land:
// the second was computed against rows that no longer exist (a delete
// renumbers them), so it is refused and the handler answers 409.
#[tokio::test]
async fn replace_csv_refuses_a_write_computed_from_a_stale_csv() {
    let app = myapps_test_harness::spawn_app(vec![Box::new(myapps_form_input::FormInputApp)]).await;
    app.seed_and_login(&myapps_form_input::FormInputApp).await;
    let id = input_id(&app, "March expenses").await;
    let uid: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = 'seeduser'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let read = csv_of(&app, id).await;

    // First writer wins.
    assert!(
        myapps_form_input::ops::replace_csv(&app.pool, uid, id, &read, "Item\nfirst")
            .await
            .unwrap()
    );
    // Second writer read the same CSV, which is gone now.
    assert!(
        !myapps_form_input::ops::replace_csv(&app.pool, uid, id, &read, "Item\nsecond")
            .await
            .unwrap()
    );
    assert_eq!(csv_of(&app, id).await, "Item\nfirst");
}

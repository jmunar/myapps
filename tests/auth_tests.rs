mod harness;

#[tokio::test]
async fn unauthenticated_request_redirects_to_login() {
    let app = harness::spawn_app().await;
    let response = app.server.get("/").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn login_page_renders() {
    let app = harness::spawn_app().await;
    let response = app.server.get("/login").await;
    let body = response.text();
    assert!(body.contains("MyApps"));
    assert!(body.contains(r#"name="username""#));
    assert!(body.contains(r#"name="password""#));
}

#[tokio::test]
async fn login_with_valid_credentials_redirects() {
    let app = harness::spawn_app().await;
    myapps_core::auth::create_user(&app.pool, "test", "pass")
        .await
        .unwrap();

    let response = app
        .server
        .post("/login")
        .form(&serde_json::json!({"username": "test", "password": "pass"}))
        .expect_failure()
        .await;

    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn login_with_wrong_password_shows_error() {
    let app = harness::spawn_app().await;
    myapps_core::auth::create_user(&app.pool, "test", "pass")
        .await
        .unwrap();

    let response = app
        .server
        .post("/login")
        .form(&serde_json::json!({"username": "test", "password": "wrong"}))
        .await;

    let body = response.text();
    assert!(body.contains("Invalid credentials"));
}

#[tokio::test]
async fn authenticated_user_sees_launcher() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/").await;
    let body = response.text();
    assert!(body.contains("LeanFin"));
}

#[tokio::test]
async fn logout_clears_session() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    // Logout (redirects)
    app.server.get("/logout").expect_failure().await;

    // Protected route should redirect to login again
    let response = app.server.get("/").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

// --- Launcher app visibility tests (FEAT-26) ---

#[tokio::test]
async fn launcher_shows_all_three_apps_by_default() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/").await;
    let body = response.text();
    assert!(body.contains("LeanFin"));
    assert!(body.contains("MindFlow"));
    assert!(body.contains("VoiceToText"));
}

#[tokio::test]
async fn launcher_has_config_button() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/").await;
    let body = response.text();
    assert!(body.contains("launcher-edit-btn"));
    assert!(body.contains(r#"hx-get="/launcher/edit""#));
}

#[tokio::test]
async fn edit_mode_shows_all_apps_with_toggle_buttons() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/launcher/edit").await;
    let body = response.text();
    assert!(body.contains("LeanFin"));
    assert!(body.contains("MindFlow"));
    assert!(body.contains("VoiceToText"));
    assert!(body.contains("launcher-toggle"));
    assert!(body.contains("Drag ⠿ to reorder"));
}

#[tokio::test]
async fn edit_mode_has_done_button() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/launcher/edit").await;
    let body = response.text();
    assert!(body.contains("launcher-done-btn"));
    assert!(body.contains(r#"hx-get="/launcher/grid""#));
    assert!(body.contains("Done"));
}

#[tokio::test]
async fn hiding_app_removes_it_from_launcher() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    // Hide LeanFin
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "leanfin", "visible": "0"}))
        .await;

    // Launcher should no longer show LeanFin
    let response = app.server.get("/").await;
    let body = response.text();
    assert!(
        !body.contains("launcher-card\" "),
        "LeanFin card should not appear as visible link"
    );
    assert!(body.contains("MindFlow"));
    assert!(body.contains("VoiceToText"));
    // LeanFin should not appear as a clickable launcher card
    assert!(!body.contains(r#"href="/leanfin""#));
}

#[tokio::test]
async fn hiding_all_apps_shows_empty_state() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    // Hide all apps
    // Derived from the registry rather than hardcoded, so registering a new
    // app cannot silently break the assertions below.
    for app_instance in myapps::all_app_instances() {
        app.server
            .post("/launcher/visibility")
            .form(&serde_json::json!({"app_key": app_instance.info().key, "visible": "0"}))
            .await;
    }

    let response = app.server.get("/").await;
    let body = response.text();
    assert!(body.contains("No apps visible"));
}

#[tokio::test]
async fn invalid_app_key_is_ignored() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    // POST with a bogus app_key should not error
    let response = app
        .server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "nonexistent", "visible": "0"}))
        .await;

    // Should still return the edit mode view successfully
    let body = response.text();
    assert!(body.contains("LeanFin"));
    assert!(body.contains("Drag ⠿ to reorder"));
}

#[tokio::test]
async fn edit_mode_shows_hidden_apps_with_hidden_class() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    // Hide MindFlow
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "mindflow", "visible": "0"}))
        .await;

    let response = app.server.get("/launcher/edit").await;
    let body = response.text();
    // MindFlow card should have the "hidden" class
    assert!(body.contains(r#"launcher-card-edit hidden"#));
    // LeanFin card should NOT have the "hidden" class
    assert!(body.contains(r#"id="card-leanfin""#));
    assert!(body.contains(r#"id="card-mindflow""#));
}

#[tokio::test]
async fn grid_fragment_returns_normal_mode() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/launcher/grid").await;
    let body = response.text();
    // Normal mode header with config button, not edit mode
    assert!(body.contains("launcher-edit-btn"));
    assert!(body.contains("Choose an application"));
    assert!(!body.contains("Toggle app visibility"));
}

#[tokio::test]
async fn rehiding_then_showing_app_restores_visibility() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    // Hide LeanFin
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "leanfin", "visible": "0"}))
        .await;

    // Show LeanFin again
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "leanfin", "visible": "1"}))
        .await;

    let response = app.server.get("/").await;
    let body = response.text();
    assert!(body.contains(r#"href="/leanfin""#));
}

// --- DEPLOY_APPS subset tests (FEAT-33) ---

#[tokio::test]
async fn deploy_apps_none_shows_all_apps_in_launcher() {
    let app = harness::spawn_app_with_deploy_apps(None).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("LeanFin"));
    assert!(body.contains("MindFlow"));
    assert!(body.contains("VoiceToText"));
    assert!(body.contains("Forms"));
}

#[tokio::test]
async fn deploy_apps_subset_only_shows_selected_apps_in_launcher() {
    let app =
        harness::spawn_app_with_deploy_apps(Some(vec!["leanfin".into(), "mindflow".into()])).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("LeanFin"));
    assert!(body.contains("MindFlow"));
    assert!(!body.contains("VoiceToText"));
    assert!(!body.contains("Forms"));
}

#[tokio::test]
async fn deploy_apps_subset_excluded_app_route_returns_404() {
    let app = harness::spawn_app_with_deploy_apps(Some(vec!["leanfin".into()])).await;
    app.login_as("test", "pass").await;

    // LeanFin is deployed — should be reachable
    let response = app.server.get("/leanfin").await;
    assert_eq!(response.status_code(), 200);

    // MindFlow is NOT deployed — should 404
    let response = app.server.get("/mindflow").expect_failure().await;
    assert_eq!(response.status_code(), 404);

    // VoiceToText is NOT deployed — should 404
    let response = app.server.get("/voice").expect_failure().await;
    assert_eq!(response.status_code(), 404);

    // FormInput is NOT deployed — should 404
    let response = app.server.get("/forms").expect_failure().await;
    assert_eq!(response.status_code(), 404);
}

#[tokio::test]
async fn deploy_apps_single_app_only_mounts_that_app() {
    let app = harness::spawn_app_with_deploy_apps(Some(vec!["form_input".into()])).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("Forms"));
    assert!(!body.contains("LeanFin"));
    assert!(!body.contains("MindFlow"));
    assert!(!body.contains("VoiceToText"));

    // Forms route works
    let response = app.server.get("/forms").await;
    assert_eq!(response.status_code(), 200);

    // Others 404
    let response = app.server.get("/leanfin").expect_failure().await;
    assert_eq!(response.status_code(), 404);
}

#[tokio::test]
async fn deploy_apps_edit_mode_only_shows_deployed_apps() {
    let app =
        harness::spawn_app_with_deploy_apps(Some(vec!["leanfin".into(), "mindflow".into()])).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/launcher/edit").await.text();
    assert!(body.contains("LeanFin"));
    assert!(body.contains("MindFlow"));
    assert!(!body.contains("VoiceToText"));
    assert!(!body.contains("Forms"));
}

#[tokio::test]
async fn deploy_apps_empty_vec_shows_no_apps() {
    let app = harness::spawn_app_with_deploy_apps(Some(vec![])).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("No apps visible"));
    assert!(!body.contains("LeanFin"));
    assert!(!body.contains("MindFlow"));
}

#[tokio::test]
async fn deploy_apps_visibility_toggle_only_applies_to_deployed_apps() {
    let app =
        harness::spawn_app_with_deploy_apps(Some(vec!["leanfin".into(), "mindflow".into()])).await;
    app.login_as("test", "pass").await;

    // Hiding a non-deployed app key should be ignored
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "voice_to_text", "visible": "0"}))
        .await;

    // Launcher should still show the two deployed apps
    let body = app.server.get("/").await.text();
    assert!(body.contains("LeanFin"));
    assert!(body.contains("MindFlow"));
    assert!(!body.contains("VoiceToText"));
}

// --- Language settings tests ---

#[tokio::test]
async fn set_language_redirects() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let response = app
        .server
        .post("/settings/language")
        .form(&serde_json::json!({"language": "es", "redirect": "/"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn set_language_persists_in_db() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    app.server
        .post("/settings/language")
        .form(&serde_json::json!({"language": "es", "redirect": "/"}))
        .expect_failure()
        .await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let (lang,): (String,) = sqlx::query_as("SELECT language FROM user_settings WHERE user_id = ?")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(lang, "es");
}

#[tokio::test]
async fn set_language_requires_authentication() {
    let app = harness::spawn_app().await;
    let response = app
        .server
        .post("/settings/language")
        .form(&serde_json::json!({"language": "es"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);
}

// --- Invite tests ---

#[tokio::test]
async fn invite_page_renders_for_valid_token() {
    let app = harness::spawn_app().await;
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    let response = app.server.get(&format!("/invite/{token}")).await;
    let body = response.text();
    assert!(body.contains("<!DOCTYPE html>"));
    assert!(body.contains(r#"name="username""#));
    assert!(body.contains(r#"name="password""#));
    assert!(body.contains(r#"name="confirm_password""#));
}

#[tokio::test]
async fn invite_page_shows_error_for_invalid_token() {
    let app = harness::spawn_app().await;

    let response = app.server.get("/invite/bogus_token_123").await;
    let body = response.text();
    // Should show error, not a form
    assert!(!body.contains(r#"name="username""#));
    assert!(body.contains("login"));
}

#[tokio::test]
async fn invite_registration_creates_user_and_logs_in() {
    let app = harness::spawn_app().await;
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    let response = app
        .server
        .post(&format!("/invite/{token}"))
        .form(&serde_json::json!({
            "username": "newuser",
            "password": "secret123",
            "confirm_password": "secret123",
        }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);

    // Should now be logged in — can access protected route
    let launcher = app.server.get("/").await;
    let body = launcher.text();
    assert!(body.contains("LeanFin") || body.contains("Choose an application"));
}

#[tokio::test]
async fn invite_registration_password_mismatch_shows_error() {
    let app = harness::spawn_app().await;
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    let response = app
        .server
        .post(&format!("/invite/{token}"))
        .form(&serde_json::json!({
            "username": "newuser",
            "password": "secret123",
            "confirm_password": "different",
        }))
        .await;
    let body = response.text();
    // Should re-render form with error
    assert!(body.contains(r#"name="username""#));
    assert!(body.contains("color:var(--danger)") || body.contains("mismatch"));
}

#[tokio::test]
async fn invite_token_cannot_be_reused() {
    let app = harness::spawn_app().await;
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    // Use the invite
    app.server
        .post(&format!("/invite/{token}"))
        .form(&serde_json::json!({
            "username": "user1",
            "password": "pass",
            "confirm_password": "pass",
        }))
        .expect_failure()
        .await;

    // Try to access the invite page again
    let response = app.server.get(&format!("/invite/{token}")).await;
    let body = response.text();
    // Should show error, not the registration form
    assert!(!body.contains(r#"name="confirm_password""#));
}

#[tokio::test]
async fn invite_claim_succeeds_only_once_when_raced() {
    let app = harness::spawn_app().await;
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    let (a, b) = tokio::join!(
        myapps_core::auth::claim_invite(&app.pool, &token),
        myapps_core::auth::claim_invite(&app.pool, &token),
    );
    assert_eq!(
        [a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(),
        1,
        "exactly one claim must win"
    );
}

#[tokio::test]
async fn invite_stays_usable_when_username_is_taken() {
    let app = harness::spawn_app().await;
    myapps_core::auth::create_user(&app.pool, "taken", "pw")
        .await
        .unwrap();
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    let response = app
        .server
        .post(&format!("/invite/{token}"))
        .form(&serde_json::json!({
            "username": "taken",
            "password": "pw",
            "confirm_password": "pw",
        }))
        .await;
    assert!(response.text().contains(r#"name="confirm_password""#));

    let page = app.server.get(&format!("/invite/{token}")).await;
    assert!(page.text().contains(r#"name="confirm_password""#));
}

// --- Stylesheet link tests (BUG-54) ---

#[tokio::test]
async fn login_page_links_core_css() {
    let app = harness::spawn_app().await;
    let response = app.server.get("/login").await;
    let body = response.text();
    assert!(body.contains(r#"href="/static/core.css""#));
}

#[tokio::test]
async fn invite_page_links_core_css() {
    let app = harness::spawn_app().await;
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    let response = app.server.get(&format!("/invite/{token}")).await;
    let body = response.text();
    assert!(body.contains(r#"href="/static/core.css""#));
}

#[tokio::test]
async fn invite_page_has_language_toggle() {
    let app = harness::spawn_app().await;
    let token = myapps_core::auth::create_invite(&app.pool).await.unwrap();

    let response = app.server.get(&format!("/invite/{token}")).await;
    let body = response.text();
    assert!(body.contains("Español") || body.contains("English"));
}

// --- External app tests (FEAT-75) ---

fn test_external_apps() -> Vec<myapps_core::config::ExternalApp> {
    vec![
        myapps_core::config::ExternalApp {
            key: "vault".into(),
            name: "Vaultwarden".into(),
            description: "Password manager".into(),
            icon: "🔐".into(),
            url: "https://vault.example.com".into(),
        },
        myapps_core::config::ExternalApp {
            key: "cockpit".into(),
            name: "Cockpit".into(),
            description: "Server management".into(),
            icon: "🖥️".into(),
            url: "https://cockpit.example.com:9090".into(),
        },
    ]
}

#[tokio::test]
async fn external_apps_appear_on_launcher() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("Vaultwarden"));
    assert!(body.contains("Cockpit"));
    assert!(body.contains("Password manager"));
    assert!(body.contains("Server management"));
}

#[tokio::test]
async fn external_app_cards_open_in_new_tab() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains(r#"href="https://vault.example.com""#));
    assert!(body.contains(r#"target="_blank""#));
    assert!(body.contains(r#"rel="noopener noreferrer""#));
}

#[tokio::test]
async fn external_app_cards_have_external_badge() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("external-badge"));
    assert!(body.contains("launcher-card-external"));
}

#[tokio::test]
async fn external_apps_appear_in_edit_mode() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/launcher/edit").await.text();
    assert!(body.contains("Vaultwarden"));
    assert!(body.contains("Cockpit"));
    assert!(body.contains(r#"id="card-vault""#));
    assert!(body.contains(r#"id="card-cockpit""#));
    assert!(body.contains("launcher-toggle"));
}

#[tokio::test]
async fn hiding_external_app_removes_it_from_launcher() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    // Hide Vaultwarden
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "vault", "visible": "0"}))
        .await;

    // Launcher should not show Vaultwarden
    let body = app.server.get("/").await.text();
    assert!(!body.contains("Vaultwarden"));
    assert!(body.contains("Cockpit"));
}

#[tokio::test]
async fn showing_hidden_external_app_restores_it() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    // Hide then show
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "vault", "visible": "0"}))
        .await;
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "vault", "visible": "1"}))
        .await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("Vaultwarden"));
    assert!(body.contains(r#"href="https://vault.example.com""#));
}

#[tokio::test]
async fn no_external_apps_configured_shows_normal_launcher() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(!body.contains("launcher-card-external"));
    assert!(!body.contains("external-badge"));
    assert!(body.contains("LeanFin"));
}

#[tokio::test]
async fn edit_mode_shows_hidden_external_app_with_hidden_class() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    // Hide Vaultwarden
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({"app_key": "vault", "visible": "0"}))
        .await;

    let body = app.server.get("/launcher/edit").await.text();
    // Vault card should have the "hidden" class
    assert!(body.contains(r#"launcher-card-edit launcher-card-external hidden"#));
    // Cockpit should still be visible (no hidden class)
    assert!(body.contains(r#"id="card-cockpit""#));
    assert!(body.contains(r#"id="card-vault""#));
}

#[tokio::test]
async fn grid_fragment_includes_external_apps() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/launcher/grid").await.text();
    assert!(body.contains("Vaultwarden"));
    assert!(body.contains("Cockpit"));
    assert!(body.contains("launcher-card-external"));
}

#[tokio::test]
async fn hiding_all_internal_and_external_apps_shows_empty_state() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    // Hide all internal apps
    // Derived from the registry rather than hardcoded, so registering a new
    // app cannot silently break the assertions below.
    for app_instance in myapps::all_app_instances() {
        app.server
            .post("/launcher/visibility")
            .form(&serde_json::json!({"app_key": app_instance.info().key, "visible": "0"}))
            .await;
    }
    // Hide all external apps
    for key in &["vault", "cockpit"] {
        app.server
            .post("/launcher/visibility")
            .form(&serde_json::json!({"app_key": key, "visible": "0"}))
            .await;
    }

    let body = app.server.get("/").await.text();
    assert!(body.contains("No apps visible"));
}

#[tokio::test]
async fn hiding_all_internal_but_not_external_does_not_show_empty_state() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    // Hide all internal apps only
    // Derived from the registry rather than hardcoded, so registering a new
    // app cannot silently break the assertions below.
    for app_instance in myapps::all_app_instances() {
        app.server
            .post("/launcher/visibility")
            .form(&serde_json::json!({"app_key": app_instance.info().key, "visible": "0"}))
            .await;
    }

    let body = app.server.get("/").await.text();
    // External apps still visible, so no empty state
    assert!(!body.contains("No apps visible"));
    assert!(body.contains("Vaultwarden"));
    assert!(body.contains("Cockpit"));
}

// --- Version footer tests (FEAT-75) ---

#[tokio::test]
async fn version_footer_shown_when_version_set() {
    let app = harness::spawn_app_with_version("1.2.3", "").await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("version-footer"));
    assert!(body.contains("v1.2.3"));
}

#[tokio::test]
async fn version_footer_includes_build_timestamp() {
    let app = harness::spawn_app_with_version("1.2.3", "2025-01-15 10:30").await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(body.contains("v1.2.3"));
    assert!(body.contains("2025-01-15 10:30"));
}

#[tokio::test]
async fn version_footer_hidden_when_version_empty() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/").await.text();
    assert!(!body.contains("version-footer"));
}

// --- SSO authentication tests (FEAT-77) ---

#[tokio::test]
async fn sso_login_page_redirects_to_root() {
    let app = harness::spawn_app_with_sso().await;

    let response = app.server.get("/login").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn sso_login_submit_redirects_to_root() {
    let app = harness::spawn_app_with_sso().await;

    let response = app
        .server
        .post("/login")
        .form(&serde_json::json!({"username": "test", "password": "pass"}))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn sso_header_authenticates_user() {
    let app = harness::spawn_app_with_sso().await;

    let response = app
        .server
        .get("/")
        .add_header("remote-user", "testuser")
        .await;
    assert_eq!(response.status_code(), 200);

    let body = response.text();
    assert!(body.contains("LeanFin") || body.contains("Choose an application"));
}

#[tokio::test]
async fn sso_header_auto_creates_user() {
    let app = harness::spawn_app_with_sso().await;

    // Access a protected route with an SSO header for a user that doesn't exist yet
    let response = app
        .server
        .get("/")
        .add_header("remote-user", "newuser")
        .await;
    assert_eq!(response.status_code(), 200);

    // Verify the user was created in the database
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users WHERE username = 'newuser'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn sso_missing_header_falls_back_to_cookie_auth() {
    let app = harness::spawn_app_with_sso().await;

    // Without the SSO header and without a session cookie, should redirect to login
    let response = app.server.get("/").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

// ── Launcher order ──────────────────────────────────────────

/// The `href`s of the launcher's cards, in page order.
fn card_order(body: &str) -> Vec<&str> {
    body.split("<a href=\"")
        .skip(1)
        .filter_map(|rest| {
            let (href, tail) = rest.split_once('"')?;
            let tag = &tail[..tail.find('>')?];
            tag.contains(r#"class="launcher-card"#).then_some(href)
        })
        .collect()
}

fn position(order: &[&str], prefix: &str) -> usize {
    order
        .iter()
        .position(|h| h.starts_with(prefix))
        .unwrap_or_else(|| panic!("{prefix} not on the launcher: {order:?}"))
}

#[tokio::test]
async fn saved_order_puts_the_cards_in_that_order() {
    let app = harness::spawn_app_with_external_apps(test_external_apps()).await;
    app.login_as("test", "pass").await;

    let before = app.server.get("/").await.text();
    let before = card_order(&before);
    assert!(position(&before, "/leanfin") < position(&before, "/mindflow"));
    // External shortcuts come after the internal apps until reordered.
    assert!(position(&before, "/notes") < position(&before, "https://vault"));

    let response = app
        .server
        .post("/launcher/order")
        .form(&serde_json::json!({ "order": "vault,mindflow,leanfin" }))
        .await;
    assert_eq!(response.status_code(), 204);

    let body = app.server.get("/").await.text();
    let after = card_order(&body);
    assert_eq!(position(&after, "https://vault"), 0);
    assert_eq!(position(&after, "/mindflow"), 1);
    assert_eq!(position(&after, "/leanfin"), 2);
    // Apps left out of the saved order still show, after the saved ones.
    assert!(position(&after, "/notes") > 2);

    // Edit mode shows the same order, so a drag starts from what was seen.
    let edit = app.server.get("/launcher/edit").await.text();
    let vault = edit.find(r#"data-launcher-key="vault""#).unwrap();
    let mindflow = edit.find(r#"data-launcher-key="mindflow""#).unwrap();
    let leanfin = edit.find(r#"data-launcher-key="leanfin""#).unwrap();
    assert!(vault < mindflow && mindflow < leanfin);
}

#[tokio::test]
async fn saving_an_order_ignores_unknown_and_repeated_keys() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;
    app.server
        .post("/launcher/order")
        .form(&serde_json::json!({ "order": "nope,notes,<b>,notes,leanfin" }))
        .await;

    let keys: Vec<String> =
        sqlx::query_scalar("SELECT app_key FROM user_app_order ORDER BY position")
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(keys, ["notes", "leanfin"]);
}

#[tokio::test]
async fn launcher_order_is_per_user() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;
    app.server
        .post("/launcher/order")
        .form(&serde_json::json!({ "order": "notes" }))
        .await;
    let mine = app.server.get("/").await.text();
    assert_eq!(position(&card_order(&mine), "/notes"), 0);

    app.server.get("/logout").expect_failure().await;
    app.login_as("other", "pass").await;
    let theirs = app.server.get("/").await.text();
    assert!(position(&card_order(&theirs), "/notes") > 0);
}

#[tokio::test]
async fn saving_an_order_requires_authentication() {
    let app = harness::spawn_app().await;
    let response = app
        .server
        .post("/launcher/order")
        .form(&serde_json::json!({ "order": "notes" }))
        .expect_failure()
        .await;
    assert_eq!(response.status_code(), 303);
}

/// `launcher-order.js` finds cards and handles by these attributes and posts
/// to this route. Nothing type-checks the pairing: a rename on either side
/// breaks the drag in the browser only.
#[tokio::test]
async fn edit_mode_renders_what_the_order_script_looks_for() {
    let script = include_str!("../static/launcher-order.js");
    assert!(script.contains("[data-launcher-key]"));
    assert!(script.contains("[data-launcher-handle]"));
    assert!(script.contains("data-launcher-key"));
    assert!(script.contains("'/launcher/order'"));
    assert!(script.contains("'order='"));

    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;
    let launcher = app.server.get("/").await.text();
    assert!(
        launcher.contains(script),
        "the launcher must inline launcher-order.js"
    );

    let edit = app.server.get("/launcher/edit").await.text();
    assert!(edit.contains(r#"data-launcher-key="leanfin""#));
    assert!(edit.contains("data-launcher-handle"));
    assert!(edit.contains(r#"<button type="button" class="launcher-handle""#));
}

#[tokio::test]
async fn done_fragment_keeps_the_saved_order() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;
    app.server
        .post("/launcher/order")
        .form(&serde_json::json!({ "order": "notes,mindflow" }))
        .await;

    let fragment = app.server.get("/launcher/grid").await.text();
    assert!(!fragment.contains("<html"));
    let order = card_order(&fragment);
    assert_eq!(position(&order, "/notes"), 0);
    assert_eq!(position(&order, "/mindflow"), 1);
    assert!(position(&order, "/leanfin") > 1);
}

#[tokio::test]
async fn a_hidden_app_keeps_its_place_in_edit_mode_only() {
    let app = harness::spawn_app().await;
    app.login_as("test", "pass").await;
    app.server
        .post("/launcher/order")
        .form(&serde_json::json!({ "order": "notes,mindflow,leanfin" }))
        .await;
    app.server
        .post("/launcher/visibility")
        .form(&serde_json::json!({ "app_key": "mindflow", "visible": "0" }))
        .await;

    let body = app.server.get("/").await.text();
    let order = card_order(&body);
    assert!(!order.iter().any(|h| h.starts_with("/mindflow")));
    assert_eq!(position(&order, "/notes"), 0);
    assert_eq!(position(&order, "/leanfin"), 1);

    // Edit mode still lists it, dimmed, between its neighbours, so dragging
    // the others around does not lose its place.
    let edit = app.server.get("/launcher/edit").await.text();
    let notes = edit.find(r#"data-launcher-key="notes""#).unwrap();
    let mindflow = edit
        .find(r#"class="launcher-card launcher-card-edit hidden" id="card-mindflow" data-launcher-key="mindflow""#)
        .unwrap();
    let leanfin = edit.find(r#"data-launcher-key="leanfin""#).unwrap();
    assert!(notes < mindflow && mindflow < leanfin);
}

/// The class `launcher-order.js` puts on the card being dragged is styled in
/// core.css, and the handle opts out of touch scrolling there; both halves are
/// strings nothing else ties together.
#[tokio::test]
async fn core_css_styles_what_the_order_script_writes() {
    let script = include_str!("../static/launcher-order.js");
    assert!(script.contains("classList.add('launcher-dragging')"));
    assert!(script.contains("classList.remove('launcher-dragging')"));

    let app = harness::spawn_app().await;
    let css = app.server.get("/static/core.css").await.text();
    assert!(css.contains(".launcher-card-edit.launcher-dragging {"));
    let handle = css
        .split(".launcher-handle {")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("core.css no longer styles .launcher-handle");
    assert!(
        handle.contains("touch-action: none"),
        "a vertical drag on the handle would scroll the page instead"
    );
}

/// A shared tablet: A subscribes it, then B logs in there and subscribes it
/// again. The browser must now belong to B, or A's alerts keep landing in B's
/// session and B's never arrive.
#[tokio::test]
async fn resubscribing_a_browser_moves_it_to_the_new_user() {
    let app = harness::spawn_app().await;
    let sub = serde_json::json!({
        "endpoint": "https://push.example/tablet",
        "p256dh": "k",
        "auth": "x",
    });

    app.login_as("alice", "pw").await;
    app.server.post("/push/subscribe").json(&sub).await;
    app.login_as("bob", "pw").await;
    app.server.post("/push/subscribe").json(&sub).await;

    let owner: String = sqlx::query_scalar(
        "SELECT u.username FROM push_subscriptions s JOIN users u ON u.id = s.user_id
         WHERE s.endpoint = 'https://push.example/tablet'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(owner, "bob");
}

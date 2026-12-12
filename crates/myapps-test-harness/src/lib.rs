use axum_test::TestServer;
use myapps_core::config::ExternalApp;
use myapps_core::registry::App;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};

static DB_COUNTER: AtomicUsize = AtomicUsize::new(0);

pub struct TestApp {
    pub server: TestServer,
    pub pool: SqlitePool,
    /// Isolated on-disk scratch directory for apps that store file contents
    /// outside SQLite (FileClipboard). Removed when the `TestApp` is dropped.
    pub file_clipboard_dir: std::path::PathBuf,
}

impl Drop for TestApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.file_clipboard_dir);
    }
}

/// The handful of `Config` knobs tests actually vary. Everything else is
/// fixed by `spawn_app_with`, so the full `Config` literal is written out in
/// exactly one place in the workspace.
#[derive(Default)]
pub struct Options {
    /// Restrict the router to a subset of apps, as `DEPLOY_APPS` does. All
    /// apps are still migrated, so the tables of a hidden app still exist.
    pub deploy_apps: Option<Vec<String>>,
    /// External app shortcuts shown on the launcher.
    pub external_apps: Vec<ExternalApp>,
    pub version: String,
    pub build_timestamp: String,
    /// Trusted reverse-proxy header that stands in for a password login.
    pub auth_sso_header: Option<String>,
    /// Non-empty mounts the command bar routes. Nothing is ever sent there by
    /// `/command/execute`, which does not call the LLM.
    pub llama_server_url: String,
}

/// Spin up a fresh app instance with the given apps and an in-memory SQLite database.
/// Each call gets an isolated database, so tests don't interfere.
pub async fn spawn_app(apps: Vec<Box<dyn App>>) -> TestApp {
    spawn_app_with(apps, Options::default()).await
}

/// `spawn_app`, with the launcher/auth knobs the platform-level tests vary.
pub async fn spawn_app_with(apps: Vec<Box<dyn App>>, opts: Options) -> TestApp {
    let db_id = DB_COUNTER.fetch_add(1, Ordering::SeqCst);
    let db_url = format!("sqlite:file:test_{db_id}?mode=memory&cache=shared");

    let options = SqliteConnectOptions::from_str(&db_url)
        .unwrap()
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(3)
        .connect_with(options)
        .await
        .unwrap();

    let migrators: Vec<_> = apps.iter().map(|a| a.migrations()).collect();
    myapps_core::db::migrator(&migrators)
        .run(&pool)
        .await
        .unwrap();

    let file_clipboard_dir = std::env::temp_dir().join(format!("myapps-test-fc-{db_id}"));

    let config = myapps_core::config::Config {
        database_url: db_url.clone(),
        base_url: None,
        encryption_key: None,
        vapid_private_key: None,
        vapid_public_key: None,
        vapid_subject: None,
        bind_addr: "127.0.0.1:0".into(),
        base_path: String::new(),
        whisper_cli_path: "whisper-cli".into(),
        whisper_models_dir: "models".into(),
        file_clipboard_dir: file_clipboard_dir.to_string_lossy().into_owned(),
        file_clipboard_retention_days: 7,
        file_clipboard_max_file_bytes: 5 * 1024 * 1024,
        file_clipboard_user_quota_bytes: 20 * 1024 * 1024,
        file_clipboard_min_free_bytes: 0,
        deploy_apps: opts.deploy_apps,
        llama_server_url: opts.llama_server_url,
        seed: false,
        cleanup_inactive_days: 0,
        static_version: String::new(),
        external_apps: opts.external_apps,
        auth_sso_header: opts.auth_sso_header,
        version: opts.version,
        build_timestamp: opts.build_timestamp,
    };

    // `DEPLOY_APPS` hides an app from the router but not from the database:
    // migrations above ran for every app, so a hidden app's tables still exist.
    let apps = myapps_core::registry::deployed_app_instances(apps, &config);

    // Scoped pools and the router cover only the deployed subset.
    let all_keys: Vec<&'static str> = apps.iter().map(|a| a.info().key).collect();
    let mut app_pools: HashMap<&'static str, SqlitePool> = HashMap::new();
    for app in &apps {
        let key = app.info().key;
        let others: Vec<&str> = all_keys.iter().copied().filter(|k| *k != key).collect();
        let scoped = myapps_core::db::init_scoped(&db_url, key, &others)
            .await
            .unwrap();
        app_pools.insert(key, scoped);
    }

    let app = myapps_core::routes::build_router(pool.clone(), app_pools, config, apps);

    // An HTTP transport (over a real loopback socket) is required for WebSocket
    // upgrades to flow through axum's WebSocketUpgrade extractor; the default
    // mock transport drops the upgrade state.
    //
    // Bind to 127.0.0.2 rather than axum-test's default 127.0.0.1. An OpenShell
    // sandbox answers a metadata probe on some 127.0.0.1 port through a listener
    // the sandbox's own socket table does not show; when a test server draws that
    // port, its requests fail with `tcp connect error: Permission denied`. On
    // Linux the whole 127.0.0.0/8 block routes to `lo`, so any of these addresses
    // is an equivalent loopback and the sandbox never touches 127.0.0.2.
    //
    // No `expect_success_by_default()`: tests assert the status they expect, and
    // dozens of them deliberately exercise 4xx responses (validation errors,
    // unauthenticated requests). A default that panics on any non-2xx turns
    // those into failures in whichever test thread axum-test happens to poll.
    let server = TestServer::builder()
        .http_transport_with_ip_port(Some(std::net::Ipv4Addr::new(127, 0, 0, 2).into()), None)
        .save_cookies()
        .build(app);

    TestApp {
        server,
        pool,
        file_clipboard_dir,
    }
}

impl TestApp {
    /// Create a user and log in. The session cookie is saved automatically.
    pub async fn login_as(&self, username: &str, password: &str) {
        myapps_core::auth::create_user(&self.pool, username, password)
            .await
            .unwrap();

        self.server
            .post("/login")
            .form(&serde_json::json!({
                "username": username,
                "password": password,
            }))
            .expect_failure() // login redirects with 303
            .await;
    }

    /// Create a user, seed the given app, and log in.
    pub async fn seed_and_login(&self, app: &dyn App) {
        let user_id = myapps_core::auth::create_user(&self.pool, "seeduser", "seeduser")
            .await
            .unwrap();

        if let Some(fut) = app.seed(&self.pool, user_id) {
            fut.await.unwrap();
        }

        self.server
            .post("/login")
            .form(&serde_json::json!({
                "username": "seeduser",
                "password": "seeduser",
            }))
            .expect_failure() // login redirects with 303
            .await;
    }
}

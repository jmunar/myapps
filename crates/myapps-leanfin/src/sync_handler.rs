use axum::http::HeaderValue;
use axum::{
    Extension, Router,
    response::{Html, IntoResponse},
    routing::post,
};

use super::services::sync;
use myapps_core::auth::UserId;
use myapps_core::components::html_escape;
use myapps_core::i18n::Lang;
use myapps_core::routes::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/sync", post(trigger_sync))
}

async fn trigger_sync(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
) -> impl IntoResponse {
    let result = sync::run_for_user(&state.pool, &state.config, user_id.0).await;
    let html = render_sync_result(&result, &state.config.base_path, lang);

    // HX-Trigger tells HTMX to fire a "sync-done" event on the page,
    // which the txn-table and account-grid can listen for to refresh.
    let mut response = Html(html).into_response();
    response
        .headers_mut()
        .insert("HX-Trigger", HeaderValue::from_static("sync-done"));
    response
}

/// The sync button plus the outcome of a sync, as the `/sync` swap renders it.
pub fn render_sync_result(result: &sync::SyncResult, base: &str, lang: Lang) -> String {
    let t = super::i18n::t(lang);
    let btn = sync_button(base, lang);

    let warning_html = if result.reconciliation_warnings.is_empty() {
        String::new()
    } else {
        // Bank names and IBANs come from the provider: escape each line.
        let warnings = result
            .reconciliation_warnings
            .iter()
            .map(|w| html_escape(w))
            .collect::<Vec<_>>()
            .join("<br>");
        format!(r#"<div class="reconciliation-alert">{warnings}</div>"#)
    };

    if result.errors.is_empty() {
        let msg = if result.accounts_synced == 0 {
            t.sync_no_accounts.to_string()
        } else {
            format!(
                "Synced {} new transaction{}",
                result.total_new,
                if result.total_new == 1 { "" } else { "s" },
            )
        };
        format!(
            r##"{btn}
            <span class="sync-status sync-status-ok">{msg}</span>
            {warning_html}"##,
        )
    } else {
        // Errors can carry the provider's raw response body.
        let error_summary = result
            .errors
            .iter()
            .map(|e| html_escape(e))
            .collect::<Vec<_>>()
            .join("; ");
        let msg = if result.accounts_synced > 0 {
            format!(
                "Synced {} new, but errors: {}",
                result.total_new, error_summary,
            )
        } else {
            format!("Sync failed: {error_summary}")
        };
        format!(
            r##"{btn}
            <span class="sync-status sync-status-error">{msg}</span>
            {warning_html}"##,
        )
    }
}

/// Render the sync button HTML. Shared by the handler and the page templates.
pub fn sync_button(base: &str, lang: Lang) -> String {
    let t = super::i18n::t(lang);
    format!(
        r##"<button class="btn btn-secondary btn-sm sync-btn"
                hx-post="{base}/leanfin/sync"
                hx-target="#sync-container"
                hx-swap="innerHTML"
                hx-indicator="#sync-spinner">
            <span class="sync-icon" id="sync-spinner">&#x21bb;</span>
            {sync}
        </button>"##,
        sync = t.txn_sync,
    )
}

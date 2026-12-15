use axum::{
    Extension, Form, Router,
    extract::{Path, Query},
    response::{Html, IntoResponse, Redirect},
    routing::{get, post},
};
use chrono::NaiveDateTime;
use serde::Deserialize;

use super::dashboard::leanfin_nav;
use super::services::enable_banking;
use super::settings;
use super::sync_handler::sync_button;
use myapps_core::auth::UserId;
use myapps_core::components::html_escape;
use myapps_core::i18n::Lang;
use myapps_core::layout::render_page;
use myapps_core::routes::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/accounts", get(list_accounts))
        .route("/accounts/link", get(link_form).post(link_submit))
        .route("/accounts/callback", get(callback))
        .route("/accounts/{id}/reauth", post(reauth))
        .route("/accounts/{id}/delete", post(delete_account))
        .route("/accounts/{id}/archive", post(archive_account))
        .route("/accounts/{id}/unarchive", post(unarchive_account))
        .route(
            "/accounts/manual/new",
            get(manual_new_form).post(manual_new_submit),
        )
        .route(
            "/accounts/indexa/link",
            get(indexa_link_form).post(indexa_link_submit),
        )
        .route("/accounts/{id}/color", post(update_color))
        .route("/accounts/{id}/name", get(name_form).post(name_submit))
        .route(
            "/accounts/manual/{id}/edit",
            get(manual_edit_form).post(manual_edit_submit),
        )
        .route(
            "/accounts/manual/{id}/value",
            get(manual_value_form).post(manual_value_submit),
        )
        .route(
            "/accounts/manual/{id}/import-csv",
            get(import_csv_form).post(import_csv_submit),
        )
}

// ── List accounts ─────────────────────────────────────────────────

#[derive(Deserialize, Default)]
struct ListAccountsParams {
    show_archived: Option<String>,
    archive_error: Option<i64>,
    /// `invest` when the refusal is a tracked investment account holding a value.
    #[serde(default)]
    why: Option<String>,
}

async fn list_accounts(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Query(params): Query<ListAccountsParams>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let show_archived = params.show_archived.is_some();

    let error_banner = if params.archive_error.is_some() {
        format!(
            r#"<div class="alert alert-error">{}</div>"#,
            if params.why.as_deref() == Some("invest") {
                t.acc_archive_invest_error
            } else {
                t.acc_archive_error
            }
        )
    } else {
        String::new()
    };

    let accounts: Vec<AccountRow> = sqlx::query_as(
        "SELECT id, bank_name, iban, session_expires_at, balance_amount, balance_currency, account_type, account_name, asset_category, color, archived FROM leanfin_accounts WHERE user_id = ?",
    )
    .bind(user_id.0)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    let tracked_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT i.account_id FROM leanfin_investments i JOIN leanfin_accounts a ON a.id = i.account_id WHERE a.user_id = ?",
    )
    .bind(user_id.0)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    let tracked: std::collections::HashSet<i64> = tracked_ids.into_iter().collect();

    let today = chrono::Utc::now().naive_utc();
    let warn_threshold = today + chrono::Duration::days(14);

    let has_archived = accounts.iter().any(|a| a.archived);
    let bank_accounts: Vec<&AccountRow> = accounts
        .iter()
        .filter(|a| a.account_type == "bank" && (show_archived || !a.archived))
        .collect();
    let manual_accounts: Vec<&AccountRow> = accounts
        .iter()
        .filter(|a| a.account_type == "manual" && (show_archived || !a.archived))
        .collect();

    // Bank accounts section
    let mut bank_items = String::new();
    for a in &bank_accounts {
        let session_expires_at = a.session_expires_at;
        let expires = session_expires_at.format("%Y-%m-%d").to_string();
        let iban = html_escape(a.iban.as_deref().unwrap_or("\u{2014}"));
        let balance_html = format_balance(
            base,
            (!a.archived).then_some(a.id),
            a.balance_amount,
            a.balance_currency.as_deref(),
            lang,
        );

        if a.archived {
            bank_items.push_str(&format!(
                r#"<div class="account-item account-archived">
                    <div>
                        <div class="account-bank">{bank} <span class="archived-badge">{archived}</span></div>
                        <div class="account-iban">{iban}</div>
                        {balance_html}
                    </div>
                    <div class="account-actions">
                        <form method="POST" action="{base}/leanfin/accounts/{id}/unarchive" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon" aria-label="{unarchive}" title="{unarchive}">{unarchive_icon}</button>
                        </form>
                        <form method="POST" action="{base}/leanfin/accounts/{id}/delete"
                              onsubmit="return confirm('{delete_confirm_bank}')" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon leanfin-btn-icon-danger" aria-label="{delete}" title="{delete}">{delete_icon}</button>
                        </form>
                    </div>
                </div>"#,
                bank = html_escape(&a.bank_name),
                id = a.id,
                archived = t.acc_archived,
                unarchive = t.acc_unarchive,
                unarchive_icon = super::icons::UNARCHIVE,
                delete = t.acc_delete,
                delete_icon = super::icons::TRASH,
                delete_confirm_bank = t.acc_delete_confirm_history,
            ));
        } else {
            let is_expired = session_expires_at < today;
            let expiry_class = if is_expired {
                "expiry-expired"
            } else if session_expires_at < warn_threshold {
                "expiry-warning"
            } else {
                "expiry-ok"
            };
            let expiry_label = if is_expired {
                t.acc_expired
            } else {
                t.acc_active
            };

            let reauth_btn = if is_expired || session_expires_at < warn_threshold {
                format!(
                    r#"<form method="POST" action="{base}/leanfin/accounts/{}/reauth" style="display:inline">
                        <button type="submit" class="leanfin-btn-icon" aria-label="{reauthorize}" title="{reauthorize}">{reauth_icon}</button>
                    </form>"#,
                    a.id,
                    reauthorize = t.acc_reauthorize,
                    reauth_icon = super::icons::UNLOCK,
                )
            } else {
                String::new()
            };

            let color_val = a.color.as_deref().unwrap_or("#6B6B6B");
            let name_field = name_field(base, a.id, &account_display_name(a), lang);
            bank_items.push_str(&format!(
                r##"<div class="account-item" style="--account-color:{color_val}">
                    <div class="account-color-stripe"></div>
                    <div style="flex:1">
                        {name_field}
                        <div class="account-iban">{iban}</div>
                        {balance_html}
                    </div>
                    <div class="account-actions">
                        <span class="account-expiry {expiry_class}">{expiry_label} — {expires}</span>
                        <input type="color" class="account-color-picker" value="{color_val}"
                               onchange="fetch('{base}/leanfin/accounts/{id}/color',{{method:'POST',headers:{{'Content-Type':'application/x-www-form-urlencoded'}},body:'color='+encodeURIComponent(this.value)}}).then(function(){{var el=event.target.closest('.account-item');el.style.setProperty('--account-color',event.target.value)}})">
                        {reauth_btn}
                        <form method="POST" action="{base}/leanfin/accounts/{id}/archive" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon" aria-label="{archive}" title="{archive}">{archive_icon}</button>
                        </form>
                        <form method="POST" action="{base}/leanfin/accounts/{id}/delete"
                              onsubmit="return confirm('{delete_confirm_bank}')" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon leanfin-btn-icon-danger" aria-label="{delete}" title="{delete}">{delete_icon}</button>
                        </form>
                    </div>
                </div>"##,
                id = a.id,
                archive = t.acc_archive,
                archive_icon = super::icons::ARCHIVE,
                delete = t.acc_delete,
                delete_icon = super::icons::TRASH,
                delete_confirm_bank = t.acc_delete_confirm_history,
            ));
        }
    }

    if bank_items.is_empty() {
        bank_items = format!(r#"<div class="empty-state"><p>{}</p></div>"#, t.acc_no_bank);
    }

    // Manual accounts section
    let mut manual_items = String::new();
    for a in &manual_accounts {
        let name = html_escape(a.account_name.as_deref().unwrap_or(&a.bank_name));
        let balance_html = format_balance(
            base,
            (!a.archived).then_some(a.id),
            a.balance_amount,
            a.balance_currency.as_deref(),
            lang,
        );
        let category_badge = match a.asset_category.as_deref() {
            Some(cat) => format!(r#"<span class="category-badge">{cat}</span>"#),
            None => String::new(),
        };

        if a.archived {
            manual_items.push_str(&format!(
                r#"<div class="account-item account-archived">
                    <div>
                        <div class="account-bank">{name} <span class="archived-badge">{archived}</span></div>
                        {category_badge}
                        {balance_html}
                    </div>
                    <div class="account-actions">
                        <form method="POST" action="{base}/leanfin/accounts/{id}/unarchive" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon" aria-label="{unarchive}" title="{unarchive}">{unarchive_icon}</button>
                        </form>
                        <form method="POST" action="{base}/leanfin/accounts/{id}/delete"
                              onsubmit="return confirm('{delete_confirm_manual}')" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon leanfin-btn-icon-danger" aria-label="{delete}" title="{delete}">{delete_icon}</button>
                        </form>
                    </div>
                </div>"#,
                id = a.id,
                archived = t.acc_archived,
                unarchive = t.acc_unarchive,
                unarchive_icon = super::icons::UNARCHIVE,
                delete = t.acc_delete,
                delete_icon = super::icons::TRASH,
                delete_confirm_manual = if tracked.contains(&a.id) {
                    t.acc_delete_confirm_history
                } else {
                    t.acc_delete_confirm_manual
                },
            ));
        } else {
            let color_val = a.color.as_deref().unwrap_or("#6B6B6B");
            let name_field = name_field(base, a.id, &account_display_name(a), lang);
            manual_items.push_str(&format!(
                r##"<div class="account-item" style="--account-color:{color_val}">
                    <div class="account-color-stripe"></div>
                    <div style="flex:1">
                        {name_field}
                        {category_badge}
                        {balance_html}
                    </div>
                    <div class="account-actions">
                        <input type="color" class="account-color-picker" value="{color_val}"
                               onchange="fetch('{base}/leanfin/accounts/{id}/color',{{method:'POST',headers:{{'Content-Type':'application/x-www-form-urlencoded'}},body:'color='+encodeURIComponent(this.value)}}).then(function(){{var el=event.target.closest('.account-item');el.style.setProperty('--account-color',event.target.value)}})">
                        <a href="{base}/leanfin/accounts/manual/{id}/value" class="leanfin-btn-icon">{update_value}</a>
                        <a href="{base}/leanfin/accounts/manual/{id}/import-csv" class="leanfin-btn-icon">{import_csv}</a>
                        <a href="{base}/leanfin/accounts/manual/{id}/edit" class="leanfin-btn-icon">{edit}</a>
                        <a href="{base}/leanfin/accounts/{id}/track" class="leanfin-btn-icon">{track}</a>
                        <form method="POST" action="{base}/leanfin/accounts/{id}/archive" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon" aria-label="{archive}" title="{archive}">{archive_icon}</button>
                        </form>
                        <form method="POST" action="{base}/leanfin/accounts/{id}/delete"
                              onsubmit="return confirm('{delete_confirm_manual}')" style="display:inline">
                            <button type="submit" class="leanfin-btn-icon leanfin-btn-icon-danger" aria-label="{delete}" title="{delete}">{delete_icon}</button>
                        </form>
                    </div>
                </div>"##,
                id = a.id,
                update_value = t.acc_update_value,
                import_csv = t.acc_import_csv,
                edit = t.acc_edit,
                track = if tracked.contains(&a.id) {
                    t.inv_track_change
                } else {
                    t.inv_start_tracking
                },
                archive = t.acc_archive,
                archive_icon = super::icons::ARCHIVE,
                delete = t.acc_delete,
                delete_icon = super::icons::TRASH,
                delete_confirm_manual = if tracked.contains(&a.id) {
                    t.acc_delete_confirm_history
                } else {
                    t.acc_delete_confirm_manual
                },
            ));
        }
    }

    if manual_items.is_empty() {
        manual_items = format!(
            r#"<div class="empty-state"><p>{}</p></div>"#,
            t.acc_no_manual
        );
    }

    // Indexa accounts: provider-synced like bank accounts, but with no IBAN and
    // no consent expiry, so they get their own section rather than being
    // squeezed into the bank list with meaningless columns.
    let indexa_accounts: Vec<&AccountRow> = accounts
        .iter()
        .filter(|a| a.account_type == "indexa" && (show_archived || !a.archived))
        .collect();

    let mut indexa_items = String::new();
    for a in &indexa_accounts {
        let name = html_escape(a.account_name.as_deref().unwrap_or(&a.bank_name));
        let balance_html = format_balance(
            base,
            (!a.archived).then_some(a.id),
            a.balance_amount,
            a.balance_currency.as_deref(),
            lang,
        );
        let color_val = a.color.as_deref().unwrap_or("#6B6B6B");
        let archived_badge = if a.archived {
            format!(r#" <span class="archived-badge">{}</span>"#, t.acc_archived)
        } else {
            String::new()
        };
        let toggle_btn = if a.archived {
            format!(
                r#"<form method="POST" action="{base}/leanfin/accounts/{id}/unarchive" style="display:inline">
                    <button type="submit" class="leanfin-btn-icon" aria-label="{unarchive}" title="{unarchive}">{unarchive_icon}</button>
                </form>"#,
                id = a.id,
                unarchive = t.acc_unarchive,
                unarchive_icon = super::icons::UNARCHIVE,
            )
        } else {
            format!(
                r#"<form method="POST" action="{base}/leanfin/accounts/{id}/archive" style="display:inline">
                    <button type="submit" class="leanfin-btn-icon" aria-label="{archive}" title="{archive}">{archive_icon}</button>
                </form>"#,
                id = a.id,
                archive = t.acc_archive,
                archive_icon = super::icons::ARCHIVE,
            )
        };
        let name_field = if a.archived {
            format!(
                r#"<div class="account-name"><span class="account-bank">{name}</span>{archived_badge}</div>"#
            )
        } else {
            name_field(base, a.id, &account_display_name(a), lang)
        };
        indexa_items.push_str(&format!(
            r##"<div class="account-item" style="--account-color:{color_val}">
                <div class="account-color-stripe"></div>
                <div style="flex:1">
                    {name_field}
                    <span class="category-badge">{category}</span>
                    {balance_html}
                </div>
                <div class="account-actions">
                    {toggle_btn}
                    <form method="POST" action="{base}/leanfin/accounts/{id}/delete"
                          onsubmit="return confirm('{delete_confirm}')" style="display:inline">
                        <button type="submit" class="leanfin-btn-icon leanfin-btn-icon-danger" aria-label="{delete}" title="{delete}">{delete_icon}</button>
                    </form>
                </div>
            </div>"##,
            id = a.id,
            category = t.acc_cat_investment,
            delete = t.acc_delete,
            delete_icon = super::icons::TRASH,
            delete_confirm = t.acc_delete_confirm_history,
        ));
    }

    let has_indexa_token = settings::has_indexa_token(&state.pool, user_id.0).await;
    let indexa_link_btn = if has_indexa_token {
        format!(
            r#"<a href="{base}/leanfin/accounts/indexa/link" class="btn btn-primary">{}</a>"#,
            t.acc_indexa_link
        )
    } else {
        format!(
            r#"<a href="{base}/leanfin/settings" class="btn btn-secondary">{}</a>"#,
            t.acc_indexa_configure
        )
    };

    if indexa_items.is_empty() {
        indexa_items = format!(
            r#"<div class="empty-state"><p>{}</p></div>"#,
            t.acc_no_indexa
        );
    }

    let archived_toggle = if has_archived {
        let checked = if show_archived { " checked" } else { "" };
        format!(
            r#"<label class="txn-filter-check" style="margin-left:auto">
                <input type="checkbox" id="show-archived"{checked}
                       onchange="window.location.href='{base}/leanfin/accounts' + (this.checked ? '?show_archived=1' : '')">
                {show_archived_label}
            </label>"#,
            show_archived_label = t.acc_show_archived,
        )
    } else {
        String::new()
    };

    let has_banking_creds = settings::has_credentials(&state.pool, user_id.0).await;
    let link_btn = if has_banking_creds {
        format!(
            r#"<a href="{base}/leanfin/accounts/link" class="btn btn-primary">{}</a>"#,
            t.acc_link
        )
    } else {
        format!(
            r#"<a href="{base}/leanfin/settings" class="btn btn-secondary">{}</a>"#,
            t.acc_configure_eb
        )
    };

    let sync_btn = sync_button(base, lang);
    let body = format!(
        r##"<div class="page-header">
            <div class="page-header-row">
                <h1>{title}</h1>
                <div class="sync-container" id="sync-container">
                    {sync_btn}
                </div>
            </div>
            <p>{subtitle}</p>
            {archived_toggle}
        </div>
        {error_banner}
        <div class="card">
            <div class="card-header">
                <h2>{bank_accounts_heading}</h2>
                {link_btn}
            </div>
            <div class="card-body">
                <div class="account-grid">{bank_items}</div>
            </div>
        </div>
        <div class="card">
            <div class="card-header">
                <h2>{indexa_accounts_heading}</h2>
                {indexa_link_btn}
            </div>
            <div class="card-body">
                <div class="account-grid">{indexa_items}</div>
            </div>
        </div>
        <div class="card">
            <div class="card-header">
                <h2>{manual_accounts_heading}</h2>
                <a href="{base}/leanfin/accounts/manual/new" class="btn btn-primary">{add_account}</a>
            </div>
            <div class="card-body">
                <div class="account-grid">{manual_items}</div>
            </div>
        </div>"##,
        title = t.acc_title,
        subtitle = t.acc_subtitle,
        bank_accounts_heading = t.acc_bank_accounts,
        indexa_accounts_heading = t.acc_indexa_accounts,
        manual_accounts_heading = t.acc_manual_accounts,
        add_account = t.acc_add,
    );

    Html(render_page(
        &format!("LeanFin — {}", t.accounts),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
}

/// The account's balance. For a live account the amount is a link into the
/// Balance tab pre-filtered to it; archived accounts are not offered in that
/// tab's picker, so theirs stays plain text.
fn format_balance(
    base: &str,
    account_id: Option<i64>,
    amount: Option<f64>,
    currency: Option<&str>,
    lang: Lang,
) -> String {
    let (Some(amt), Some(cur)) = (amount, currency) else {
        return String::new();
    };
    let sign = if amt < 0.0 { "negative" } else { "positive" };

    match account_id {
        Some(id) => format!(
            r#"<a class="account-balance account-balance-link {sign}"
                  href="{base}/leanfin/balance-evolution?account_id={id}"
                  title="{title}">{amt:.2} {cur}</a>"#,
            title = super::i18n::t(lang).acc_balance_link,
        ),
        None => format!(r#"<div class="account-balance {sign}">{amt:.2} {cur}</div>"#),
    }
}

#[derive(sqlx::FromRow)]
struct AccountRow {
    id: i64,
    bank_name: String,
    iban: Option<String>,
    session_expires_at: NaiveDateTime,
    balance_amount: Option<f64>,
    balance_currency: Option<String>,
    account_type: String,
    account_name: Option<String>,
    asset_category: Option<String>,
    color: Option<String>,
    archived: bool,
}

// ── Account name, editable in place ──────────────────────────────
//
// Two accounts at the same bank arrive with the same `bank_name` and are told
// apart only by an IBAN nobody reads. The name the user types lives in
// `account_name` for every account type, and falls back to the bank's own when
// it is cleared. Provider syncs never write this column, so a rename survives
// them.

/// What the account is called: the user's name for it, else the bank's.
/// Returns RAW text — HTML callers must escape it.
fn account_display_name(a: &AccountRow) -> String {
    a.account_name
        .clone()
        .unwrap_or_else(|| a.bank_name.clone())
}

/// The name, plus the pencil that swaps it for `name_editor`.
fn name_field(base: &str, id: i64, name: &str, lang: Lang) -> String {
    let t = super::i18n::t(lang);
    format!(
        r##"<div class="account-name" id="account-name-{id}">
            <span class="account-bank">{name}</span>
            <button type="button" class="leanfin-btn-icon account-rename"
                    aria-label="{rename}" title="{rename}"
                    hx-get="{base}/leanfin/accounts/{id}/name"
                    hx-target="#account-name-{id}"
                    hx-swap="outerHTML">{pencil}</button>
        </div>"##,
        name = html_escape(name),
        rename = t.acc_rename,
        pencil = super::icons::PENCIL,
    )
}

/// The same slot in edit mode. Saving swaps it back for `name_field`.
fn name_editor(base: &str, id: i64, name: &str, lang: Lang) -> String {
    let t = super::i18n::t(lang);
    format!(
        r##"<form class="account-name account-name-editing" id="account-name-{id}"
              hx-post="{base}/leanfin/accounts/{id}/name"
              hx-target="this" hx-swap="outerHTML">
            <input type="text" name="name" value="{name}" maxlength="60"
                   aria-label="{label}" autofocus>
            <button type="submit" class="btn btn-primary btn-sm">{save}</button>
        </form>"##,
        name = html_escape(name),
        label = t.acc_name_label,
        save = t.acc_name_save,
    )
}

#[derive(Deserialize)]
struct NameForm {
    name: String,
}

async fn name_form(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(account_id): Path<i64>,
) -> Html<String> {
    let base = &state.config.base_path;
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT bank_name, account_name FROM leanfin_accounts WHERE id = ? AND user_id = ?",
    )
    .bind(account_id)
    .bind(user_id.0)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    // Someone else's account swaps in nothing rather than an editor.
    let Some((bank_name, account_name)) = row else {
        return Html(String::new());
    };
    Html(name_editor(
        base,
        account_id,
        account_name.as_deref().unwrap_or(&bank_name),
        lang,
    ))
}

async fn name_submit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(account_id): Path<i64>,
    Form(form): Form<NameForm>,
) -> Html<String> {
    let base = &state.config.base_path;
    let trimmed = form.name.trim();
    // An empty box is not a name: clearing it restores the bank's own.
    let stored: Option<&str> = (!trimmed.is_empty()).then_some(trimmed);

    let updated =
        sqlx::query("UPDATE leanfin_accounts SET account_name = ? WHERE id = ? AND user_id = ?")
            .bind(stored)
            .bind(account_id)
            .bind(user_id.0)
            .execute(&state.pool)
            .await;

    if let Err(e) = updated {
        tracing::error!("Failed to rename account {account_id}: {e:#}");
    }

    let bank_name: Option<String> =
        sqlx::query_scalar("SELECT bank_name FROM leanfin_accounts WHERE id = ? AND user_id = ?")
            .bind(account_id)
            .bind(user_id.0)
            .fetch_optional(&state.pool)
            .await
            .unwrap_or(None);

    let Some(bank_name) = bank_name else {
        return Html(String::new());
    };
    Html(name_field(
        base,
        account_id,
        stored.unwrap_or(&bank_name),
        lang,
    ))
}

// ── Update account color ─────────────────────────────────────────

#[derive(Deserialize)]
struct ColorForm {
    color: String,
}

async fn update_color(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(account_id): Path<i64>,
    Form(form): Form<ColorForm>,
) -> Html<String> {
    // The colour is interpolated into style attributes unescaped, so only a
    // plain #rrggbb is stored.
    let c = form.color.as_bytes();
    if c.len() != 7 || c[0] != b'#' || !c[1..].iter().all(u8::is_ascii_hexdigit) {
        return Html(String::new());
    }
    let _ = sqlx::query("UPDATE leanfin_accounts SET color = ? WHERE id = ? AND user_id = ?")
        .bind(&form.color)
        .bind(account_id)
        .bind(user_id.0)
        .execute(&state.pool)
        .await;

    Html(String::new())
}

// ── Manual account: new ──────────────────────────────────────────

async fn manual_new_form(
    state: axum::extract::State<AppState>,
    Extension(lang): Extension<Lang>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let body = format!(
        r#"<div class="page-header">
            <h1>{title}</h1>
            <p>{subtitle}</p>
        </div>
        <div class="card" style="max-width: 28rem;">
            <div class="card-body">
                <form method="POST" action="{base}/leanfin/accounts/manual/new">
                    <label for="name">{name_label}</label>
                    <input type="text" id="name" name="name" required placeholder="e.g. Stock Portfolio">
                    <label for="category">{category_label}</label>
                    <select id="category" name="category">
                        <option value="investment">{cat_investment}</option>
                        <option value="real_estate">{cat_real_estate}</option>
                        <option value="vehicle">{cat_vehicle}</option>
                        <option value="loan">{cat_loan}</option>
                        <option value="crypto">{cat_crypto}</option>
                        <option value="other">{cat_other}</option>
                    </select>
                    <label for="currency">{currency_label}</label>
                    <input type="text" id="currency" name="currency" required maxlength="3"
                           pattern="[A-Z]{{3}}" placeholder="EUR" value="EUR" style="text-transform:uppercase">
                    <label for="initial_value">{initial_label}</label>
                    <input type="number" id="initial_value" name="initial_value" required step="0.01" placeholder="0.00">
                    <label for="date">{date_label}</label>
                    <input type="date" id="date" name="date" required>
                    <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                        <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                        <button type="submit" style="flex:1">{add_btn}</button>
                    </div>
                </form>
            </div>
        </div>
        <script>document.getElementById('date').valueAsDate = new Date();</script>"#,
        title = t.acc_manual_new_title,
        subtitle = t.acc_manual_new_subtitle,
        name_label = t.acc_manual_name,
        category_label = t.acc_manual_category,
        cat_investment = t.acc_cat_investment,
        cat_real_estate = t.acc_cat_real_estate,
        cat_vehicle = t.acc_cat_vehicle,
        cat_loan = t.acc_cat_loan,
        cat_crypto = t.acc_cat_crypto,
        cat_other = t.acc_cat_other,
        currency_label = t.acc_manual_currency,
        initial_label = t.acc_manual_initial,
        date_label = t.acc_manual_date,
        cancel = t.acc_manual_cancel,
        add_btn = t.acc_manual_add_btn,
    );
    Html(render_page(
        &format!("LeanFin — {}", t.acc_manual_new_title),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
}

#[derive(Deserialize)]
struct ManualNewForm {
    name: String,
    category: String,
    currency: String,
    initial_value: f64,
    date: String,
}

async fn manual_new_submit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Form(form): Form<ManualNewForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let currency = form.currency.to_uppercase();

    let uid = format!("manual_{}", uuid::Uuid::new_v4());
    let result = sqlx::query(
        r#"INSERT INTO leanfin_accounts (user_id, bank_name, bank_country, session_id, account_uid, session_expires_at, account_type, account_name, asset_category, balance_amount, balance_currency)
           VALUES (?, ?, '', '', ?, '9999-12-31T00:00:00Z', 'manual', ?, ?, ?, ?)"#,
    )
    .bind(user_id.0)
    .bind(&form.name)
    .bind(&uid)
    .bind(&form.name)
    .bind(&form.category)
    .bind(form.initial_value)
    .bind(&currency)
    .execute(&state.pool)
    .await;

    match result {
        Ok(r) => {
            let account_id = r.last_insert_rowid();
            // Record initial balance snapshot
            let timestamp = format!("{}T23:59:59Z", form.date);
            let _ = sqlx::query(
                r#"INSERT OR REPLACE INTO leanfin_balance_snapshots (account_id, timestamp, date, balance, balance_type)
                   VALUES (?, ?, ?, ?, 'MANUAL')"#,
            )
            .bind(account_id)
            .bind(&timestamp)
            .bind(&form.date)
            .bind(form.initial_value)
            .execute(&state.pool)
            .await;

            tracing::info!(
                "Created manual account '{}' for user {}",
                form.name,
                user_id.0
            );
        }
        Err(e) => {
            tracing::error!("Failed to create manual account: {e}");
        }
    }

    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

// ── Manual account: edit ─────────────────────────────────────────

async fn manual_edit_form(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(account_id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let account: Option<ManualAccountRow> = sqlx::query_as(
        "SELECT id, account_name, asset_category FROM leanfin_accounts WHERE id = ? AND user_id = ? AND account_type = 'manual' AND archived = 0",
    )
    .bind(account_id)
    .bind(user_id.0)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    let Some(account) = account else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };

    let name = html_escape(account.account_name.as_deref().unwrap_or(""));
    let category = account.asset_category.as_deref().unwrap_or("other");

    let cat_labels = [
        ("investment", t.acc_cat_investment),
        ("real_estate", t.acc_cat_real_estate),
        ("vehicle", t.acc_cat_vehicle),
        ("loan", t.acc_cat_loan),
        ("crypto", t.acc_cat_crypto),
        ("other", t.acc_cat_other),
    ];

    let category_options = cat_labels
        .iter()
        .map(|(value, label)| {
            let selected = if *value == category { " selected" } else { "" };
            format!(r#"<option value="{value}"{selected}>{label}</option>"#)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let body = format!(
        r#"<div class="page-header">
            <h1>{title}</h1>
            <p>{subtitle}</p>
        </div>
        <div class="card" style="max-width: 28rem;">
            <div class="card-body">
                <form method="POST" action="{base}/leanfin/accounts/manual/{id}/edit">
                    <label for="name">{name_label}</label>
                    <input type="text" id="name" name="name" required value="{name}">
                    <label for="category">{category_label}</label>
                    <select id="category" name="category">
                        {category_options}
                    </select>
                    <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                        <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                        <button type="submit" style="flex:1">{save}</button>
                    </div>
                </form>
            </div>
        </div>"#,
        id = account.id,
        title = t.acc_edit_title,
        subtitle = t.acc_edit_subtitle,
        name_label = t.acc_manual_name,
        category_label = t.acc_manual_category,
        cancel = t.acc_manual_cancel,
        save = t.acc_save_changes,
    );
    Html(render_page(
        &format!("LeanFin — {}", t.acc_edit_title),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
    .into_response()
}

#[derive(sqlx::FromRow)]
struct ManualAccountRow {
    id: i64,
    account_name: Option<String>,
    asset_category: Option<String>,
}

#[derive(Deserialize)]
struct ManualEditForm {
    name: String,
    category: String,
}

async fn manual_edit_submit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(account_id): Path<i64>,
    Form(form): Form<ManualEditForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    let _ = sqlx::query(
        "UPDATE leanfin_accounts SET account_name = ?, bank_name = ?, asset_category = ? WHERE id = ? AND user_id = ? AND account_type = 'manual' AND archived = 0",
    )
    .bind(&form.name)
    .bind(&form.name)
    .bind(&form.category)
    .bind(account_id)
    .bind(user_id.0)
    .execute(&state.pool)
    .await;

    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

// ── Manual account: update value ─────────────────────────────────

/// The manual account the Update value form is for: the user's own and not
/// archived.
async fn open_manual_account(
    pool: &sqlx::SqlitePool,
    user_id: i64,
    account_id: i64,
) -> Option<ManualValueRow> {
    sqlx::query_as(
        "SELECT id, account_name, balance_amount, balance_currency FROM leanfin_accounts WHERE id = ? AND user_id = ? AND account_type = 'manual' AND archived = 0",
    )
    .bind(account_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None)
}

async fn is_tracked(pool: &sqlx::SqlitePool, account_id: i64) -> bool {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM leanfin_investments WHERE account_id = ?)")
        .bind(account_id)
        .fetch_one(pool)
        .await
        .unwrap_or(false)
}

/// Render the Update value form. The date input's value is computed here (not
/// by a page script reading the UTC day), because the default depends on the
/// local calendar: see `default_entry_date`.
#[allow(clippy::too_many_arguments)]
fn render_value_form(
    state: &AppState,
    lang: Lang,
    account: &ManualValueRow,
    tracked: bool,
    error: Option<&str>,
    prefill: Option<&ManualValueForm>,
    status: axum::http::StatusCode,
) -> axum::response::Response {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let name = html_escape(account.account_name.as_deref().unwrap_or("Account"));
    let current = prefill.map(|f| f.value.to_string()).unwrap_or_else(|| {
        account
            .balance_amount
            .map(|v| format!("{v:.2}"))
            .unwrap_or_default()
    });
    let default_date =
        super::services::invest::default_entry_date(chrono::Local::now().date_naive())
            .format("%Y-%m-%d")
            .to_string();
    let date = html_escape(prefill.map_or(default_date.as_str(), |f| f.date.as_str()));
    let field = |f: fn(&ManualValueForm) -> &str| html_escape(prefill.map_or("", f));
    let currency = html_escape(account.balance_currency.as_deref().unwrap_or("EUR"));
    let err = error
        .map(|e| format!(r#"<div class="alert alert-error">{e}</div>"#))
        .unwrap_or_default();
    // Money moved and dividends only make sense on a tracked account.
    let invest_fields = if tracked {
        format!(
            r#"<label for="deposit">{moved}</label>
                    <input type="number" id="deposit" name="deposit" step="0.01" value="{deposit}">
                    <p class="text-sm text-secondary">{moved_hint}</p>
                    <label for="tax">{tax}</label>
                    <input type="number" id="tax" name="tax" step="0.01" min="0" value="{tax_v}">
                    <label for="dividends">{dividends}</label>
                    <input type="number" id="dividends" name="dividends" step="0.01" min="0" value="{div_v}">"#,
            moved = t.inv_form_moved,
            moved_hint = t.inv_form_moved_hint,
            tax = t.inv_form_tax,
            dividends = t.inv_form_dividends,
            deposit = field(|f| &f.deposit),
            tax_v = field(|f| &f.tax),
            div_v = field(|f| &f.dividends),
        )
    } else {
        String::new()
    };

    let body = format!(
        r#"<div class="page-header">
            <h1>{title}</h1>
            <p>Record a new value for {name}</p>
        </div>
        <div class="card" style="max-width: 28rem;">
            <div class="card-body">
                {err}
                <form method="POST" action="{base}/leanfin/accounts/manual/{id}/value">
                    <label for="value">{value_new} ({currency})</label>
                    <input type="number" id="value" name="value" required step="0.01" value="{current}">
                    <label for="date">{date_label}</label>
                    <input type="date" id="date" name="date" required value="{date}">
                    {invest_fields}
                    <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                        <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                        <button type="submit" style="flex:1">{record}</button>
                    </div>
                </form>
            </div>
        </div>"#,
        id = account.id,
        title = t.acc_value_title,
        value_new = t.acc_value_new,
        date_label = t.acc_value_date,
        cancel = t.acc_manual_cancel,
        record = t.acc_value_record,
    );
    (
        status,
        Html(render_page(
            &format!("LeanFin — {}", t.acc_value_title),
            &leanfin_nav(base, "accounts", lang),
            &body,
            &state.config,
            lang,
        )),
    )
        .into_response()
}

async fn manual_value_form(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(account_id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let Some(account) = open_manual_account(&state.pool, user_id.0, account_id).await else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };
    let tracked = is_tracked(&state.pool, account_id).await;
    render_value_form(
        &state,
        lang,
        &account,
        tracked,
        None,
        None,
        axum::http::StatusCode::OK,
    )
}

#[derive(sqlx::FromRow)]
struct ManualValueRow {
    id: i64,
    account_name: Option<String>,
    balance_amount: Option<f64>,
    balance_currency: Option<String>,
}

/// The three optional fields post `""` when left empty, which a plain
/// `Option<f64>` would reject, so they stay strings and are parsed by hand.
#[derive(Deserialize)]
struct ManualValueForm {
    value: f64,
    date: String,
    #[serde(default)]
    deposit: String,
    #[serde(default)]
    tax: String,
    #[serde(default)]
    dividends: String,
}

/// An optional amount: empty is none, 0 counts as empty (the schema refuses a
/// flow of 0), anything that is not a number is an error.
fn optional_amount(s: &str) -> Result<Option<f64>, ()> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let v: f64 = s.replace(',', ".").parse().map_err(|_| ())?;
    if !v.is_finite() {
        return Err(());
    }
    Ok((v.abs() >= 0.005).then_some(v))
}

async fn manual_value_submit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(account_id): Path<i64>,
    Form(form): Form<ManualValueForm>,
) -> impl IntoResponse {
    use super::ops::{InvestError, NewFlow};
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    // Verify ownership and account_type
    let Some(account) = open_manual_account(&state.pool, user_id.0, account_id).await else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };

    // Normalise through NaiveDate: the string becomes a snapshot date that is
    // compared lexically, so anything but YYYY-MM-DD would sort wrongly.
    let Ok(date) = chrono::NaiveDate::parse_from_str(&form.date, "%Y-%m-%d") else {
        return (axum::http::StatusCode::BAD_REQUEST, "Invalid date").into_response();
    };
    let day = date.format("%Y-%m-%d").to_string();
    let tracked = is_tracked(&state.pool, account_id).await;
    let reject = |msg: &str| {
        render_value_form(
            &state,
            lang,
            &account,
            tracked,
            Some(msg),
            Some(&form),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        )
    };

    let (Ok(deposit), Ok(tax), Ok(dividends)) = (
        optional_amount(&form.deposit),
        optional_amount(&form.tax),
        optional_amount(&form.dividends),
    ) else {
        return reject(t.inv_err_invalid);
    };
    if (deposit.is_some() || dividends.is_some() || tax.is_some()) && !tracked {
        return reject(t.inv_err_not_tracked);
    }
    if tax.is_some() && deposit.is_none() || dividends.is_some_and(|d| d < 0.0) {
        return reject(t.inv_err_invalid);
    }

    // Snapshot, flow and dividend in one transaction: both or neither, so a
    // rejected flow cannot leave the month's balance half-saved.
    let result: Result<(), InvestError> = async {
        let mut tx = state.pool.begin().await?;
        record_manual_value(&mut tx, account_id, &day, form.value).await?;
        if let Some(amount) = deposit {
            let flow = NewFlow {
                account_id,
                date,
                amount,
                tax: tax.unwrap_or(0.0),
                source: "form",
                note: None,
            };
            super::ops::record_investment_flow(&mut tx, user_id.0, &flow).await?;
        }
        if dividends.is_none() && !form.dividends.trim().is_empty() {
            // An explicit 0 removes the date's dividends (there is no card to
            // delete them from); an empty field leaves them alone.
            sqlx::query("DELETE FROM leanfin_investment_dividends WHERE account_id = ? AND date = ?")
                .bind(account_id)
                .bind(&day)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(amount) = dividends {
            sqlx::query(
                "INSERT INTO leanfin_investment_dividends (account_id, date, amount) VALUES (?, ?, ?) \
                 ON CONFLICT(account_id, date) DO UPDATE SET amount = excluded.amount",
            )
            .bind(account_id)
            .bind(&day)
            .bind(amount)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    .await;

    if let Err(e) = result {
        if let InvestError::Db(db) = &e {
            tracing::error!("Recording manual value failed: {db:#}");
        }
        return reject(super::invest::error_text(lang, &e));
    }

    tracing::info!(
        "Updated manual account {account_id} value to {}",
        form.value
    );

    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

/// Upsert the day's MANUAL snapshot, and move the account's current balance
/// only when no later snapshot exists — a back-dated entry is history, not
/// the account's value today.
async fn record_manual_value(
    conn: &mut sqlx::SqliteConnection,
    account_id: i64,
    date: &str,
    value: f64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM leanfin_balance_snapshots WHERE account_id = ? AND balance_type = 'MANUAL' AND date = ?",
    )
    .bind(account_id)
    .bind(date)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        r#"INSERT INTO leanfin_balance_snapshots (account_id, timestamp, date, balance, balance_type)
           VALUES (?, ?, ?, ?, 'MANUAL')"#,
    )
    .bind(account_id)
    .bind(format!("{date}T23:59:59Z"))
    .bind(date)
    .bind(value)
    .execute(&mut *conn)
    .await?;
    let has_newer: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM leanfin_balance_snapshots WHERE account_id = ? AND date > ?)",
    )
    .bind(account_id)
    .bind(date)
    .fetch_one(&mut *conn)
    .await?;
    if !has_newer {
        sqlx::query("UPDATE leanfin_accounts SET balance_amount = ? WHERE id = ?")
            .bind(value)
            .bind(account_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

// ── Manual account: import CSV ───────────────────────────────────

async fn import_csv_form(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(account_id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let account: Option<ManualValueRow> = sqlx::query_as(
        "SELECT id, account_name, balance_amount, balance_currency FROM leanfin_accounts WHERE id = ? AND user_id = ? AND account_type = 'manual' AND archived = 0",
    )
    .bind(account_id)
    .bind(user_id.0)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    let Some(account) = account else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };

    let name = html_escape(account.account_name.as_deref().unwrap_or("Account"));

    let body = format!(
        r#"<div class="page-header">
            <h1>{title}</h1>
            <p>Bulk-import historical values for {name}</p>
        </div>
        <div class="card" style="max-width: 32rem;">
            <div class="card-body">
                <form method="POST" action="{base}/leanfin/accounts/manual/{id}/import-csv" enctype="multipart/form-data">
                    <label for="file">{csv_file}</label>
                    <input type="file" id="file" name="file" accept=".csv" required>
                    <div class="csv-format-help" style="margin:1rem 0; padding:0.75rem; background:var(--surface-secondary, #f5f5f5); border-radius:0.375rem; font-size:0.875rem;">
                        <strong>{csv_format}</strong>
                        <pre style="margin:0.5rem 0 0;">date,value
2025-01-01,15000.00
2025-02-01,15250.50</pre>
                        <p style="margin:0.5rem 0 0;">{csv_format_desc}</p>
                    </div>
                    <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                        <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                        <button type="submit" style="flex:1">{upload}</button>
                    </div>
                </form>
            </div>
        </div>"#,
        id = account.id,
        title = t.acc_csv_title,
        csv_file = t.acc_csv_file,
        csv_format = t.acc_csv_format,
        csv_format_desc = t.acc_csv_format_desc,
        cancel = t.acc_manual_cancel,
        upload = t.acc_csv_upload,
    );
    Html(render_page(
        &format!("LeanFin — {}", t.acc_csv_title),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
    .into_response()
}

async fn import_csv_submit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(account_id): Path<i64>,
    mut multipart: axum::extract::Multipart,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    // Verify ownership
    let account: Option<ManualValueRow> = sqlx::query_as(
        "SELECT id, account_name, balance_amount, balance_currency FROM leanfin_accounts WHERE id = ? AND user_id = ? AND account_type = 'manual' AND archived = 0",
    )
    .bind(account_id)
    .bind(user_id.0)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    let Some(account) = account else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };

    let name = html_escape(account.account_name.as_deref().unwrap_or("Account"));

    // Extract file from multipart
    let mut csv_bytes: Option<Vec<u8>> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() == Some("file") {
            match field.bytes().await {
                Ok(bytes) => csv_bytes = Some(bytes.to_vec()),
                Err(e) => {
                    return render_import_error(
                        &state.config,
                        &name,
                        account_id,
                        &format!("Failed to read file: {e}"),
                        lang,
                    )
                    .into_response();
                }
            }
        }
    }

    let Some(csv_bytes) = csv_bytes else {
        return render_import_error(&state.config, &name, account_id, "No file uploaded", lang)
            .into_response();
    };

    match super::services::csv_import::import_csv_balances(&state.pool, account_id, &csv_bytes)
        .await
    {
        Ok(result) if !result.skipped.is_empty() => {
            // Validation errors — show all problems
            let mut error_list = String::new();
            for s in &result.skipped {
                error_list.push_str(&format!(
                    "<li>Line {}: {}</li>",
                    s.line,
                    html_escape(&s.reason)
                ));
            }

            let body = format!(
                r#"<div class="page-header">
                    <h1>{import_failed}</h1>
                    <p>{fix_errors}</p>
                </div>
                <div class="card" style="max-width: 32rem;">
                    <div class="card-body">
                        <div class="alert alert-error">
                            <strong>{count} error(s) found — no rows were imported.</strong>
                            <ul style="margin:0.5rem 0 0; padding-left:1.25rem;">{error_list}</ul>
                        </div>
                        <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                            <a href="{base}/leanfin/accounts/manual/{id}/import-csv" class="btn btn-secondary">{try_again}</a>
                            <a href="{base}/leanfin/accounts" class="btn btn-secondary">{back}</a>
                        </div>
                    </div>
                </div>"#,
                count = result.skipped.len(),
                id = account_id,
                import_failed = t.acc_csv_import_failed,
                fix_errors = t.acc_csv_fix_errors,
                try_again = t.acc_csv_try_again,
                back = t.acc_csv_back,
            );
            Html(render_page(
                &format!("LeanFin — {}", t.acc_csv_import_failed),
                &leanfin_nav(base, "accounts", lang),
                &body,
                &state.config,
                lang,
            ))
            .into_response()
        }
        Ok(result) => {
            // Success
            let tracked = is_tracked(&state.pool, account_id).await;
            let balance_info = match result.latest_balance {
                Some((date, val)) => format!("Latest value: {val:.2} as of {date}"),
                None => String::new(),
            };

            let body = format!(
                r#"<div class="page-header">
                    <h1>{import_complete}</h1>
                    <p>Successfully imported values for {name}</p>
                </div>
                <div class="card" style="max-width: 32rem;">
                    <div class="card-body">
                        <div class="alert alert-success">
                            <strong>{count} row(s) imported.</strong>
                            <p style="margin:0.25rem 0 0;">{balance_info}</p>
                        </div>
                        {no_money_note}
                        <div style="margin-top:1rem;">
                            <a href="{base}/leanfin/accounts" class="btn btn-secondary">{back}</a>
                        </div>
                    </div>
                </div>"#,
                count = result.imported,
                import_complete = t.acc_csv_import_complete,
                back = t.acc_csv_back,
                no_money_note = if tracked {
                    format!(
                        r#"<p class="text-sm">{} <a href="{base}/leanfin/invest">{}</a></p>"#,
                        t.acc_csv_no_money, t.inv_money_moved
                    )
                } else {
                    String::new()
                },
            );

            tracing::info!(
                "Imported {count} CSV rows for manual account {account_id}",
                count = result.imported
            );
            Html(render_page(
                &format!("LeanFin — {}", t.acc_csv_import_complete),
                &leanfin_nav(base, "accounts", lang),
                &body,
                &state.config,
                lang,
            ))
            .into_response()
        }
        Err(e) => render_import_error(&state.config, &name, account_id, &e.to_string(), lang)
            .into_response(),
    }
}

fn render_import_error(
    config: &myapps_core::config::Config,
    name: &str,
    account_id: i64,
    error: &str,
    lang: Lang,
) -> Html<String> {
    let base = &config.base_path;
    let t = super::i18n::t(lang);
    let body = format!(
        r#"<div class="page-header">
            <h1>{import_failed}</h1>
            <p>Could not import values for {name}</p>
        </div>
        <div class="card" style="max-width: 32rem;">
            <div class="card-body">
                <div class="alert alert-error">{error}</div>
                <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                    <a href="{base}/leanfin/accounts/manual/{id}/import-csv" class="btn btn-secondary">{try_again}</a>
                    <a href="{base}/leanfin/accounts" class="btn btn-secondary">{back}</a>
                </div>
            </div>
        </div>"#,
        id = account_id,
        error = html_escape(error),
        import_failed = t.acc_csv_import_failed,
        try_again = t.acc_csv_try_again,
        back = t.acc_csv_back,
    );
    Html(render_page(
        &format!("LeanFin — {}", t.acc_csv_import_failed),
        &leanfin_nav(base, "accounts", lang),
        &body,
        config,
        lang,
    ))
}

// ── Link: choose bank ─────────────────────────────────────────────

async fn link_form(
    state: axum::extract::State<AppState>,
    Extension(lang): Extension<Lang>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let body = format!(
        r#"<div class="page-header">
            <h1>{title}</h1>
            <p>{subtitle}</p>
        </div>
        <div class="card" style="max-width: 28rem;">
            <div class="card-body">
                <form method="POST" action="{base}/leanfin/accounts/link">
                    <label for="country">{country_label}</label>
                    <input type="text" id="country" name="country" required maxlength="2"
                           pattern="[A-Z]{{2}}" placeholder="ES" style="text-transform:uppercase">
                    <label for="bank_name">{bank_name_label}</label>
                    <input type="text" id="bank_name" name="bank_name" required placeholder="e.g. Santander">
                    <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                        <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                        <button type="submit" style="flex:1">{connect}</button>
                    </div>
                </form>
            </div>
        </div>"#,
        title = t.acc_link_title,
        subtitle = t.acc_link_subtitle,
        country_label = t.acc_link_country,
        bank_name_label = t.acc_link_bank_name,
        cancel = t.acc_manual_cancel,
        connect = t.acc_link_connect,
    );
    Html(render_page(
        &format!("LeanFin — {}", t.acc_link_title),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
}

#[derive(Deserialize)]
struct LinkForm {
    country: String,
    bank_name: String,
}

async fn link_submit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Form(form): Form<LinkForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    let creds = match settings::get_credentials(&state.pool, &state.config, user_id.0).await {
        Ok(c) => c,
        Err(_) => {
            return Redirect::to(&format!("{base}/leanfin/settings")).into_response();
        }
    };

    let country = form.country.to_uppercase();
    let csrf_state = format!("{}:{}", user_id.0, uuid::Uuid::new_v4());

    // Store state in a pending_links table for CSRF validation on callback
    if let Err(e) = sqlx::query(
        "INSERT INTO leanfin_pending_links (state, user_id, bank_name, country) VALUES (?, ?, ?, ?)",
    )
    .bind(&csrf_state)
    .bind(user_id.0)
    .bind(&form.bank_name)
    .bind(&country)
    .execute(&state.pool)
    .await
    {
        tracing::error!("Failed to store pending link: {e}");
        return Html("Failed to start linking process".to_string()).into_response();
    }

    // Default to 90 days consent validity
    match enable_banking::start_auth(
        &state.pool,
        &creds,
        &form.bank_name,
        &country,
        &csrf_state,
        90,
    )
    .await
    {
        Ok(auth_resp) => Redirect::to(&auth_resp.url).into_response(),
        Err(e) => {
            tracing::error!("Enable Banking auth failed: {e:#}");
            Html(format!(
                "Failed to connect to bank: {}",
                html_escape(&e.to_string())
            ))
            .into_response()
        }
    }
}

// ── Re-authorize expired session ─────────────────────────────────

async fn reauth(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(account_id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    let creds = match settings::get_credentials(&state.pool, &state.config, user_id.0).await {
        Ok(c) => c,
        Err(_) => {
            return Redirect::to(&format!("{base}/leanfin/settings")).into_response();
        }
    };

    // Verify account belongs to this user and get bank details
    let account: Option<ReauthAccountRow> = sqlx::query_as(
        "SELECT id, bank_name, bank_country FROM leanfin_accounts WHERE id = ? AND user_id = ? AND account_type = 'bank'",
    )
    .bind(account_id)
    .bind(user_id.0)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    let Some(account) = account else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };

    let csrf_state = format!("{}:{}", user_id.0, uuid::Uuid::new_v4());

    // Store pending link with reauth_account_id so callback knows to update
    if let Err(e) = sqlx::query(
        "INSERT INTO leanfin_pending_links (state, user_id, bank_name, country, reauth_account_id) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&csrf_state)
    .bind(user_id.0)
    .bind(&account.bank_name)
    .bind(&account.bank_country)
    .bind(account.id)
    .execute(&state.pool)
    .await
    {
        tracing::error!("Failed to store pending reauth link: {e}");
        return Html("Failed to start re-authorization".to_string()).into_response();
    }

    match enable_banking::start_auth(
        &state.pool,
        &creds,
        &account.bank_name,
        &account.bank_country,
        &csrf_state,
        90,
    )
    .await
    {
        Ok(auth_resp) => Redirect::to(&auth_resp.url).into_response(),
        Err(e) => {
            tracing::error!("Enable Banking reauth failed: {e:#}");
            Html(format!(
                "Failed to re-authorize: {}",
                html_escape(&e.to_string())
            ))
            .into_response()
        }
    }
}

#[derive(sqlx::FromRow)]
struct ReauthAccountRow {
    id: i64,
    bank_name: String,
    bank_country: String,
}

// ── Archive / Unarchive account ──────────────────────────────────

async fn archive_account(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(account_id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    // Check for unallocated transactions (bank accounts only — manual accounts have no transactions)
    if super::invest::has_unallocated(&state.pool, user_id.0, account_id).await {
        // Redirect back with an error — the UI will show an alert
        return Redirect::to(&format!(
            "{base}/leanfin/accounts?archive_error={account_id}"
        ))
        .into_response();
    }

    // Archiving only hides an account, so a value frozen in it would read as
    // earnings in every later window. A tracked investment account must reach 0
    // first; a bank account records a final balance through a confirmation.
    match super::invest::archive_path(&state.pool, user_id.0, account_id).await {
        super::invest::ArchivePath::InvestRefused => {
            return Redirect::to(&format!(
                "{base}/leanfin/accounts?archive_error={account_id}&why=invest"
            ))
            .into_response();
        }
        super::invest::ArchivePath::BankNeedsConfirm => {
            return Redirect::to(&format!(
                "{base}/leanfin/accounts/{account_id}/archive-confirm"
            ))
            .into_response();
        }
        super::invest::ArchivePath::Direct => {}
    }

    let _ = sqlx::query("UPDATE leanfin_accounts SET archived = 1 WHERE id = ? AND user_id = ?")
        .bind(account_id)
        .bind(user_id.0)
        .execute(&state.pool)
        .await;

    tracing::info!("Archived account {account_id} for user {}", user_id.0);
    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

async fn unarchive_account(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(account_id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    let _ = sqlx::query("UPDATE leanfin_accounts SET archived = 0 WHERE id = ? AND user_id = ?")
        .bind(account_id)
        .bind(user_id.0)
        .execute(&state.pool)
        .await;

    tracing::info!("Unarchived account {account_id} for user {}", user_id.0);
    Redirect::to(&format!("{base}/leanfin/accounts?show_archived=1")).into_response()
}

// ── Delete account ───────────────────────────────────────────────

async fn delete_account(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(account_id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    let result = sqlx::query("DELETE FROM leanfin_accounts WHERE id = ? AND user_id = ?")
        .bind(account_id)
        .bind(user_id.0)
        .execute(&state.pool)
        .await;

    match result {
        Ok(r) => {
            if r.rows_affected() > 0 {
                tracing::info!("Deleted account {account_id} for user {}", user_id.0);
            }
        }
        Err(e) => tracing::error!("Failed to delete account {account_id}: {e}"),
    }

    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

// ── OAuth callback ────────────────────────────────────────────────

#[derive(Deserialize)]
struct CallbackQuery {
    code: String,
    state: String,
}

async fn callback(
    state: axum::extract::State<AppState>,
    Query(params): Query<CallbackQuery>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    // Validate CSRF state and get the pending link info
    let pending: Option<PendingLink> = sqlx::query_as(
        "SELECT state, user_id, bank_name, country, reauth_account_id FROM leanfin_pending_links WHERE state = ?",
    )
    .bind(&params.state)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    let Some(pending) = pending else {
        return Html("Invalid or expired authorization state".to_string()).into_response();
    };

    // Clean up the pending link
    let _ = sqlx::query("DELETE FROM leanfin_pending_links WHERE state = ?")
        .bind(&params.state)
        .execute(&state.pool)
        .await;

    // Fetch user credentials for the session exchange
    let creds = match settings::get_credentials(&state.pool, &state.config, pending.user_id).await {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(
                "Failed to get credentials for user {}: {e:#}",
                pending.user_id
            );
            return Html("Enable Banking credentials not configured".to_string()).into_response();
        }
    };

    // Exchange code for session
    let session = match enable_banking::create_session(&state.pool, &creds, &params.code).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("Failed to create Enable Banking session: {e:#}");
            return Html(format!(
                "Failed to complete bank authorization: {}",
                html_escape(&e.to_string())
            ))
            .into_response();
        }
    };

    // Parse session expiry
    let expires_at =
        chrono::NaiveDateTime::parse_from_str(&session.access.valid_until, "%Y-%m-%dT%H:%M:%SZ")
            .or_else(|_| {
                chrono::NaiveDateTime::parse_from_str(
                    &session.access.valid_until,
                    "%Y-%m-%dT%H:%M:%S%.fZ",
                )
            })
            .unwrap_or_else(|_| (chrono::Utc::now() + chrono::Duration::days(90)).naive_utc());

    if let Some(reauth_id) = pending.reauth_account_id {
        let updated = enable_banking::apply_reauth_session(
            &state.pool,
            pending.user_id,
            reauth_id,
            &session.session_id,
            expires_at,
            &session.accounts,
        )
        .await;

        tracing::info!(
            "Re-authorized {} account(s) from {} for user {}",
            updated,
            pending.bank_name,
            pending.user_id
        );
    } else {
        let linked = enable_banking::apply_new_link(
            &state.pool,
            pending.user_id,
            &pending.bank_name,
            &pending.country,
            &session.session_id,
            expires_at,
            &session.accounts,
        )
        .await;

        tracing::info!(
            "Linked {linked} account(s) from {} for user {}",
            pending.bank_name,
            pending.user_id
        );
    }

    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

#[derive(sqlx::FromRow)]
struct PendingLink {
    #[allow(dead_code)]
    state: String,
    user_id: i64,
    bank_name: String,
    country: String,
    reauth_account_id: Option<i64>,
}

// ── Indexa Capital: link accounts ─────────────────────────────────

/// List the Indexa accounts the stored token can read, marking those already
/// linked. Nothing from `/users/me` beyond account number, type and status is
/// kept — that response also carries the user's address, email and ID document.
async fn indexa_link_form(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let token = match settings::get_indexa_token(&state.pool, &state.config, user_id.0).await {
        Ok(tok) => tok,
        Err(_) => return Redirect::to(&format!("{base}/leanfin/settings")).into_response(),
    };

    let remote = match super::services::indexa::list_accounts(&token).await {
        Ok(accounts) => accounts,
        Err(e) => {
            tracing::error!("Indexa: failed to list accounts: {e:#}");
            let body = format!(
                r#"<div class="page-header"><h1>{title}</h1></div>
                <div class="card"><div class="card-body">
                    <div class="alert alert-error">{error}</div>
                    <a href="{base}/leanfin/accounts" class="btn btn-secondary">{back}</a>
                </div></div>"#,
                title = t.acc_indexa_link_title,
                error = t.acc_indexa_error,
                back = t.set_back,
            );
            return Html(render_page(
                &format!("LeanFin — {}", t.accounts),
                &leanfin_nav(base, "accounts", lang),
                &body,
                &state.config,
                lang,
            ))
            .into_response();
        }
    };

    let linked: Vec<String> = sqlx::query_scalar(
        "SELECT account_uid FROM leanfin_accounts WHERE user_id = ? AND account_type = 'indexa'",
    )
    .bind(user_id.0)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let mut rows = String::new();
    for account in &remote {
        let already = linked.contains(&account.account_number);
        let disabled = if already { " disabled checked" } else { "" };
        let suffix = if already {
            format!(" — {}", t.acc_indexa_already_linked)
        } else {
            String::new()
        };
        rows.push_str(&format!(
            r#"<label class="txn-filter-check" style="display:block; margin:0.5rem 0">
                <input type="checkbox" name="{prefix}{num}" value="1"{disabled}>
                {num} ({atype}, {status}){suffix}
            </label>"#,
            prefix = INDEXA_CHECKBOX_PREFIX,
            num = html_escape(&account.account_number),
            atype = html_escape(&account.account_type),
            status = html_escape(&account.status),
        ));
    }

    if rows.is_empty() {
        rows = format!(
            r#"<div class="empty-state"><p>{}</p></div>"#,
            t.acc_no_indexa
        );
    }

    let body = format!(
        r#"<div class="page-header">
            <h1>{title}</h1>
            <p>{subtitle}</p>
        </div>
        <div class="card" style="max-width: 32rem;">
            <div class="card-body">
                <form method="POST" action="{base}/leanfin/accounts/indexa/link">
                    {rows}
                    <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                        <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                        <button type="submit" style="flex:1">{link}</button>
                    </div>
                </form>
            </div>
        </div>"#,
        title = t.acc_indexa_link_title,
        subtitle = t.acc_indexa_link_subtitle,
        cancel = t.set_cancel,
        link = t.acc_indexa_link_submit,
    );

    Html(render_page(
        &format!("LeanFin — {}", t.accounts),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
    .into_response()
}

/// Selected accounts arrive as one checkbox per account, named `acct_{number}`.
///
/// A repeated `account_numbers` field would be the obvious encoding, but axum's
/// `Form` uses `serde_urlencoded`, which cannot deserialize repeated keys into a
/// `Vec`. A flat map sidesteps that without pulling in another extractor.
#[derive(Deserialize)]
struct IndexaLinkForm {
    #[serde(flatten)]
    fields: std::collections::HashMap<String, String>,
}

const INDEXA_CHECKBOX_PREFIX: &str = "acct_";

impl IndexaLinkForm {
    fn selected(&self) -> Vec<&str> {
        self.fields
            .keys()
            .filter_map(|k| k.strip_prefix(INDEXA_CHECKBOX_PREFIX))
            .collect()
    }
}

async fn indexa_link_submit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Form(form): Form<IndexaLinkForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    let token = match settings::get_indexa_token(&state.pool, &state.config, user_id.0).await {
        Ok(tok) => tok,
        Err(_) => return Redirect::to(&format!("{base}/leanfin/settings")).into_response(),
    };

    // Only accept account numbers the token actually owns — never trust the
    // form, which could otherwise inject arbitrary values into account_uid.
    let remote = match super::services::indexa::list_accounts(&token).await {
        Ok(accounts) => accounts,
        Err(e) => {
            tracing::error!("Indexa: failed to list accounts: {e:#}");
            return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
        }
    };

    let selected = form.selected();
    for account in &remote {
        if !selected.contains(&account.account_number.as_str()) {
            continue;
        }

        let name = format!("Indexa {}", account.account_number);
        let currency = account.currency.as_deref().unwrap_or("EUR");

        // Personal API tokens do not expire, so session_expires_at gets the same
        // far-future sentinel manual accounts use and reauth never applies.
        let result = sqlx::query(
            r#"INSERT INTO leanfin_accounts
               (user_id, bank_name, bank_country, session_id, account_uid, session_expires_at,
                account_type, account_name, asset_category, balance_currency)
               VALUES (?, 'Indexa Capital', 'ES', '', ?, '9999-12-31T00:00:00Z',
                       'indexa', ?, 'investment', ?)
               ON CONFLICT(account_uid) DO NOTHING"#,
        )
        .bind(user_id.0)
        .bind(&account.account_number)
        .bind(&name)
        .bind(currency)
        .execute(&state.pool)
        .await;

        match result {
            Ok(r) if r.rows_affected() > 0 => {
                let account_id = r.last_insert_rowid();
                tracing::info!("Linked Indexa account for user {}", user_id.0);

                // Pull the full valuation history so the balance-evolution chart
                // starts at the account's opening date, not at link time.
                let row: Option<crate::models::Account> = sqlx::query_as(
                    "SELECT id, user_id, bank_name, bank_country, iban, session_id, account_uid, session_expires_at, balance_amount, balance_currency, account_type, account_name, asset_category, color, archived, created_at FROM leanfin_accounts WHERE id = ?",
                )
                .bind(account_id)
                .fetch_optional(&state.pool)
                .await
                .unwrap_or(None);

                if let Some(row) = row {
                    match super::services::sync::backfill_indexa_history(&state.pool, &token, &row)
                        .await
                    {
                        Ok(n) => tracing::info!("Indexa: backfilled {n} balance snapshots"),
                        Err(e) => tracing::warn!("Indexa: history backfill failed: {e:#}"),
                    }
                }
            }
            Ok(_) => {}
            Err(e) => tracing::error!("Failed to link Indexa account: {e}"),
        }
    }

    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

//! Invest tab: where did this year's savings come from?
//!
//! The figures come from `services::invest` (pure engine + loader); this module
//! renders them, owns the money-moved forms, the tracking opt-in, the archive
//! confirmation that keeps the identity honest, and the deposit rules.

use axum::{
    Extension, Form, Router,
    extract::{Path, Query, State},
    response::{Html, IntoResponse, Redirect},
    routing::{get, post},
};
use chrono::{Datelike, NaiveDate};
use serde::Deserialize;

use super::dashboard::leanfin_nav;
use super::ops::{self, InvestError, NewFlow, Tracking};
use super::services::balance::record_balance_snapshot;
use super::services::invest::{self as engine, Report};
use myapps_core::auth::UserId;
use myapps_core::components::{call_script, html_escape};
use myapps_core::i18n::Lang;
use myapps_core::layout::render_page;
use myapps_core::routes::AppState;

const INVEST_JS: &str = include_str!("../static/invest.js");

/// A tracked manual account that gained more than this share of its value and
/// has no money moved all year is probably missing a deposit.
const FORGOTTEN_DEPOSIT_SHARE: f64 = 0.03;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/invest", get(page))
        .route("/invest/data", get(data))
        .route("/invest/flows", post(flow_create))
        .route("/invest/flows/{id}/delete", post(flow_delete))
        .route("/invest/rules", post(rule_create))
        .route("/invest/rules/{id}/delete", post(rule_delete))
        .route(
            "/invest/suggestions/{txn_id}/confirm",
            post(suggestion_confirm),
        )
        .route(
            "/invest/suggestions/{txn_id}/dismiss",
            post(suggestion_dismiss),
        )
        .route("/accounts/{id}/track", get(track_form).post(track_submit))
        .route("/accounts/{id}/untrack", post(untrack))
        .route(
            "/accounts/{id}/archive-confirm",
            get(archive_confirm_form).post(archive_confirm_submit),
        )
}

// ── Formatting ──────────────────────────────────────────────────

/// `1,234.56`, with a real minus sign for negatives and no `-0.00`.
fn money(v: f64) -> String {
    let s = format!("{:.2}", v.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, "00"));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let neg = v < 0.0 && (v.abs() >= 0.005);
    format!("{}{grouped}.{frac}", if neg { "\u{2212}" } else { "" })
}

fn signed(v: f64) -> String {
    if v >= 0.005 {
        format!("+{}", money(v))
    } else {
        money(v)
    }
}

fn tone(v: f64) -> &'static str {
    if v >= 0.005 {
        "leanfin-invest-pos"
    } else if v <= -0.005 {
        "leanfin-invest-neg"
    } else {
        ""
    }
}

/// Fill `{placeholders}` in a translated string. Values must already be escaped.
fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    pairs.iter().fold(template.to_string(), |s, (k, v)| {
        s.replace(&format!("{{{k}}}"), v)
    })
}

fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()
}

/// An optional number as a form posts it: empty is none, a comma decimal is
/// accepted, anything else that is not a number is an error.
pub(crate) fn parse_opt_f64(s: &str) -> Result<Option<f64>, ()> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    s.replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(Some)
        .ok_or(())
}

fn error_code(e: &InvestError) -> &'static str {
    match e {
        InvestError::NotTracked => "not_tracked",
        InvestError::IndexaManaged => "indexa",
        InvestError::NotManual => "not_manual",
        InvestError::NotEur => "not_eur",
        InvestError::ReadOnly => "read_only",
        InvestError::ZeroAmount => "zero",
        InvestError::TaxOnDeposit => "tax_deposit",
        InvestError::TaxTooLarge => "tax_large",
        InvestError::Invalid => "invalid",
        InvestError::Db(_) => "db",
    }
}

/// The translated text for an `InvestError`. Also used by the Update value form.
pub fn error_text(lang: Lang, e: &InvestError) -> &'static str {
    error_code_text(lang, error_code(e))
}

fn error_code_text(lang: Lang, code: &str) -> &'static str {
    let t = super::i18n::t(lang);
    match code {
        "not_tracked" => t.inv_err_not_tracked,
        "indexa" => t.inv_err_indexa,
        "not_manual" => t.inv_err_not_manual,
        "not_eur" => t.inv_err_not_eur,
        "read_only" => t.inv_err_read_only,
        "zero" => t.inv_err_zero,
        "tax_deposit" => t.inv_err_tax_deposit,
        "tax_large" => t.inv_err_tax_large,
        "date" => t.inv_err_date,
        "db" => t.inv_err_db,
        _ => t.inv_err_invalid,
    }
}

// ── Page ────────────────────────────────────────────────────────

#[derive(Deserialize, Default)]
struct PageParams {
    /// Lenient: it arrives in a URL a person can edit.
    year: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize, Default)]
struct DataParams {
    year: Option<String>,
}

/// The year to show: the one asked for if it is sensible, else the one that
/// contains the cut date (in early January that is still last year).
async fn resolve_year(
    pool: &sqlx::SqlitePool,
    user_id: i64,
    asked: Option<&str>,
) -> anyhow::Result<(i32, Option<(NaiveDate, String)>)> {
    let today = chrono::Local::now().date_naive();
    let cut = engine::cut_date(pool, user_id).await?;
    let default = cut.as_ref().map_or(today.year(), |c| c.0.year());
    let year = asked
        .and_then(|y| y.parse::<i32>().ok())
        .filter(|y| (1990..=today.year()).contains(y))
        .unwrap_or(default);
    Ok((year, cut))
}

async fn first_year(pool: &sqlx::SqlitePool, user_id: i64) -> Option<i32> {
    let d: Option<String> = sqlx::query_scalar(
        "SELECT MIN(s.date) FROM leanfin_balance_snapshots s \
         JOIN leanfin_accounts a ON a.id = s.account_id WHERE a.user_id = ?",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .ok()
    .flatten();
    d.and_then(|d| d.get(..4)?.parse().ok())
}

async fn page(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Query(params): Query<PageParams>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let (year, _) = match resolve_year(&state.pool, user_id.0, params.year.as_deref()).await {
        Ok(x) => x,
        Err(e) => {
            tracing::error!("Invest: could not resolve the year: {e:#}");
            (chrono::Local::now().year(), None)
        }
    };
    let this_year = chrono::Local::now().year();
    let first = first_year(&state.pool, user_id.0).await.unwrap_or(year);

    let step = |label: &str, target: i32, enabled: bool, glyph: &str| {
        if enabled {
            format!(
                r#"<a class="btn btn-secondary leanfin-invest-year-btn" href="{base}/leanfin/invest?year={target}" aria-label="{label}">{glyph}</a>"#
            )
        } else {
            format!(
                r#"<span class="btn btn-secondary leanfin-invest-year-btn leanfin-invest-year-off" aria-hidden="true">{glyph}</span>"#
            )
        }
    };
    let prev = step(t.inv_prev_year, year - 1, year > first, "\u{25C0}");
    let next = step(t.inv_next_year, year + 1, year < this_year, "\u{25B6}");

    let banner = params
        .error
        .as_deref()
        .map(|c| {
            format!(
                r#"<div class="alert alert-error">{}</div>"#,
                error_code_text(lang, c)
            )
        })
        .unwrap_or_default();

    let body = format!(
        r##"<div class="page-header">
            <h1>{title}</h1>
            <p>{subtitle}</p>
        </div>
        {banner}
        <div class="leanfin-invest-year">{prev}<strong>{year}</strong>{next}</div>
        <div id="invest-root" data-all="{all}">
            <div id="invest-data"
                 hx-get="{base}/leanfin/invest/data?year={year}"
                 hx-trigger="load, sync-done from:body"></div>
        </div>
        <script src="{base}/static/chart.min.js?v={sv}"></script>
        <script>{js}</script>"##,
        title = t.inv_title,
        subtitle = t.inv_subtitle,
        all = html_escape(t.inv_all),
        sv = state.config.static_version,
        js = INVEST_JS,
    );

    Html(render_page(
        &format!("LeanFin \u{2014} {}", t.invest),
        &leanfin_nav(base, "invest", lang),
        &body,
        &state.config,
        lang,
    ))
}

#[derive(sqlx::FromRow)]
struct FlowRow {
    id: i64,
    date: String,
    amount: f64,
    tax: f64,
    source: String,
    note: Option<String>,
    account: String,
    /// Dated on or before the account's start: stored, but the engine skips it.
    ignored: bool,
}

#[derive(sqlx::FromRow)]
struct NameRow {
    id: i64,
    name: String,
}

#[derive(sqlx::FromRow)]
struct RuleRow {
    id: i64,
    pattern: String,
    account: String,
}

async fn data(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Query(params): Query<DataParams>,
) -> Html<String> {
    let t = super::i18n::t(lang);
    match build(&state, user_id.0, lang, params.year.as_deref()).await {
        Ok(html) => Html(html),
        Err(e) => {
            // Not the usual empty default: a missing account is a wrong number.
            tracing::error!("Invest: could not build the figures: {e:#}");
            Html(format!(
                r#"<div class="card"><div class="alert alert-error">{}</div></div>"#,
                t.inv_error
            ))
        }
    }
}

async fn build(
    state: &AppState,
    user_id: i64,
    lang: Lang,
    asked: Option<&str>,
) -> anyhow::Result<String> {
    let pool = &state.pool;
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let (year, cut) = resolve_year(pool, user_id, asked).await?;
    let Some((cut_date, cut_name)) = cut else {
        return Ok(format!(
            r#"<div class="card"><div class="empty-state"><p>{}</p></div></div>"#,
            t.inv_no_data
        ));
    };
    let series = engine::load(pool, user_id, year).await?;
    let report = engine::analyse(&series, year, cut_date);
    let year_end = NaiveDate::from_ymd_opt(year, 12, 31).unwrap();

    let waiting = if cut_date < year_end {
        format!(
            r#"<p class="text-sm text-secondary">{}</p>"#,
            fill(
                t.inv_as_of,
                &[
                    ("date", &cut_date.format("%Y-%m-%d").to_string()),
                    ("account", &html_escape(&cut_name)),
                ]
            )
        )
    } else {
        String::new()
    };

    let mut html = String::new();
    if report.months.is_empty() {
        html.push_str(&format!(
            r#"<div class="card"><div class="card-body">{waiting}<p>{}</p></div></div>"#,
            t.inv_no_data
        ));
    } else {
        html.push_str(&savings_card(t, &report, &waiting));
        html.push_str(&accounts_card(t, &report, &series, year));
        html.push_str(&format!(
            r#"<div class="card mt-2">
                <div class="card-header"><h2>{}</h2>
                    <select id="invest-account" class="txn-filter-select" aria-label="{}"></select></div>
                <div class="chart-container"><canvas id="invest-value-canvas"></canvas></div>
                <div class="chart-container"><canvas id="invest-gain-canvas"></canvas></div>
            </div>"#,
            t.inv_chart, t.inv_flow_account,
        ));
    }

    // Money moved: the year's flows, newest first.
    let flows: Vec<FlowRow> = sqlx::query_as(
        r#"SELECT f.id, f.date, f.amount, f.tax, f.source, f.note,
                  COALESCE(a.account_name, a.bank_name) AS account,
                  f.date <= i.tracked_since AS ignored
           FROM leanfin_investment_flows f
           JOIN leanfin_accounts a ON a.id = f.account_id
           JOIN leanfin_investments i ON i.account_id = f.account_id
           WHERE a.user_id = ? AND f.date >= ? AND f.date <= ?
           ORDER BY f.date DESC, f.id DESC"#,
    )
    .bind(user_id)
    .bind(format!("{year}-01-01"))
    .bind(format!("{year}-12-31"))
    .fetch_all(pool)
    .await?;
    let tracked_manual: Vec<NameRow> = sqlx::query_as(
        r#"SELECT a.id, COALESCE(a.account_name, a.bank_name) AS name
           FROM leanfin_accounts a JOIN leanfin_investments i ON i.account_id = a.id
           WHERE a.user_id = ? AND a.account_type = 'manual' AND a.archived = 0
           ORDER BY a.id"#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let untracked: Vec<NameRow> = sqlx::query_as(
        r#"SELECT id, COALESCE(account_name, bank_name) AS name FROM leanfin_accounts
           WHERE user_id = ? AND account_type = 'manual' AND archived = 0
             AND asset_category IN ('investment', 'crypto')
             AND id NOT IN (SELECT account_id FROM leanfin_investments)
           ORDER BY id"#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let rules: Vec<RuleRow> = sqlx::query_as(
        r#"SELECT r.id, r.pattern, COALESCE(a.account_name, a.bank_name) AS account
           FROM leanfin_investment_rules r JOIN leanfin_accounts a ON a.id = r.account_id
           WHERE r.user_id = ? ORDER BY r.id"#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let pending = pending_suggestions(pool, user_id, year).await?;

    html.push_str(&money_moved_card(
        t,
        base,
        year,
        &flows,
        &tracked_manual,
        &pending,
    ));
    html.push_str(&untracked_card(t, base, &untracked));
    html.push_str(&rules_card(
        t,
        base,
        year,
        &rules,
        !tracked_manual.is_empty(),
    ));

    let has_dividends = report.lines.dividends.abs() >= 0.005;
    let payload = serde_json::json!({
        "year": year,
        "months": report.months,
        "accounts": series
            .iter()
            .filter(|s| s.kind == engine::Kind::Invest && s.baseline <= year_end)
            .map(|s| (s.id, s.name.clone()))
            .collect::<Vec<_>>(),
        "points": report.points,
        "flows": flows
            .iter()
            .filter(|f| !f.ignored)
            .map(|f| serde_json::json!({"date": f.date, "account": f.account, "amount": f.amount, "tax": f.tax}))
            .collect::<Vec<_>>(),
        "trackedManual": tracked_manual.iter().map(|a| (a.id, a.name.clone())).collect::<Vec<_>>(),
        "hasDividends": has_dividends,
        "labels": {
            "earnings": t.inv_earnings, "gain": t.inv_gain, "price": t.inv_price,
            "dividends": t.inv_dividends, "tax": t.inv_tax_short, "unsplit": t.inv_unsplit_short,
            "cumulative": t.inv_cumulative, "invested": t.inv_invested, "value": t.inv_value,
        },
    });
    html.push_str(&call_script("window.updateInvestCharts", &payload));
    Ok(html)
}

fn savings_card(t: &super::i18n::Translations, r: &Report, waiting: &str) -> String {
    let l = &r.lines;
    let from = |label: &str| match &r.split_from {
        Some(d) => format!(
            r#"{label} <span class="text-secondary text-sm">{}</span>"#,
            fill(t.inv_from, &[("date", d)])
        ),
        None => label.to_string(),
    };
    let line = |label: String, v: f64, muted: bool| {
        format!(
            r#"<li class="{}"><span>{label}</span><span class="{}">{}</span></li>"#,
            if muted { "leanfin-invest-muted" } else { "" },
            tone(v),
            signed(v)
        )
    };

    let mut lines = String::new();
    if r.no_bank_before.is_none() {
        lines.push_str(&line(from(t.inv_earnings), l.earnings, false));
        if l.dividends.abs() >= 0.005 {
            lines.push_str(&line(from(t.inv_dividends), l.dividends, false));
            lines.push_str(&line(from(t.inv_price), l.price, false));
        } else {
            lines.push_str(&line(from(t.inv_gain), l.gain, false));
        }
        lines.push_str(&line(from(t.inv_tax), l.tax, false));
    }
    if l.unsplit.abs() >= 0.005 {
        let why = match (&r.no_bank_before, &r.split_from) {
            (Some(d), _) => fill(t.inv_no_bank, &[("date", d)]),
            (None, Some(d)) => fill(t.inv_unsplit, &[("date", d)]),
            (None, None) => t.inv_unsplit_short.to_string(),
        };
        lines.push_str(&line(why, l.unsplit, true));
    }
    let split_note = match (&r.split_from, &r.split_by) {
        (Some(d), Some(by)) => format!(
            r#"<p class="text-sm text-secondary">{}</p>"#,
            fill(
                t.inv_split_by,
                &[("date", d), ("account", &html_escape(by))]
            )
        ),
        _ => String::new(),
    };
    let edges: String = r
        .edges
        .iter()
        .map(|e| {
            let text = match &e.last {
                Some(d) => fill(
                    t.inv_edge,
                    &[("account", &html_escape(&e.account)), ("date", d)],
                ),
                None => fill(t.inv_edge_none, &[("account", &html_escape(&e.account))]),
            };
            format!(
                r#"<li>{} <span class="text-secondary">({})</span></li>"#,
                text, e.edge
            )
        })
        .collect();
    let edges = if edges.is_empty() {
        String::new()
    } else {
        format!(r#"<ul class="text-sm leanfin-invest-edges">{edges}</ul>"#)
    };

    format!(
        r#"<div class="card">
            <div class="card-header"><h2>{title}</h2></div>
            <div class="card-body">
                {waiting}
                <div class="leanfin-invest-headline {tone}">{headline}</div>
                <p class="text-sm text-secondary">{hint}</p>
                <ul class="leanfin-invest-lines">{lines}</ul>
                {split_note}{edges}
                <p class="text-sm text-secondary">{pretax}</p>
            </div>
            <div class="chart-container"><canvas id="invest-savings-canvas"></canvas></div>
            <div id="invest-month" class="card-body leanfin-invest-month" style="display:none"></div>
        </div>"#,
        title = t.inv_savings,
        tone = tone(r.headline),
        headline = signed(r.headline),
        hint = t.inv_savings_hint,
        pretax = t.inv_pretax,
    )
}

fn accounts_card(
    t: &super::i18n::Translations,
    r: &Report,
    series: &[engine::Series],
    year: i32,
) -> String {
    if r.accounts.is_empty() {
        return String::new();
    }
    let rows: String = r
        .accounts
        .iter()
        .map(|a| {
            let had_flows = series
                .iter()
                .find(|s| s.id == a.id)
                .is_some_and(|s| s.flows.iter().any(|f| f.date.year() == year));
            let forgot = a.gain_year > FORGOTTEN_DEPOSIT_SHARE * a.value.abs()
                && a.value > 0.0
                && !had_flows
                && series.iter().any(|s| s.id == a.id && s.manual);
            let warn = if forgot {
                format!(
                    r#"<div class="text-sm leanfin-invest-neg">{}</div>"#,
                    fill(t.inv_forgot, &[("gain", &money(a.gain_year))])
                )
            } else {
                String::new()
            };
            let ret = a
                .return_pct
                .map_or("\u{2014}".to_string(), |p| format!("{}%", signed(p)));
            format!(
                r#"<tr>
                    <td class="leanfin-invest-name">{name}{warn}</td>
                    <td class="leanfin-invest-num"><span class="leanfin-invest-lbl">{c_value}</span>{value}</td>
                    <td class="leanfin-invest-num"><span class="leanfin-invest-lbl">{c_invested}</span>{invested}</td>
                    <td class="leanfin-invest-num {gt}"><span class="leanfin-invest-lbl">{c_gain}</span>{gain}</td>
                    <td class="leanfin-invest-num"><span class="leanfin-invest-lbl">{c_return}</span>{ret}</td>
                    <td class="leanfin-invest-num {tt}"><span class="leanfin-invest-lbl">{c_total}</span>{total}</td>
                </tr>"#,
                name = html_escape(&a.name),
                value = money(a.value),
                invested = money(a.invested),
                gain = signed(a.gain_year),
                gt = tone(a.gain_year),
                total = signed(a.gain_total),
                tt = tone(a.gain_total),
                c_value = t.inv_col_value,
                c_invested = t.inv_col_invested,
                c_gain = t.inv_col_gain,
                c_return = t.inv_col_return,
                c_total = t.inv_col_gain_total,
            )
        })
        .collect();
    format!(
        r#"<div class="card mt-2">
            <div class="card-header"><h2>{title}</h2></div>
            <table class="leanfin-invest-table table-cards">
                <thead><tr><th>{c_account}</th><th>{c_value}</th><th>{c_invested}</th><th>{c_gain}</th><th>{c_return}</th><th>{c_total}</th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
            <p class="card-body text-sm text-secondary">{pretax}</p>
        </div>"#,
        title = t.inv_accounts,
        c_account = t.inv_col_account,
        c_value = t.inv_col_value,
        c_invested = t.inv_col_invested,
        c_gain = t.inv_col_gain,
        c_return = t.inv_col_return,
        c_total = t.inv_col_gain_total,
        pretax = t.inv_pretax,
    )
}

fn money_moved_card(
    t: &super::i18n::Translations,
    base: &str,
    year: i32,
    flows: &[FlowRow],
    tracked_manual: &[NameRow],
    pending: &[Pending],
) -> String {
    let rows: String = flows
        .iter()
        .map(|f| {
            let action = if f.source == "indexa" {
                format!(r#"<span class="text-sm text-secondary">{}</span>"#, t.inv_flow_imported)
            } else {
                format!(
                    r#"<form method="POST" action="{base}/leanfin/invest/flows/{id}/delete" onsubmit="return confirm('{confirm}')" style="display:inline">
                        <input type="hidden" name="year" value="{year}">
                        <button type="submit" class="leanfin-btn-icon leanfin-btn-icon-danger" aria-label="{del}" title="{del}">{icon}</button>
                    </form>"#,
                    id = f.id,
                    confirm = t.inv_flow_delete_confirm,
                    del = t.inv_flow_delete,
                    icon = super::icons::TRASH,
                )
            };
            let mut tax = if f.tax > 0.0 {
                format!(" ({} {})", t.inv_tax_short, money(f.tax))
            } else {
                String::new()
            };
            if f.ignored {
                tax.push_str(&format!(
                    r#" <span class="text-sm text-secondary">{}</span>"#,
                    t.inv_flow_ignored
                ));
            }
            format!(
                r#"<li><span class="leanfin-invest-flow-date">{date}</span>
                    <span class="leanfin-invest-flow-acc">{account}{note}</span>
                    <span class="{tone}">{amount}{tax}</span>{action}</li>"#,
                date = html_escape(&f.date),
                account = html_escape(&f.account),
                note = f
                    .note
                    .as_deref()
                    .map(|n| {
                        // The two notes the app writes itself are shown in the user's language.
                        let n = match n {
                            ops::OPENING_NOTE => t.inv_note_opening,
                            ops::TRANSFER_NOTE => t.inv_note_transfer,
                            other => other,
                        };
                        format!(r#" <span class="text-secondary">{}</span>"#, html_escape(n))
                    })
                    .unwrap_or_default(),
                tone = tone(f.amount),
                amount = signed(f.amount),
            )
        })
        .collect();
    let list = if rows.is_empty() {
        format!(r#"<p class="text-secondary">{}</p>"#, t.inv_flow_none)
    } else {
        format!(r#"<ul class="leanfin-invest-flows">{rows}</ul>"#)
    };
    let today = chrono::Local::now().format("%Y-%m-%d");
    let form = if tracked_manual.is_empty() {
        String::new()
    } else {
        format!(
            r#"<form method="POST" action="{base}/leanfin/invest/flows" class="leanfin-invest-flow-form">
                <input type="hidden" name="year" value="{year}">
                <select id="invest-flow-account" name="account_id" required aria-label="{acc}"></select>
                <input type="date" name="date" required value="{today}" aria-label="{date}">
                <input type="number" name="amount" step="0.01" required placeholder="{amount}" aria-label="{amount}">
                <input type="number" name="tax" step="0.01" min="0" placeholder="{tax}" aria-label="{tax}">
                <input type="text" name="note" maxlength="200" placeholder="{note}" aria-label="{note}">
                <button type="submit">{add}</button>
            </form>
            <p class="text-sm text-secondary">{hint}</p>"#,
            acc = t.inv_flow_account,
            date = t.inv_flow_date,
            amount = t.inv_flow_amount,
            tax = t.inv_flow_tax,
            note = t.inv_flow_note,
            add = t.inv_flow_add,
            hint = t.inv_flow_hint,
        )
    };
    let sugg = if pending.is_empty() {
        String::new()
    } else {
        let items: String = pending
            .iter()
            .map(|p| {
                let what = match &p.redate {
                    Some(_) => fill(t.inv_sugg_redate, &[("date", &html_escape(&p.date))]),
                    None => t.inv_sugg_new.to_string(),
                };
                format!(
                    r#"<li><span>{date} {desc}</span> <span>{amount} → {account}</span> <em class="text-sm">{what}</em>
                    <form method="POST" action="{base}/leanfin/invest/suggestions/{id}/confirm" style="display:inline"><input type="hidden" name="year" value="{year}"><button type="submit">{confirm}</button></form>
                    <form method="POST" action="{base}/leanfin/invest/suggestions/{id}/dismiss" style="display:inline"><input type="hidden" name="year" value="{year}"><button type="submit" class="leanfin-invest-quiet">{dismiss}</button></form></li>"#,
                    date = html_escape(&p.date),
                    desc = html_escape(&p.description),
                    amount = money(p.amount),
                    account = html_escape(&p.account),
                    id = p.txn_id,
                    confirm = t.inv_sugg_confirm,
                    dismiss = t.inv_sugg_dismiss,
                )
            })
            .collect();
        format!(
            r#"<h3>{}</h3><p class="text-sm text-secondary">{}</p><ul class="leanfin-invest-flows">{items}</ul>"#,
            t.inv_sugg_title, t.inv_sugg_hint
        )
    };
    format!(
        r#"<div class="card mt-2"><div class="card-header"><h2>{title}</h2></div>
            <div class="card-body">{sugg}{list}{form}</div></div>"#,
        title = t.inv_money_moved,
    )
}

fn untracked_card(t: &super::i18n::Translations, base: &str, untracked: &[NameRow]) -> String {
    if untracked.is_empty() {
        return String::new();
    }
    let items: String = untracked
        .iter()
        .map(|a| {
            format!(
                r#"<li><span>{}</span> <a class="btn btn-secondary" href="{base}/leanfin/accounts/{}/track">{}</a></li>"#,
                html_escape(&a.name),
                a.id,
                t.inv_start_tracking
            )
        })
        .collect();
    format!(
        r#"<div class="card mt-2"><div class="card-header"><h2>{}</h2></div>
            <div class="card-body"><p class="text-sm text-secondary">{}</p>
            <ul class="leanfin-invest-flows">{items}</ul></div></div>"#,
        t.inv_untracked, t.inv_untracked_hint
    )
}

fn rules_card(
    t: &super::i18n::Translations,
    base: &str,
    year: i32,
    rules: &[RuleRow],
    can_add: bool,
) -> String {
    if rules.is_empty() && !can_add {
        return String::new();
    }
    let items: String = rules
        .iter()
        .map(|r| {
            format!(
                r#"<li><span>"{}" → {}</span>
                <form method="POST" action="{base}/leanfin/invest/rules/{}/delete" style="display:inline"><input type="hidden" name="year" value="{year}">
                <button type="submit" class="leanfin-btn-icon leanfin-btn-icon-danger" aria-label="{del}" title="{del}">{icon}</button></form></li>"#,
                html_escape(&r.pattern),
                html_escape(&r.account),
                r.id,
                del = t.inv_rule_delete,
                icon = super::icons::TRASH,
            )
        })
        .collect();
    let form = if can_add {
        format!(
            r#"<form method="POST" action="{base}/leanfin/invest/rules" class="leanfin-invest-flow-form">
                <input type="hidden" name="year" value="{year}">
                <input type="text" name="pattern" required maxlength="100" placeholder="{pattern}" aria-label="{pattern}">
                <select id="invest-rule-account" name="account_id" required aria-label="{acc}"></select>
                <button type="submit">{add}</button>
            </form>"#,
            pattern = t.inv_rule_pattern,
            acc = t.inv_flow_account,
            add = t.inv_rule_add,
        )
    } else {
        String::new()
    };
    format!(
        r#"<div class="card mt-2"><div class="card-header"><h2>{}</h2></div>
            <div class="card-body"><p class="text-sm text-secondary">{}</p>
            <ul class="leanfin-invest-flows">{items}</ul>{form}</div></div>"#,
        t.inv_rules, t.inv_rules_hint
    )
}

// ── Flows ───────────────────────────────────────────────────────

#[derive(Deserialize)]
struct FlowForm {
    account_id: i64,
    date: String,
    amount: String,
    #[serde(default)]
    tax: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    year: String,
}

fn back(base: &str, year: &str, error: Option<&str>) -> Redirect {
    let y: Option<i32> = year.parse().ok();
    let mut url = format!("{base}/leanfin/invest");
    let mut q = Vec::new();
    if let Some(y) = y {
        q.push(format!("year={y}"));
    }
    if let Some(e) = error {
        q.push(format!("error={e}"));
    }
    if !q.is_empty() {
        url.push('?');
        url.push_str(&q.join("&"));
    }
    Redirect::to(&url)
}

async fn flow_create(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Form(form): Form<FlowForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let (Ok(Some(amount)), Ok(tax)) = (parse_opt_f64(&form.amount), parse_opt_f64(&form.tax))
    else {
        return back(base, &form.year, Some("invalid"));
    };
    let Some(date) = parse_date(&form.date) else {
        return back(base, &form.year, Some("date"));
    };
    let result = async {
        let mut conn = state.pool.acquire().await?;
        let flow = NewFlow {
            account_id: form.account_id,
            date,
            amount,
            tax: tax.unwrap_or(0.0),
            source: "manual",
            note: Some(form.note.trim()),
        };
        ops::record_investment_flow(&mut conn, user_id.0, &flow).await
    }
    .await;
    match result {
        Ok(()) => back(base, &form.year, None),
        Err(e) => back(base, &form.year, Some(error_code(&e))),
    }
}

#[derive(Deserialize)]
struct YearForm {
    #[serde(default)]
    year: String,
}

async fn flow_delete(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(id): Path<i64>,
    Form(form): Form<YearForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    match ops::delete_investment_flow(&state.pool, user_id.0, id).await {
        Ok(()) => back(base, &form.year, None),
        Err(e) => back(base, &form.year, Some(error_code(&e))),
    }
}

// ── Tracking ────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
struct TrackRow {
    name: String,
    tracked_since: Option<String>,
    account_type: String,
}

#[derive(Deserialize)]
struct TrackForm {
    since: String,
    #[serde(default)]
    funded: String,
}

async fn track_row(pool: &sqlx::SqlitePool, user_id: i64, id: i64) -> Option<TrackRow> {
    sqlx::query_as(
        r#"SELECT COALESCE(a.account_name, a.bank_name) AS name, i.tracked_since, a.account_type
           FROM leanfin_accounts a LEFT JOIN leanfin_investments i ON i.account_id = a.id
           WHERE a.id = ? AND a.user_id = ?"#,
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None)
    .filter(|r: &TrackRow| r.account_type == "manual")
}

#[allow(clippy::too_many_arguments)]
fn render_track(
    state: &AppState,
    lang: Lang,
    id: i64,
    row: &TrackRow,
    since: &str,
    ask: Option<NaiveDate>,
    error: Option<&str>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let title = if row.tracked_since.is_some() {
        t.inv_track_change
    } else {
        t.inv_track_title
    };
    let question = ask
        .map(|first| {
            format!(
                r#"<p><strong>{q}</strong></p>
                <p class="text-sm text-secondary">{first}</p>
                <label><input type="radio" name="funded" value="yes" required> {yes}</label>
                <label><input type="radio" name="funded" value="no"> {no}</label>"#,
                q = t.inv_track_funded_q,
                first = fill(
                    t.inv_track_first_entry,
                    &[("date", &first.format("%Y-%m-%d").to_string())]
                ),
                yes = t.inv_yes,
                no = t.inv_no,
            )
        })
        .unwrap_or_default();
    let err = error
        .map(|e| format!(r#"<div class="alert alert-error">{e}</div>"#))
        .unwrap_or_default();
    let stop = if row.tracked_since.is_some() {
        format!(
            r#"<form method="POST" action="{base}/leanfin/accounts/{id}/untrack" onsubmit="return confirm('{confirm}')" style="margin-top:1rem">
                <button type="submit" class="leanfin-invest-quiet">{stop}</button></form>"#,
            confirm = t.inv_stop_confirm,
            stop = t.inv_stop,
        )
    } else {
        String::new()
    };
    let body = format!(
        r#"<div class="page-header"><h1>{title}</h1><p>{name}</p></div>
        <div class="card" style="max-width: 28rem;"><div class="card-body">
            {err}
            <form method="POST" action="{base}/leanfin/accounts/{id}/track">
                <label for="since">{since_label}</label>
                <input type="date" id="since" name="since" required value="{since}">
                <p class="text-sm text-secondary">{hint}</p>
                {question}
                <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                    <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                    <button type="submit" style="flex:1">{save}</button>
                </div>
            </form>
            {stop}
        </div></div>"#,
        name = html_escape(&row.name),
        since_label = t.inv_track_since,
        since = html_escape(since),
        hint = t.inv_track_hint,
        cancel = t.acc_manual_cancel,
        save = t.inv_track_save,
    );
    Html(render_page(
        &format!("LeanFin \u{2014} {title}"),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
}

async fn track_form(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let Some(row) = track_row(&state.pool, user_id.0, id).await else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };
    // Default: the last entry before 1 January, so "this year" works at once.
    let jan1 = format!("{}-01-01", chrono::Local::now().year());
    let default: Option<String> = sqlx::query_scalar(
        "SELECT MAX(date) FROM leanfin_balance_snapshots WHERE account_id = ? AND date < ?",
    )
    .bind(id)
    .bind(&jan1)
    .fetch_one(&state.pool)
    .await
    .unwrap_or(None);
    let since = row
        .tracked_since
        .clone()
        .or(default)
        .unwrap_or_else(|| jan1.clone());
    render_track(&state, lang, id, &row, &since, None, None).into_response()
}

async fn track_submit(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
    Form(form): Form<TrackForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let Some(row) = track_row(&state.pool, user_id.0, id).await else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };
    let t = super::i18n::t(lang);
    let Some(since) = parse_date(&form.since) else {
        return render_track(
            &state,
            lang,
            id,
            &row,
            &form.since,
            None,
            Some(t.inv_err_date),
        )
        .into_response();
    };
    let funded = match form.funded.as_str() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    };
    match ops::track_investment(&state.pool, user_id.0, id, since, funded).await {
        Ok(Tracking::Done) => Redirect::to(&format!("{base}/leanfin/invest")).into_response(),
        Ok(Tracking::NeedsAnswer(first)) => {
            render_track(&state, lang, id, &row, &form.since, Some(first), None).into_response()
        }
        Err(e) => render_track(
            &state,
            lang,
            id,
            &row,
            &form.since,
            None,
            Some(error_text(lang, &e)),
        )
        .into_response(),
    }
}

async fn untrack(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    match ops::untrack_investment(&state.pool, user_id.0, id).await {
        Ok(()) => Redirect::to(&format!("{base}/leanfin/accounts")).into_response(),
        Err(e) => back(base, "", Some(error_code(&e))).into_response(),
    }
}

// ── Archiving a bank account that still holds money ─────────────

#[derive(sqlx::FromRow)]
struct LatestSnapshot {
    date: String,
    balance: f64,
    balance_type: String,
}

async fn latest_snapshot(pool: &sqlx::SqlitePool, account_id: i64) -> Option<LatestSnapshot> {
    sqlx::query_as(
        "SELECT date, balance, balance_type FROM leanfin_balance_snapshots \
         WHERE account_id = ? ORDER BY date DESC, timestamp DESC, id DESC LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None)
}

#[derive(sqlx::FromRow)]
struct BankRow {
    name: String,
    account_type: String,
    archived: bool,
}

async fn open_bank(pool: &sqlx::SqlitePool, user_id: i64, id: i64) -> Option<BankRow> {
    sqlx::query_as(
        "SELECT COALESCE(account_name, bank_name) AS name, account_type, archived \
         FROM leanfin_accounts WHERE id = ? AND user_id = ?",
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None)
    .filter(|r: &BankRow| r.account_type == "bank" && !r.archived)
}

fn render_archive_confirm(
    state: &AppState,
    lang: Lang,
    id: i64,
    row: &BankRow,
    snap: &LatestSnapshot,
    error: Option<&str>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let err = error
        .map(|e| format!(r#"<div class="alert alert-error">{e}</div>"#))
        .unwrap_or_default();
    let body = format!(
        r#"<div class="page-header"><h1>{title}</h1><p>{name}</p></div>
        <div class="card" style="max-width: 28rem;"><div class="card-body">
            {err}
            <p>{text}</p>
            <form method="POST" action="{base}/leanfin/accounts/{id}/archive-confirm">
                <label for="final_balance">{final_label}</label>
                <input type="number" id="final_balance" name="final_balance" step="0.01" required value="0.00">
                <p class="text-sm text-secondary">{final_hint}</p>
                <label for="date">{date_label}</label>
                <input type="date" id="date" name="date" required min="{min}" max="{today}" value="{today}">
                <div style="display:flex; gap:0.75rem; margin-top:1rem;">
                    <a href="{base}/leanfin/accounts" class="btn btn-secondary">{cancel}</a>
                    <button type="submit" style="flex:1">{archive}</button>
                </div>
            </form>
        </div></div>"#,
        title = t.acc_archive_confirm_title,
        name = html_escape(&row.name),
        text = fill(
            t.acc_archive_confirm_text,
            &[("value", &money(snap.balance))]
        ),
        final_label = t.acc_archive_final,
        final_hint = t.acc_archive_final_hint,
        date_label = t.acc_archive_date,
        min = html_escape(&snap.date),
        cancel = t.acc_manual_cancel,
        archive = t.acc_archive,
    );
    Html(render_page(
        &format!("LeanFin \u{2014} {}", t.acc_archive_confirm_title),
        &leanfin_nav(base, "accounts", lang),
        &body,
        &state.config,
        lang,
    ))
}

async fn archive_confirm_form(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let (Some(row), Some(snap)) = (
        open_bank(&state.pool, user_id.0, id).await,
        latest_snapshot(&state.pool, id).await,
    ) else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };
    render_archive_confirm(&state, lang, id, &row, &snap, None).into_response()
}

#[derive(Deserialize)]
struct ArchiveConfirmForm {
    final_balance: f64,
    date: String,
}

async fn archive_confirm_submit(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
    Form(form): Form<ArchiveConfirmForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let (Some(row), Some(snap)) = (
        open_bank(&state.pool, user_id.0, id).await,
        latest_snapshot(&state.pool, id).await,
    ) else {
        return Redirect::to(&format!("{base}/leanfin/accounts")).into_response();
    };
    let today = chrono::Local::now().date_naive();
    let date = parse_date(&form.date)
        .filter(|d| *d <= today && d.format("%Y-%m-%d").to_string() >= snap.date);
    let (Some(date), true) = (date, form.final_balance.is_finite()) else {
        let msg = fill(
            t.acc_archive_date_error,
            &[("date", &html_escape(&snap.date))],
        );
        return (
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            render_archive_confirm(&state, lang, id, &row, &snap, Some(&msg)),
        )
            .into_response();
    };
    if has_unallocated(&state.pool, user_id.0, id).await {
        return Redirect::to(&format!("{base}/leanfin/accounts?archive_error={id}"))
            .into_response();
    }

    let day = date.format("%Y-%m-%d").to_string();
    let result = async {
        let mut tx = state.pool.begin().await?;
        // An upsert, never delete-and-insert: transactions point at a bank
        // snapshot (`snapshot_id`), and deleting it would break the balance walk.
        // It uses the type of the latest snapshot (a bank has no single type) and
        // its own timestamp, because the usual one for ITAV is "now", which would
        // ignore the date.
        record_balance_snapshot(
            &mut *tx,
            id,
            form.final_balance,
            &snap.balance_type,
            &format!("{day}T23:59:59Z"),
        )
        .await
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        sqlx::query("UPDATE leanfin_balance_snapshots SET balance = ? WHERE account_id = ? AND date = ?")
            .bind(form.final_balance)
            .bind(id)
            .bind(&day)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE leanfin_accounts SET balance_amount = ?, archived = 1 WHERE id = ? AND user_id = ?")
            .bind(form.final_balance)
            .bind(id)
            .bind(user_id.0)
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }
    .await;
    if let Err(e) = result {
        tracing::error!("Archiving account {id} failed: {e:#}");
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            render_archive_confirm(&state, lang, id, &row, &snap, Some(t.inv_err_db)),
        )
            .into_response();
    }
    tracing::info!(
        "Archived account {id} for user {} with a final balance",
        user_id.0
    );
    Redirect::to(&format!("{base}/leanfin/accounts")).into_response()
}

/// True when a transaction of the account is not fully allocated to labels.
pub(crate) async fn has_unallocated(
    pool: &sqlx::SqlitePool,
    user_id: i64,
    account_id: i64,
) -> bool {
    sqlx::query_scalar(
        r#"SELECT EXISTS(
            SELECT 1 FROM leanfin_transactions t
            JOIN leanfin_accounts a ON t.account_id = a.id
            WHERE a.id = ? AND a.user_id = ?
              AND t.id NOT IN (
                SELECT al.transaction_id FROM leanfin_allocations al
                GROUP BY al.transaction_id
                HAVING ABS(SUM(al.amount) - ABS(
                    (SELECT t2.amount FROM leanfin_transactions t2 WHERE t2.id = al.transaction_id)
                )) < 0.01
              )
        )"#,
    )
    .bind(account_id)
    .bind(user_id)
    .fetch_one(pool)
    .await
    .unwrap_or(false)
}

/// What archiving needs to know about an account's value, for `archive_account`.
pub(crate) enum ArchivePath {
    /// Nothing special: archive in one click.
    Direct,
    /// A bank account holding money: confirm a final balance and a date first.
    BankNeedsConfirm,
    /// A tracked investment account holding money: refused.
    InvestRefused,
}

pub(crate) async fn archive_path(pool: &sqlx::SqlitePool, user_id: i64, id: i64) -> ArchivePath {
    let kind: Option<(String, bool)> = sqlx::query_as(
        "SELECT a.account_type, EXISTS(SELECT 1 FROM leanfin_investments i WHERE i.account_id = a.id) \
         FROM leanfin_accounts a WHERE a.id = ? AND a.user_id = ?",
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None);
    let Some((account_type, tracked)) = kind else {
        return ArchivePath::Direct;
    };
    let holds_value = latest_snapshot(pool, id)
        .await
        .is_some_and(|s| s.balance.abs() >= 0.005);
    if !holds_value {
        return ArchivePath::Direct;
    }
    if tracked || account_type == "indexa" {
        ArchivePath::InvestRefused
    } else if account_type == "bank" {
        ArchivePath::BankNeedsConfirm
    } else {
        ArchivePath::Direct
    }
}

// ── Deposit rules and suggestions ───────────────────────────────

#[derive(Deserialize)]
struct RuleForm {
    pattern: String,
    account_id: i64,
    #[serde(default)]
    year: String,
}

async fn rule_create(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Form(form): Form<RuleForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let pattern = form.pattern.trim();
    // Only a tracked manual account can take a typed flow, so only one can be a target.
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM leanfin_accounts a JOIN leanfin_investments i ON i.account_id = a.id \
         WHERE a.id = ? AND a.user_id = ? AND a.account_type = 'manual')",
    )
    .bind(form.account_id)
    .bind(user_id.0)
    .fetch_one(&state.pool)
    .await
    .unwrap_or(false);
    if pattern.is_empty() || pattern.len() > 100 || !ok {
        return back(base, &form.year, Some("invalid"));
    }
    if let Err(e) = sqlx::query(
        "INSERT INTO leanfin_investment_rules (user_id, pattern, account_id) VALUES (?, ?, ?)",
    )
    .bind(user_id.0)
    .bind(pattern)
    .bind(form.account_id)
    .execute(&state.pool)
    .await
    {
        tracing::error!("Creating an investment rule failed: {e:#}");
        return back(base, &form.year, Some("db"));
    }
    back(base, &form.year, None)
}

async fn rule_delete(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(id): Path<i64>,
    Form(form): Form<YearForm>,
) -> impl IntoResponse {
    let _ = sqlx::query("DELETE FROM leanfin_investment_rules WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id.0)
        .execute(&state.pool)
        .await;
    back(&state.config.base_path, &form.year, None)
}

/// A bank transfer a rule recognises as a deposit, waiting for a confirm.
#[derive(Debug)]
pub(crate) struct Pending {
    pub txn_id: i64,
    pub date: String,
    pub description: String,
    pub amount: f64,
    pub account: String,
    pub account_id: i64,
    /// Set when the account already holds a flow of that amount in the same or
    /// the adjacent month: confirming re-dates that flow to the bank's date
    /// instead of adding a second one.
    pub redate: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    txn_id: i64,
    date: String,
    amount: f64,
    description: String,
    account_id: i64,
    account: String,
    counterparty: String,
    pattern: String,
}

fn month_index(d: &str) -> Option<i32> {
    let (y, m) = (
        d.get(0..4)?.parse::<i32>().ok()?,
        d.get(5..7)?.parse::<i32>().ok()?,
    );
    Some(y * 12 + m)
}

/// Bank outflows that match a rule and have not been confirmed or dismissed,
/// from the start of `year` (and after the account's baseline, since flows on or
/// before it are ignored). Nothing is written: a sync never records money
/// behind your back.
pub(crate) async fn pending_suggestions(
    pool: &sqlx::SqlitePool,
    user_id: i64,
    year: i32,
) -> Result<Vec<Pending>, sqlx::Error> {
    let candidates: Vec<Candidate> = sqlx::query_as(
        r#"SELECT t.id AS txn_id, t.date, t.amount, t.description,
                  r.account_id, COALESCE(ia.account_name, ia.bank_name) AS account,
                  COALESCE(t.counterparty, '') AS counterparty, r.pattern
           FROM leanfin_transactions t
           JOIN leanfin_accounts ba ON ba.id = t.account_id AND ba.user_id = ?1 AND ba.account_type = 'bank'
                                       AND COALESCE(ba.balance_currency, 'EUR') = 'EUR'
           JOIN leanfin_investment_rules r ON r.user_id = ?1
           JOIN leanfin_investments i ON i.account_id = r.account_id
           JOIN leanfin_accounts ia ON ia.id = r.account_id
           WHERE t.amount < 0 AND t.date >= ?2 AND t.date <= ?3 AND t.date > i.tracked_since
             AND NOT EXISTS (SELECT 1 FROM leanfin_investment_suggestions_done d WHERE d.transaction_id = t.id)
           ORDER BY t.date DESC, t.id DESC, r.id"#,
    )
    .bind(user_id)
    .bind(format!("{year}-01-01"))
    .bind(format!("{year}-12-31"))
    .fetch_all(pool)
    .await?;

    // Matched here, not in SQL: SQLite's lower() folds ASCII only, so "Aportación"
    // would never meet "APORTACIÓN". Rows come rule-by-rule per transfer, so the
    // first match is the first rule.
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for c in candidates {
        let p = c.pattern.to_lowercase();
        if !(c.description.to_lowercase().contains(&p)
            || c.counterparty.to_lowercase().contains(&p))
            || !seen.insert(c.txn_id)
        {
            continue;
        }
        if out.len() >= 50 {
            break;
        }
        let amount = -c.amount;
        let flows: Vec<(i64, String, f64, String)> = sqlx::query_as(
            "SELECT id, date, amount, source FROM leanfin_investment_flows WHERE account_id = ? AND source != 'indexa'",
        )
        .bind(c.account_id)
        .fetch_all(pool)
        .await?;
        let same = |a: &f64| (a - amount).abs() < 0.005;
        // Already recorded on the bank's own date: nothing to suggest.
        if flows.iter().any(|(_, d, a, _)| *d == c.date && same(a)) {
            continue;
        }
        // Only a flow typed with the balance's date (`form`) can be re-dated; one
        // already moved to a bank date (`manual`) belongs to another transfer. Of
        // those, the closest to this transfer wins.
        let near = flows
            .iter()
            .filter(|(_, _, a, src)| src == "form" && same(a))
            .filter_map(|(id, d, _, _)| {
                let gap = (month_index(d)? - month_index(&c.date)?).abs();
                let days = (parse_date(d)? - parse_date(&c.date)?).num_days().abs();
                (gap <= 1).then_some((gap, days, *id))
            })
            .min()
            .map(|(_, _, id)| id);
        out.push(Pending {
            txn_id: c.txn_id,
            date: c.date,
            description: c.description,
            amount,
            account: c.account,
            account_id: c.account_id,
            redate: near,
        });
    }
    Ok(out)
}

async fn suggestion_confirm(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(txn_id): Path<i64>,
    Form(form): Form<YearForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let year = form
        .year
        .parse::<i32>()
        .unwrap_or_else(|_| chrono::Local::now().year());
    // Recomputed here: the form only names a transaction, never an amount or account.
    let pending = match pending_suggestions(&state.pool, user_id.0, year).await {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("Investment suggestions failed: {e:#}");
            return back(base, &form.year, Some("db"));
        }
    };
    let Some(p) = pending.into_iter().find(|p| p.txn_id == txn_id) else {
        return back(base, &form.year, Some("invalid"));
    };
    let Some(date) = parse_date(&p.date) else {
        return back(base, &form.year, Some("date"));
    };
    let result: Result<(), InvestError> = async {
        let mut tx = state.pool.begin().await?;
        let flow_id = match p.redate {
            Some(flow_id) => {
                sqlx::query("UPDATE leanfin_investment_flows SET date = ?, source = 'manual' WHERE id = ?")
                    .bind(&p.date)
                    .bind(flow_id)
                    .execute(&mut *tx)
                    .await?;
                flow_id
            }
            None => {
                let flow = NewFlow {
                    account_id: p.account_id,
                    date,
                    amount: p.amount,
                    tax: 0.0,
                    source: "manual",
                    note: Some(ops::TRANSFER_NOTE),
                };
                ops::record_investment_flow(&mut tx, user_id.0, &flow).await?;
                sqlx::query_scalar("SELECT last_insert_rowid()")
                    .fetch_one(&mut *tx)
                    .await?
            }
        };
        sqlx::query(
            "INSERT INTO leanfin_investment_suggestions_done (transaction_id, outcome, flow_id) VALUES (?, 'confirmed', ?)",
        )
        .bind(txn_id)
        .bind(flow_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
    .await;
    match result {
        Ok(()) => back(base, &form.year, None),
        Err(e) => back(base, &form.year, Some(error_code(&e))),
    }
}

async fn suggestion_dismiss(
    State(state): State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(txn_id): Path<i64>,
    Form(form): Form<YearForm>,
) -> impl IntoResponse {
    let _ = sqlx::query(
        "INSERT OR IGNORE INTO leanfin_investment_suggestions_done (transaction_id, outcome) \
         SELECT t.id, 'dismissed' FROM leanfin_transactions t \
         JOIN leanfin_accounts a ON a.id = t.account_id WHERE t.id = ? AND a.user_id = ?",
    )
    .bind(txn_id)
    .bind(user_id.0)
    .execute(&state.pool)
    .await;
    back(&state.config.base_path, &form.year, None)
}

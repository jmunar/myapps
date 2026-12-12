use axum::{Extension, Router, response::Html, routing::get};

use myapps_core::auth::UserId;
use myapps_core::i18n::Lang;
use myapps_core::layout::{NavItem, render_page};
use myapps_core::routes::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/", get(index))
}

pub fn voice_nav(base: &str, active: &str, lang: Lang) -> Vec<NavItem> {
    let t = super::i18n::t(lang);
    myapps_core::layout::app_nav(
        base,
        "/voice",
        "VoiceToText",
        active,
        lang,
        &[("", t.jobs, "jobs"), ("/new", t.new, "new")],
    )
}

async fn index(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let rows = super::jobs::render_jobs_tbody(&state.pool, base, user_id, lang).await;

    let empty_msg = if rows.is_empty() {
        format!(r#"<p class="empty-state">{}</p>"#, t.jobs_empty)
    } else {
        String::new()
    };

    let body = format!(
        r##"<div class="page-header">
            <div class="page-header-row">
                <h1>{title}</h1>
                <a href="{base}/voice/new" class="btn btn-primary">{new_btn}</a>
            </div>
            <p>{subtitle}</p>
        </div>
        <div class="card">
            {empty_msg}
            <div hx-get="{base}/voice/jobs/list"
                 hx-trigger="every 5s [document.querySelector('.status-pending,.status-processing')]"
                 hx-target="#voice-jobs-body">
            </div>
            <table class="table-cards">
                <thead>
                    <tr>
                        <th>{col_file}</th>
                        <th>{col_status}</th>
                        <th>{col_model}</th>
                        <th>{col_created}</th>
                        <th>{col_completed}</th>
                        <th></th>
                    </tr>
                </thead>
                <tbody id="voice-jobs-body">
                    {rows}
                </tbody>
            </table>
        </div>"##,
        title = t.jobs_title,
        subtitle = t.jobs_subtitle,
        new_btn = t.jobs_new_btn,
        col_file = t.jobs_col_file,
        col_status = t.jobs_col_status,
        col_model = t.jobs_col_model,
        col_created = t.jobs_col_created,
        col_completed = t.jobs_col_completed,
    );
    Html(render_page(
        &format!("VoiceToText \u{2014} {}", t.jobs),
        &voice_nav(base, "jobs", lang),
        &body,
        &state.config,
        lang,
    ))
}

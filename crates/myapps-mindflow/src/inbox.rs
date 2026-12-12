use axum::{
    Extension, Form, Router,
    response::{Html, IntoResponse, Redirect},
    routing::{get, post},
};

use super::mindflow_nav;
use myapps_core::auth::UserId;
use myapps_core::components::html_escape;
use myapps_core::i18n::Lang;
use myapps_core::layout::render_page;
use myapps_core::routes::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/inbox", get(list))
        .route("/inbox/recategorize", post(bulk_recategorize))
}

#[derive(sqlx::FromRow)]
struct InboxThought {
    id: i64,
    content: String,
    created_at: String,
}

#[derive(sqlx::FromRow)]
struct CategoryOption {
    id: i64,
    name: String,
}

async fn list(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let thoughts: Vec<InboxThought> = sqlx::query_as(
        r#"SELECT id, content, created_at
           FROM mindflow_thoughts
           WHERE user_id = ? AND category_id IS NULL AND status = 'active'
           ORDER BY created_at DESC"#,
    )
    .bind(user_id.0)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    let categories: Vec<CategoryOption> = sqlx::query_as(
        "SELECT id, name FROM mindflow_categories WHERE user_id = ? AND archived = 0 ORDER BY name",
    )
    .bind(user_id.0)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    let mut cat_options = String::new();
    for c in &categories {
        cat_options.push_str(&format!(
            r#"<option value="{}">{}</option>"#,
            c.id,
            html_escape(&c.name),
        ));
    }

    let mut rows = String::new();
    for th in &thoughts {
        rows.push_str(&format!(
            r##"<div class="thought-card">
                <label class="thought-checkbox">
                    <input type="checkbox" name="thought_ids" value="{id}" form="bulk-form">
                </label>
                <a href="{base}/mindflow/thoughts/{id}" class="thought-content">{content}</a>
                <span class="text-sm text-secondary">{created_at}</span>
            </div>"##,
            id = th.id,
            content = html_escape(&th.content),
            created_at = th.created_at,
        ));
    }

    if rows.is_empty() {
        rows = format!(r#"<div class="empty-state"><p>{}</p></div>"#, t.inbox_empty);
    }

    let bulk_bar = if !thoughts.is_empty() && !categories.is_empty() {
        format!(
            r#"<form id="bulk-form" method="POST" action="{base}/mindflow/inbox/recategorize"
                  class="form-row" style="margin-bottom:1rem">
                <select name="category_id" required>
                    <option value="" disabled selected>{move_to}</option>
                    {cat_options}
                </select>
                <button type="submit" class="btn btn-primary btn-sm">{move_selected}</button>
            </form>"#,
            move_to = t.inbox_move_to,
            move_selected = t.inbox_move_selected,
        )
    } else {
        String::new()
    };

    let count = thoughts.len();
    let body = format!(
        r#"<div class="page-header">
            <h1>{title}</h1>
            <p>{count} uncategorized thoughts</p>
        </div>
        <div class="card">
            <div class="card-body">
                {bulk_bar}
                {rows}
            </div>
        </div>"#,
        title = t.inbox_title,
    );

    Html(render_page(
        &format!("MindFlow \u{2014} {}", t.inbox),
        &mindflow_nav(base, "inbox", lang),
        &body,
        &state.config,
        lang,
    ))
}

/// The checkboxes post one `thought_ids` pair per ticked thought, which a
/// struct field cannot collect, so the form is read as raw pairs.
async fn bulk_recategorize(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> impl IntoResponse {
    let base = &state.config.base_path;

    let field = |name: &'static str| {
        pairs
            .iter()
            .filter(move |(k, _)| k == name)
            .filter_map(|(_, v)| v.parse::<i64>().ok())
    };
    let category_id = field("category_id").next();
    let ids: Vec<i64> = field("thought_ids").collect();

    if let (Some(category_id), false) = (category_id, ids.is_empty()) {
        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE mindflow_thoughts SET category_id = ?, updated_at = datetime('now') \
             WHERE id IN ({placeholders}) AND user_id = ? \
               AND EXISTS(SELECT 1 FROM mindflow_categories WHERE id = ? AND user_id = ?)"
        );
        let mut query = sqlx::query(&sql).bind(category_id);
        for id in &ids {
            query = query.bind(id);
        }
        query
            .bind(user_id.0)
            .bind(category_id)
            .bind(user_id.0)
            .execute(&state.pool)
            .await
            .ok();
    }

    Redirect::to(&format!("{base}/mindflow/inbox"))
}

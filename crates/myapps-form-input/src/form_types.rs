use axum::{
    Extension, Form, Router,
    extract::Path,
    response::{Html, IntoResponse, Redirect},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

/// Column editor for both the create and edit pages. Kept in its own file so
/// the Rust side never has to brace-escape a page of JavaScript, and so both
/// pages provably run the same code.
const COLUMNS_EDITOR_JS: &str = include_str!("../static/columns-editor.js");

use super::{forms_nav, html_escape};
use myapps_core::auth::UserId;
use myapps_core::i18n::Lang;
use myapps_core::layout::render_page;
use myapps_core::routes::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/form-types", get(list))
        .route("/form-types/create", post(create))
        .route("/form-types/{id}/edit", get(edit_page).post(edit))
        .route("/form-types/{id}/delete", post(delete))
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ColumnDef {
    pub name: String,
    /// "text", "number", "bool", or "link"
    #[serde(rename = "type")]
    pub col_type: String,
    /// When true (text columns only), the cell is rendered on its own row
    /// beneath the main row so long values like a movie synopsis can wrap.
    #[serde(default, skip_serializing_if = "is_false")]
    pub multiline: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(sqlx::FromRow)]
struct FormTypeRow {
    id: i64,
    name: String,
    columns_json: String,
    fixed_rows: bool,
}

/// Columns as posted by the editor: blank names dropped, and any type other
/// than the four the grid knows stored as text, since the type is echoed
/// into markup and picks the cell's input control.
fn clean_columns(json: &str) -> Vec<ColumnDef> {
    parse_columns(json)
        .into_iter()
        .filter(|c| !c.name.trim().is_empty())
        .map(|c| {
            let col_type = match c.col_type.as_str() {
                "number" | "bool" | "link" => c.col_type,
                _ => "text".to_string(),
            };
            ColumnDef {
                name: c.name.trim().to_string(),
                multiline: c.multiline && col_type == "text",
                col_type,
            }
        })
        .collect()
}

fn parse_columns(json: &str) -> Vec<ColumnDef> {
    serde_json::from_str(json).unwrap_or_default()
}

fn render_column_list(cols: &[ColumnDef], lang: Lang) -> String {
    let t = super::i18n::t(lang);
    if cols.is_empty() {
        return format!("<em>{}</em>", t.ft_no_columns);
    }
    let mut out = String::new();
    for c in cols {
        let type_label = match c.col_type.as_str() {
            "number" => t.ft_col_number,
            "bool" => t.ft_col_bool,
            "link" => t.ft_col_link,
            _ => t.ft_col_text,
        };
        let multiline_suffix = if c.multiline {
            format!(", {}", t.ft_col_multiline_badge)
        } else {
            String::new()
        };
        out.push_str(&format!(
            r#"<span class="label-badge" style="--label-color:#3182CE">{name} <small>({type_label}{multiline_suffix})</small></span> "#,
            name = html_escape(&c.name),
        ));
    }
    out
}

async fn list(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let form_types: Vec<FormTypeRow> = sqlx::query_as(
        "SELECT id, name, columns_json, fixed_rows FROM form_input_form_types WHERE user_id = ? ORDER BY name ASC",
    )
    .bind(user_id.0)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    let edit_label = t.ft_edit;
    let delete_label = t.inp_delete;
    let delete_confirm = t.ft_delete_confirm;

    let mut items = String::new();
    for ft in &form_types {
        let cols = parse_columns(&ft.columns_json);
        let col_html = render_column_list(&cols, lang);
        let (mode_label, mode_color) = if ft.fixed_rows {
            (t.ft_badge_fixed, "#1A6B5A")
        } else {
            (t.ft_badge_dynamic, "#9333EA")
        };

        items.push_str(&format!(
            r##"<div class="label-item" id="formtype-{id}">
                <div class="label-item-info" style="flex-direction:column;align-items:flex-start;gap:0.25rem">
                    <strong>{name}</strong>
                    <div>
                        <span class="label-badge" style="--label-color:{mode_color}">{mode_label}</span>
                        {col_html}
                    </div>
                </div>
                <div class="label-item-actions">
                    <a href="{base}/forms/form-types/{id}/edit" class="btn-icon">{edit_label}</a>
                    <form method="POST" action="{base}/forms/form-types/{id}/delete" style="display:inline"
                          onsubmit="return confirm('{delete_confirm}')">
                        <button class="btn-icon btn-icon-danger">{delete_label}</button>
                    </form>
                </div>
            </div>"##,
            id = ft.id,
            name = html_escape(&ft.name),
        ));
    }

    if items.is_empty() {
        items = format!(r#"<div class="empty-state"><p>{}</p></div>"#, t.ft_no_types);
    }

    let body = format!(
        r##"<div class="page-header">
            <h1>{title}</h1>
            <p>{subtitle}</p>
        </div>

        <div class="card" style="max-width:40rem;">
            <div class="card-header"><h2>{your_types}</h2></div>
            <div class="card-body">
                <div class="label-list">{items}</div>
            </div>
        </div>

        <div class="card mt-2" style="max-width:40rem;">
            <div class="card-header"><h2>{create_heading}</h2></div>
            <div class="card-body">
                <form method="POST" action="{base}/forms/form-types/create" id="ft-create-form">
                    <div class="form-group">
                        <label for="name">{name_lbl}</label>
                        <input type="text" id="name" name="name" required placeholder="e.g. Weekly quiz">
                    </div>
                    <div class="form-group">
                        <label style="display:flex;align-items:center;gap:0.5rem;font-weight:normal">
                            <input type="checkbox" name="fixed_rows" value="1">
                            {fixed_rows_lbl}
                        </label>
                        <small class="text-secondary">{fixed_rows_hint}</small>
                    </div>
                    <div class="form-group">
                        <label>{columns_lbl}</label>
                        <div id="columns-editor" class="ci-columns-editor"
                             data-form="{form_id}" data-target="{target_id}"
                             data-ph-name="{col_name_ph}" data-t-text="{col_text}"
                             data-t-number="{col_number}" data-t-bool="{col_bool}"
                             data-t-link="{col_link}" data-t-multiline="{multiline_lbl}">
                            <div class="ci-column-row">
                                <input type="text" data-col-name placeholder="{col_name_ph}" required>
                                <select data-col-type>
                                    <option value="text">{col_text}</option>
                                    <option value="number">{col_number}</option>
                                    <option value="bool">{col_bool}</option>
                                    <option value="link">{col_link}</option>
                                </select>
                                <label class="ci-col-multiline-toggle">
                                    <input type="checkbox" data-col-multiline>
                                    <span>{multiline_lbl}</span>
                                </label>
                                <button type="button" class="btn-icon btn-icon-danger" data-col-remove>×</button>
                            </div>
                        </div>
                        <button type="button" class="btn btn-secondary btn-sm mt-1"
                                data-add-column>{add_column}</button>
                    </div>
                    <input type="hidden" name="columns" id="ft-create-columns">
                    <button type="submit" class="mt-1">{create_btn}</button>
                </form>
            </div>
        </div>

        <script>{columns_editor_js}</script>"##,
        columns_editor_js = COLUMNS_EDITOR_JS,
        form_id = "ft-create-form",
        target_id = "ft-create-columns",
        title = t.ft_title,
        subtitle = t.ft_subtitle,
        your_types = t.ft_your_types,
        create_heading = t.ft_create,
        name_lbl = t.ft_name,
        fixed_rows_lbl = t.ft_fixed_rows,
        fixed_rows_hint = t.ft_fixed_rows_hint,
        columns_lbl = t.ft_columns,
        col_name_ph = t.ft_col_name,
        col_text = t.ft_col_text,
        col_number = t.ft_col_number,
        col_bool = t.ft_col_bool,
        col_link = t.ft_col_link,
        multiline_lbl = t.ft_col_multiline,
        add_column = t.ft_add_column,
        create_btn = t.ft_create_btn,
    );

    Html(render_page(
        &format!("Forms — {}", t.form_types),
        &forms_nav(base, "form_types", lang),
        &body,
        &state.config,
        lang,
    ))
}

#[derive(Deserialize)]
struct CreateForm {
    name: String,
    /// JSON-encoded `Vec<ColumnDef>` populated by the page's submit handler.
    /// Stored as one field rather than repeated `col_name[]`/`col_type[]` keys
    /// so we sidestep `serde_urlencoded`, which can't deserialize repeated keys.
    columns: String,
    fixed_rows: Option<String>,
}

async fn create(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Form(form): Form<CreateForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let columns = clean_columns(&form.columns);
    let json = serde_json::to_string(&columns).unwrap_or_default();
    let fixed_rows = form.fixed_rows.is_some();

    sqlx::query(
        "INSERT INTO form_input_form_types (user_id, name, columns_json, fixed_rows) VALUES (?, ?, ?, ?)",
    )
    .bind(user_id.0)
    .bind(form.name.trim())
    .bind(&json)
    .bind(fixed_rows)
    .execute(&state.pool)
    .await
    .ok();
    Redirect::to(&format!("{base}/forms/form-types"))
}

async fn edit_page(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let ft: Option<FormTypeRow> = sqlx::query_as(
        "SELECT id, name, columns_json, fixed_rows FROM form_input_form_types WHERE id = ? AND user_id = ?",
    )
    .bind(id)
    .bind(user_id.0)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    let Some(ft) = ft else {
        return Html(render_page(
            "Forms — Not Found",
            &forms_nav(base, "form_types", lang),
            &format!(
                r#"<div class="empty-state"><p>{}</p></div>"#,
                t.ft_not_found
            ),
            &state.config,
            lang,
        ));
    };

    let cols = parse_columns(&ft.columns_json);
    let col_text = t.ft_col_text;
    let col_number = t.ft_col_number;
    let col_bool = t.ft_col_bool;
    let col_name_ph = t.ft_col_name;
    let multiline_lbl = t.ft_col_multiline;

    let col_link = t.ft_col_link;
    let mut col_rows = String::new();
    for c in &cols {
        let sel_text = if c.col_type == "text" {
            " selected"
        } else {
            ""
        };
        let sel_num = if c.col_type == "number" {
            " selected"
        } else {
            ""
        };
        let sel_bool = if c.col_type == "bool" {
            " selected"
        } else {
            ""
        };
        let sel_link = if c.col_type == "link" {
            " selected"
        } else {
            ""
        };
        let multiline_checked = if c.multiline { " checked" } else { "" };
        col_rows.push_str(&format!(
            r#"<div class="ci-column-row">
                <input type="text" data-col-name value="{name}" required>
                <select data-col-type>
                    <option value="text"{sel_text}>{col_text}</option>
                    <option value="number"{sel_num}>{col_number}</option>
                    <option value="bool"{sel_bool}>{col_bool}</option>
                    <option value="link"{sel_link}>{col_link}</option>
                </select>
                <label class="ci-col-multiline-toggle">
                    <input type="checkbox" data-col-multiline{multiline_checked}>
                    <span>{multiline_lbl}</span>
                </label>
                <button type="button" class="btn-icon btn-icon-danger" data-col-remove>×</button>
            </div>"#,
            name = html_escape(&c.name),
        ));
    }

    if col_rows.is_empty() {
        col_rows = format!(
            r#"<div class="ci-column-row">
            <input type="text" data-col-name placeholder="{col_name_ph}" required>
            <select data-col-type><option value="text">{col_text}</option><option value="number">{col_number}</option><option value="bool">{col_bool}</option><option value="link">{col_link}</option></select>
            <label class="ci-col-multiline-toggle"><input type="checkbox" data-col-multiline><span>{multiline_lbl}</span></label>
            <button type="button" class="btn-icon btn-icon-danger" data-col-remove>×</button>
        </div>"#
        );
    }

    let body = format!(
        r##"<div class="page-header">
            <h1>{edit_title}</h1>
        </div>

        <div class="card" style="max-width:40rem;">
            <div class="card-body">
                <form method="POST" action="{base}/forms/form-types/{id}/edit" id="ft-edit-form">
                    <div class="form-group">
                        <label for="name">{name_lbl}</label>
                        <input type="text" id="name" name="name" value="{name}" required>
                    </div>
                    <div class="form-group">
                        <label style="display:flex;align-items:center;gap:0.5rem;font-weight:normal">
                            <input type="checkbox" name="fixed_rows" value="1"{fixed_rows_checked}>
                            {fixed_rows_lbl}
                        </label>
                        <small class="text-secondary">{fixed_rows_hint}</small>
                    </div>
                    <div class="form-group">
                        <label>{columns_lbl}</label>
                        <div id="columns-editor" class="ci-columns-editor"
                             data-form="{form_id}" data-target="{target_id}"
                             data-ph-name="{col_name_ph}" data-t-text="{col_text}"
                             data-t-number="{col_number}" data-t-bool="{col_bool}"
                             data-t-link="{col_link}" data-t-multiline="{multiline_lbl}">
                            {col_rows}
                        </div>
                        <button type="button" class="btn btn-secondary btn-sm mt-1"
                                data-add-column>{add_column}</button>
                    </div>
                    <input type="hidden" name="columns" id="ft-edit-columns">
                    <div style="display:flex;gap:0.5rem;margin-top:0.75rem">
                        <button type="submit" class="btn btn-primary">{save_btn}</button>
                        <a href="{base}/forms/form-types" class="btn btn-secondary">{cancel_btn}</a>
                    </div>
                </form>
            </div>
        </div>

        <script>{columns_editor_js}</script>"##,
        columns_editor_js = COLUMNS_EDITOR_JS,
        form_id = "ft-edit-form",
        target_id = "ft-edit-columns",
        id = ft.id,
        name = html_escape(&ft.name),
        edit_title = t.ft_edit_title,
        name_lbl = t.ft_name,
        fixed_rows_lbl = t.ft_fixed_rows,
        fixed_rows_hint = t.ft_fixed_rows_hint,
        fixed_rows_checked = if ft.fixed_rows { " checked" } else { "" },
        columns_lbl = t.ft_columns,
        add_column = t.ft_add_column,
        save_btn = t.ft_save,
        cancel_btn = t.ft_cancel,
    );

    Html(render_page(
        &format!("Forms — {}", t.ft_edit_title),
        &forms_nav(base, "form_types", lang),
        &body,
        &state.config,
        lang,
    ))
}

#[derive(Deserialize)]
struct EditForm {
    name: String,
    columns: String,
    fixed_rows: Option<String>,
}

async fn edit(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(id): Path<i64>,
    Form(form): Form<EditForm>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    let columns = clean_columns(&form.columns);
    let json = serde_json::to_string(&columns).unwrap_or_default();
    let fixed_rows = form.fixed_rows.is_some();

    sqlx::query(
        "UPDATE form_input_form_types SET name = ?, columns_json = ?, fixed_rows = ?, updated_at = datetime('now') WHERE id = ? AND user_id = ?",
    )
    .bind(form.name.trim())
    .bind(&json)
    .bind(fixed_rows)
    .bind(id)
    .bind(user_id.0)
    .execute(&state.pool)
    .await
    .ok();
    Redirect::to(&format!("{base}/forms/form-types"))
}

async fn delete(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    let base = &state.config.base_path;
    super::ops::delete_form_type(&state.pool, user_id.0, id)
        .await
        .ok();
    Redirect::to(&format!("{base}/forms/form-types"))
}

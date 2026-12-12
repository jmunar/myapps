use axum::extract::multipart::Field;
use axum::extract::{DefaultBodyLimit, Multipart, Path};
use axum::{Extension, Router, response::Html, routing::get, routing::post};
use std::path::{Path as FsPath, PathBuf};
use tokio::io::AsyncWriteExt;

/// Browser-side recorder for the new-job page. Kept in its own file so the
/// Rust side never has to brace-escape JavaScript.
const RECORDER_JS: &str = include_str!("../static/recorder.js");

use super::dashboard::voice_nav;
use myapps_core::auth::UserId;
use myapps_core::components::html_escape;
use myapps_core::i18n::Lang;
use myapps_core::layout::render_page;
use myapps_core::routes::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/new", get(new_form))
        .route(
            "/upload",
            post(upload).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)),
        )
        .route("/jobs/list", get(jobs_list_partial))
        .route("/jobs/{job_id}", get(job_detail))
        .route("/jobs/{job_id}/delete", post(delete_job))
        .route("/jobs/{job_id}/retry", post(retry_job))
}

/// Largest audio upload accepted: a couple of hours of compressed audio. The
/// body streams to disk, so this bounds disk use, not memory.
const MAX_UPLOAD_BYTES: usize = 500 * 1024 * 1024;

/// Upload directory relative to working dir.
fn upload_dir() -> PathBuf {
    PathBuf::from("data/voice_uploads")
}

/// Render `<option>` tags for the model selector.
/// If `selected` is provided, that model is pre-selected; otherwise the first is.
fn render_model_options(models: &[String], selected: Option<&str>, lang: Lang) -> String {
    if models.is_empty() {
        let t = super::i18n::t(lang);
        return format!(r#"<option value="" disabled>{}</option>"#, t.new_no_models);
    }
    let mut html = String::new();
    for (i, m) in models.iter().enumerate() {
        let sel = match selected {
            Some(s) => s == m,
            None => i == 0,
        };
        let sel_attr = if sel { " selected" } else { "" };
        html.push_str(&format!(r#"<option value="{m}"{sel_attr}>{m}</option>"#));
    }
    html
}

async fn new_form(
    state: axum::extract::State<AppState>,
    Extension(lang): Extension<Lang>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let models = state.config.available_whisper_models();
    let model_options = render_model_options(&models, None, lang);

    let body = format!(
        r##"<div class="page-header">
            <h1>{new_title}</h1>
            <p>{new_subtitle}</p>
        </div>
        <div class="card">
            <form hx-post="{base}/voice/upload"
                  hx-encoding="multipart/form-data"
                  hx-target="#upload-result"
                  hx-swap="innerHTML"
                  class="voice-upload-form">
                <div class="form-group">
                    <label for="audio-file">{audio_file}</label>
                    <input type="file" id="audio-file" name="audio"
                           accept="audio/*,.wav,.mp3,.ogg,.webm,.m4a,.flac">
                </div>
                <div class="form-group">
                    <label for="model">{model_label}</label>
                    <select id="model" name="model">
                        {model_options}
                    </select>
                </div>
                <button type="submit" class="btn btn-primary">{upload_btn}</button>
            </form>
            <div id="upload-result"></div>
        </div>
        <div class="card" style="margin-top:1rem;">
            <h2>{record}</h2>
            <div id="recorder">
                <button id="rec-start" class="btn btn-primary">{start}</button>
                <button id="rec-stop" class="btn" disabled>{stop}</button>
                <span id="rec-status" data-recording="{recording}" data-processing="{processing}"></span>
            </div>
            <div id="rec-result"></div>
        </div>
        <script>{RECORDER_JS}</script>"##,
        new_title = t.new_title,
        new_subtitle = t.new_subtitle,
        audio_file = t.new_audio_file,
        model_label = t.new_model,
        upload_btn = t.new_upload_btn,
        record = t.new_record,
        start = t.new_start,
        stop = t.new_stop,
        recording = t.new_recording,
        processing = t.new_processing,
    );
    Html(render_page(
        &format!("VoiceToText — {}", t.new),
        &voice_nav(base, "new", lang),
        &body,
        &state.config,
        lang,
    ))
}

async fn upload(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    mut multipart: Multipart,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);
    let dir = upload_dir();
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        return Html(format!(
            r#"<p class="error">Failed to create upload dir: {e}</p>"#
        ));
    }

    let available = state.config.available_whisper_models();
    let default_model = available
        .first()
        .cloned()
        .unwrap_or_else(|| "base".to_string());

    let mut model = default_model;
    let mut stored: Option<(String, PathBuf)> = None;
    let error = |msg: String, stored: Option<(String, PathBuf)>| async move {
        if let Some((_, path)) = stored {
            let _ = tokio::fs::remove_file(path).await;
        }
        Html(format!(r#"<p class="error">{}</p>"#, html_escape(&msg)))
    };

    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(e) => return error(format!("Upload failed: {}", e.body_text()), stored).await,
        };
        match field.name() {
            Some("model") => {
                if let Ok(val) = field.text().await
                    && available.contains(&val)
                {
                    model = val;
                }
            }
            Some("audio") if stored.is_none() => {
                let filename = field.file_name().unwrap_or("upload.wav").to_string();
                // The extension is user input that lands in a path: keep it short and plain.
                let ext = filename
                    .rsplit_once('.')
                    .map(|(_, e)| e)
                    .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
                    .unwrap_or("wav");
                let path = dir.join(format!("{}.{ext}", uuid::Uuid::new_v4()));
                let written = stream_to_file(&path, &mut field).await;
                let file = Some((filename, path));
                match written {
                    Ok(0) => return error("Empty audio file.".into(), file).await,
                    Ok(_) => stored = file,
                    Err(e) => return error(format!("Upload failed: {e}"), file).await,
                }
            }
            _ => {}
        }
    }

    let Some((original_filename, stored_path)) = stored else {
        return Html(r#"<p class="error">No audio file provided.</p>"#.to_string());
    };

    // Create job row
    let result = sqlx::query(
        "INSERT INTO voice_to_text_jobs (user_id, original_filename, audio_path, model_used)
         VALUES (?, ?, ?, ?)",
    )
    .bind(user_id.0)
    .bind(&original_filename)
    .bind(stored_path.to_string_lossy().as_ref())
    .bind(&model)
    .execute(&state.pool)
    .await;

    match result {
        Ok(_) => Html(format!(
            r#"<p class="success">Queued <strong>{filename}</strong> for transcription (model: {model}).
               <a href="{base}/voice">{view_jobs}</a></p>"#,
            filename = html_escape(&original_filename),
            view_jobs = t.detail_view_jobs,
        )),
        Err(e) => {
            error(
                format!("Database error: {e}"),
                Some((original_filename, stored_path)),
            )
            .await
        }
    }
}

/// Write one multipart field to `path` a chunk at a time, so an upload never
/// sits in memory whole. Returns the bytes written.
async fn stream_to_file(path: &FsPath, field: &mut Field<'_>) -> anyhow::Result<u64> {
    let mut file = tokio::io::BufWriter::new(tokio::fs::File::create(path).await?);
    let mut written = 0u64;
    while let Some(chunk) = field.chunk().await? {
        written += chunk.len() as u64;
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(written)
}

/// HTMX partial: refreshes the job list tbody for auto-polling.
async fn jobs_list_partial(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
) -> Html<String> {
    Html(render_jobs_tbody(&state.pool, &state.config.base_path, user_id, lang).await)
}

#[derive(sqlx::FromRow)]
struct JobRow {
    id: i64,
    status: String,
    original_filename: String,
    model_used: String,
    created_at: String,
    completed_at: Option<String>,
}

fn render_job_row(j: &JobRow, base: &str, lang: Lang) -> String {
    let t = super::i18n::t(lang);
    let status_class = match j.status.as_str() {
        "done" => "status-done",
        "failed" => "status-failed",
        "processing" => "status-processing",
        _ => "status-pending",
    };
    let id = j.id;
    let detail_link = format!(
        r##"<a href="{base}/voice/jobs/{id}">{view}</a>"##,
        view = t.jobs_view
    );
    let delete_btn = format!(
        r##"<form hx-post="{base}/voice/jobs/{id}/delete"
                hx-target="#voice-jobs-body" hx-swap="innerHTML"
                hx-confirm="{confirm}">
            <button type="submit" class="btn-icon" title="Delete">&times;</button>
        </form>"##,
        confirm = t.jobs_delete_confirm,
    );
    format!(
        r##"<tr>
            <td>{filename}</td>
            <td><span class="voice-status {status_class}">{status}</span></td>
            <td>{model}</td>
            <td>{created}</td>
            <td>{completed}</td>
            <td class="voice-actions">{detail_link}{delete_btn}</td>
        </tr>"##,
        filename = html_escape(&j.original_filename),
        status = j.status,
        model = j.model_used,
        created = j.created_at,
        completed = j.completed_at.as_deref().unwrap_or("—"),
    )
}

/// Fetch the user's jobs and render the tbody rows. Shared by the dashboard
/// page and the HTMX partial; empty when there are no jobs.
pub(crate) async fn render_jobs_tbody(
    pool: &sqlx::SqlitePool,
    base: &str,
    user_id: UserId,
    lang: Lang,
) -> String {
    let jobs: Vec<JobRow> = sqlx::query_as(
        "SELECT id, status, original_filename, model_used, created_at, completed_at
         FROM voice_to_text_jobs
         WHERE user_id = ?
         ORDER BY created_at DESC
         LIMIT 50",
    )
    .bind(user_id.0)
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::error!("DB query failed: {e:#}");
        Default::default()
    });

    let mut rows = String::new();
    for j in &jobs {
        rows.push_str(&render_job_row(j, base, lang));
    }
    rows
}

#[derive(sqlx::FromRow)]
struct JobDetail {
    id: i64,
    status: String,
    original_filename: String,
    transcription: Option<String>,
    error_message: Option<String>,
    model_used: String,
    duration_secs: Option<f64>,
    created_at: String,
    completed_at: Option<String>,
}

async fn job_detail(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(job_id): Path<i64>,
) -> Html<String> {
    let base = &state.config.base_path;
    let t = super::i18n::t(lang);

    let job: Option<JobDetail> = sqlx::query_as(
        "SELECT id, status, original_filename, transcription, error_message,
                model_used, duration_secs, created_at, completed_at
         FROM voice_to_text_jobs
         WHERE id = ? AND user_id = ?",
    )
    .bind(job_id)
    .bind(user_id.0)
    .fetch_optional(&state.pool)
    .await
    .unwrap_or(None);

    let Some(j) = job else {
        return Html(render_page(
            "VoiceToText — Not Found",
            &voice_nav(base, "jobs", lang),
            &format!(
                r#"<div class="page-header"><h1>{}</h1></div>"#,
                t.detail_not_found
            ),
            &state.config,
            lang,
        ));
    };

    let transcription_html = match &j.transcription {
        Some(text) => format!(
            r#"<div class="form-group">
                <label>{label}</label>
                <div class="voice-transcription">{text}</div>
            </div>"#,
            text = html_escape(text),
            label = t.detail_transcription,
        ),
        None => String::new(),
    };

    let error_html = match &j.error_message {
        Some(msg) => format!(r#"<p class="error">{}</p>"#, html_escape(msg)),
        None => String::new(),
    };

    let duration_html = match j.duration_secs {
        Some(d) => format!("{d:.1}s"),
        None => "—".to_string(),
    };

    // Build retry form with other available models
    let models = state.config.available_whisper_models();
    let other_models: Vec<&String> = models.iter().filter(|m| **m != j.model_used).collect();
    let retry_html = if other_models.is_empty() {
        String::new()
    } else {
        let opts = render_model_options(
            &other_models
                .iter()
                .map(|m| m.to_string())
                .collect::<Vec<_>>(),
            None,
            lang,
        );
        format!(
            r#"<div class="form-group">
                <label>{retranscribe}</label>
                <form action="{base}/voice/jobs/{id}/retry" method="post" class="voice-retry-form">
                    <select name="model">{opts}</select>
                    <button type="submit" class="btn btn-primary">{retranscribe_btn}</button>
                </form>
            </div>"#,
            id = j.id,
            retranscribe = t.detail_retranscribe,
            retranscribe_btn = t.detail_retranscribe_btn,
        )
    };

    let body = format!(
        r##"<div class="page-header">
            <h1>Job #{id}</h1>
            <p><a href="{base}/voice">&larr; {back}</a></p>
        </div>
        <div class="card">
            <div class="form-group">
                <label>{file_label}</label>
                <p>{filename}</p>
            </div>
            <div class="form-group">
                <label>{status_label}</label>
                <p>{status}</p>
            </div>
            <div class="form-group">
                <label>{model_label}</label>
                <p>{model}</p>
            </div>
            <div class="form-group">
                <label>{time_label}</label>
                <p>{duration}</p>
            </div>
            <div class="form-group">
                <label>{created_label}</label>
                <p>{created}</p>
            </div>
            <div class="form-group">
                <label>{completed_label}</label>
                <p>{completed}</p>
            </div>
            {error_html}
            {transcription_html}
            {retry_html}
        </div>"##,
        id = j.id,
        back = t.detail_back,
        file_label = t.detail_file,
        filename = html_escape(&j.original_filename),
        status_label = t.detail_status,
        status = j.status,
        model_label = t.detail_model,
        model = j.model_used,
        time_label = t.detail_time,
        duration = duration_html,
        created_label = t.detail_created,
        created = j.created_at,
        completed_label = t.detail_completed,
        completed = j.completed_at.as_deref().unwrap_or("—"),
    );
    Html(render_page(
        &format!("VoiceToText — Job #{}", j.id),
        &voice_nav(base, "jobs", lang),
        &body,
        &state.config,
        lang,
    ))
}

async fn delete_job(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Extension(lang): Extension<Lang>,
    Path(job_id): Path<i64>,
) -> Html<String> {
    // Delete the audio file if it exists
    let path: Option<(String,)> =
        sqlx::query_as("SELECT audio_path FROM voice_to_text_jobs WHERE id = ? AND user_id = ?")
            .bind(job_id)
            .bind(user_id.0)
            .fetch_optional(&state.pool)
            .await
            .unwrap_or(None);

    // A retried job reuses the original's audio, so the file goes only with
    // the last row that names it.
    let shared: (i64,) = match &path {
        Some((audio_path,)) => sqlx::query_as(
            "SELECT COUNT(*) FROM voice_to_text_jobs WHERE audio_path = ? AND id != ?",
        )
        .bind(audio_path)
        .bind(job_id)
        .fetch_one(&state.pool)
        .await
        .unwrap_or((1,)),
        None => (0,),
    };

    if let Some((audio_path,)) = &path
        && shared.0 == 0
    {
        let _ = tokio::fs::remove_file(audio_path).await;
        // Also remove the converted WAV if it exists
        let wav = std::path::Path::new(audio_path).with_extension("16k.wav");
        let _ = tokio::fs::remove_file(wav).await;
    }

    sqlx::query("DELETE FROM voice_to_text_jobs WHERE id = ? AND user_id = ?")
        .bind(job_id)
        .bind(user_id.0)
        .execute(&state.pool)
        .await
        .ok();

    Html(render_jobs_tbody(&state.pool, &state.config.base_path, user_id, lang).await)
}

#[derive(serde::Deserialize)]
struct RetryForm {
    model: String,
}

async fn retry_job(
    state: axum::extract::State<AppState>,
    Extension(user_id): Extension<UserId>,
    Path(job_id): Path<i64>,
    axum::Form(form): axum::Form<RetryForm>,
) -> axum::response::Redirect {
    let base = &state.config.base_path;
    let available = state.config.available_whisper_models();

    if available.contains(&form.model) {
        // Look up the original job to reuse its audio file
        let original: Option<(String, String)> = sqlx::query_as(
            "SELECT original_filename, audio_path FROM voice_to_text_jobs WHERE id = ? AND user_id = ?",
        )
        .bind(job_id)
        .bind(user_id.0)
        .fetch_optional(&state.pool)
        .await
        .unwrap_or(None);

        if let Some((filename, audio_path)) = original {
            sqlx::query(
                "INSERT INTO voice_to_text_jobs (user_id, original_filename, audio_path, model_used)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(user_id.0)
            .bind(&filename)
            .bind(&audio_path)
            .bind(&form.model)
            .execute(&state.pool)
            .await
            .ok();
        }
    }

    axum::response::Redirect::to(&format!("{base}/voice"))
}

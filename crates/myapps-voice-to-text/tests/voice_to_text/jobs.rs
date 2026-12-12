#[tokio::test]
async fn new_form_requires_authentication() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    let response = app.server.get("/voice/new").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn new_form_renders_upload_page() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/voice/new").await;
    let body = response.text();
    assert!(body.contains("<!DOCTYPE html>"));
    assert!(body.contains("New Transcription"));
    assert!(body.contains(r#"name="audio""#));
    assert!(body.contains(r#"hx-post="/voice/upload""#));
}

#[tokio::test]
async fn new_form_has_recording_section() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let response = app.server.get("/voice/new").await;
    let body = response.text();
    assert!(body.contains("Start Recording") || body.contains("MediaRecorder"));
}

#[tokio::test]
async fn job_detail_requires_authentication() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    let response = app.server.get("/voice/jobs/1").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn job_detail_renders_for_completed_job() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO voice_to_text_jobs (id, user_id, original_filename, audio_path, model_used, status, transcription, duration_secs) VALUES (100, ?, 'recording.wav', '/tmp/recording.wav', 'base', 'done', 'Hello world transcription', 5.2)",
    )
    .bind(user_id)
    .execute(&app.pool)
    .await
    .unwrap();

    let response = app.server.get("/voice/jobs/100").await;
    let body = response.text();
    assert!(body.contains("recording.wav"));
    assert!(body.contains("Hello world transcription"));
    assert!(body.contains("done"));
}

#[tokio::test]
async fn job_detail_shows_error_for_failed_job() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO voice_to_text_jobs (id, user_id, original_filename, audio_path, model_used, status, error_message) VALUES (101, ?, 'bad.wav', '/tmp/bad.wav', 'base', 'failed', 'Model not found')",
    )
    .bind(user_id)
    .execute(&app.pool)
    .await
    .unwrap();

    let response = app.server.get("/voice/jobs/101").await;
    let body = response.text();
    assert!(body.contains("failed"));
    assert!(body.contains("Model not found"));
}

#[tokio::test]
async fn jobs_list_partial_requires_authentication() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    let response = app.server.get("/voice/jobs/list").expect_failure().await;
    assert_eq!(response.status_code(), 303);
}

#[tokio::test]
async fn jobs_list_partial_returns_table_rows() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO voice_to_text_jobs (user_id, original_filename, audio_path, model_used, status) VALUES (?, 'partial.wav', '/tmp/partial.wav', 'base', 'pending')",
    )
    .bind(user_id)
    .execute(&app.pool)
    .await
    .unwrap();

    let response = app.server.get("/voice/jobs/list").await;
    let body = response.text();
    assert!(body.contains("partial.wav"));
    // Should be a table rows fragment, not a full page
    assert!(!body.contains("<!DOCTYPE html>"));
}

#[tokio::test]
async fn delete_job_removes_from_list() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = 'test'")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO voice_to_text_jobs (id, user_id, original_filename, audio_path, model_used, status, transcription) VALUES (200, ?, 'delete-me.wav', '/tmp/nonexistent.wav', 'base', 'done', 'Delete me')",
    )
    .bind(user_id)
    .execute(&app.pool)
    .await
    .unwrap();

    let response = app.server.post("/voice/jobs/200/delete").await;
    let body = response.text();
    assert!(!body.contains("delete-me.wav"));

    // Verify deleted from DB
    let count: Option<(i64,)> = sqlx::query_as("SELECT id FROM voice_to_text_jobs WHERE id = 200")
        .fetch_optional(&app.pool)
        .await
        .unwrap();
    assert!(count.is_none());
}

// recorder.js drives the mic buttons by id and reads its status strings off
// #rec-status; the inline onclick handlers it replaced are gone.
#[tokio::test]
async fn new_job_page_gives_the_recorder_its_hooks() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/voice/new").await.text();
    assert!(body.contains(r#"id="rec-start""#));
    assert!(body.contains(r#"id="rec-stop""#));
    assert!(body.contains("data-recording="));
    assert!(body.contains("data-processing="));
    assert!(!body.contains("onclick=\"startRecording()\""));
}

// The recorder also reaches outside its own box: it reads the model the upload
// form is set to and swaps the response into #rec-result. Both live in markup
// the recorder does not own, so a rename there breaks it silently.
#[tokio::test]
async fn new_job_page_gives_the_recorder_a_model_and_a_result_slot() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let body = app.server.get("/voice/new").await.text();
    assert!(
        body.contains(r#"<select id="model" name="model">"#),
        "recorder.js posts document.getElementById('model').value"
    );
    assert!(
        body.contains(r#"<div id="rec-result">"#),
        "recorder.js writes the upload response into #rec-result"
    );
    // The upload endpoint it posts to is the same one the form uses.
    assert!(body.contains(r#"hx-post="/voice/upload""#));
}

async fn upload_audio(
    app: &myapps_test_harness::TestApp,
    name: &str,
    bytes: Vec<u8>,
) -> axum_test::TestResponse {
    use axum_test::multipart::{MultipartForm, Part};
    app.server
        .post("/voice/upload")
        .multipart(MultipartForm::new().add_part("audio", Part::bytes(bytes).file_name(name)))
        .await
}

async fn remove_uploaded_audio(app: &myapps_test_harness::TestApp) {
    let paths: Vec<String> = sqlx::query_scalar("SELECT audio_path FROM voice_to_text_jobs")
        .fetch_all(&app.pool)
        .await
        .unwrap();
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}

#[tokio::test]
async fn upload_over_two_megabytes_is_accepted() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let size = 3 * 1024 * 1024;
    let body = upload_audio(&app, "long.mp3", vec![7u8; size]).await.text();
    assert!(body.contains("Queued"), "got: {body}");

    let (path,): (String,) = sqlx::query_as("SELECT audio_path FROM voice_to_text_jobs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let on_disk = std::fs::metadata(&path).unwrap().len();
    remove_uploaded_audio(&app).await;
    assert_eq!(on_disk, size as u64, "the whole file is stored");
}

#[tokio::test]
async fn interrupted_jobs_are_requeued_on_worker_start() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    sqlx::query(
        "INSERT INTO voice_to_text_jobs (user_id, original_filename, audio_path, model_used, status) VALUES (1, 'a.wav', '/tmp/a.wav', 'base', 'processing'), (1, 'b.wav', '/tmp/b.wav', 'base', 'failed')",
    )
    .execute(&app.pool)
    .await
    .unwrap();

    let n = myapps_voice_to_text::services::worker::requeue_interrupted(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
    let statuses: Vec<String> =
        sqlx::query_scalar("SELECT status FROM voice_to_text_jobs ORDER BY original_filename")
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(statuses, ["pending", "failed"]);
}

#[tokio::test]
async fn deleting_a_job_keeps_audio_a_retry_still_uses() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let audio =
        std::env::temp_dir().join(format!("myapps-voice-shared-{}.wav", std::process::id()));
    std::fs::write(&audio, b"audio").unwrap();
    // The original job and its retry share one audio file.
    sqlx::query(
        "INSERT INTO voice_to_text_jobs (id, user_id, original_filename, audio_path, model_used, status) VALUES (300, 1, 'a.wav', ?1, 'base', 'failed'), (301, 1, 'a.wav', ?1, 'small', 'pending')",
    )
    .bind(audio.to_string_lossy().as_ref())
    .execute(&app.pool)
    .await
    .unwrap();

    app.server.post("/voice/jobs/300/delete").await;
    let kept = audio.exists();
    app.server.post("/voice/jobs/301/delete").await;
    let gone = !audio.exists();
    let _ = std::fs::remove_file(&audio);

    assert!(kept, "the retry still needs the audio");
    assert!(gone, "the last job takes the audio with it");
}

#[tokio::test]
async fn user_and_whisper_strings_are_escaped() {
    let app =
        myapps_test_harness::spawn_app(vec![Box::new(myapps_voice_to_text::VoiceToTextApp)]).await;
    app.login_as("test", "pass").await;

    let evil = "<img src=x onerror=alert(1)>";
    let uploaded = upload_audio(&app, &format!("{evil}.mp3"), b"audio".to_vec())
        .await
        .text();
    remove_uploaded_audio(&app).await;
    sqlx::query(
        "UPDATE voice_to_text_jobs SET status = 'failed', transcription = ?1, error_message = ?1",
    )
    .bind(evil)
    .execute(&app.pool)
    .await
    .unwrap();
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM voice_to_text_jobs")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    for (page, body) in [
        ("upload", uploaded),
        ("dashboard", app.server.get("/voice").await.text()),
        ("partial", app.server.get("/voice/jobs/list").await.text()),
        (
            "detail",
            app.server.get(&format!("/voice/jobs/{id}")).await.text(),
        ),
    ] {
        assert!(!body.contains("<img"), "{page} renders raw markup: {body}");
        assert!(body.contains("&lt;img src=x"), "{page} lost the filename");
    }
}

use std::path::{Path, PathBuf};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::config::Config;

/// Convert audio to 16 kHz mono WAV (required by whisper.cpp).
/// Returns the path to the converted file.
pub async fn convert_to_wav(input: &Path) -> anyhow::Result<std::path::PathBuf> {
    let output = input.with_extension("16k.wav");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-i",
            input.to_str().unwrap_or(""),
            "-ar",
            "16000",
            "-ac",
            "1",
            "-c:a",
            "pcm_s16le",
            output.to_str().unwrap_or(""),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // A dropped request (phone closed the tab) must not leave it running.
        .kill_on_drop(true)
        .status()
        .await?;

    if !status.success() {
        anyhow::bail!("ffmpeg conversion failed with exit code: {}", status);
    }
    Ok(output)
}

/// One whisper-cli at a time, process-wide: each holds a model in RAM and
/// the server shares 4 GB with llama.cpp. The voice worker queues for it;
/// the interactive callers (notes dictation, command bar) do not.
static WHISPER_SLOT: Semaphore = Semaphore::const_new(1);

/// Run whisper.cpp CLI on a 16 kHz WAV file, waiting for the slot. Returns the
/// transcribed text. For the background worker, which has nobody waiting on it.
pub async fn transcribe(config: &Config, wav_path: &Path, model: &str) -> anyhow::Result<String> {
    run_queued(
        &config.whisper_cli_path,
        &config.whisper_model_path(model),
        wav_path,
    )
    .await
}

/// Transcribe a clip someone is waiting on (notes dictation, the command-bar
/// mic): fail at once with "busy" rather than queue behind a long voice job,
/// checked before converting so a busy slot costs no ffmpeg run, and remove
/// the clip and its WAV whatever happens.
pub async fn transcribe_clip(config: &Config, clip: &Path, model: &str) -> anyhow::Result<String> {
    clip_with(
        &config.whisper_cli_path,
        &config.whisper_model_path(model),
        clip,
    )
    .await
}

async fn clip_with(whisper_bin: &str, model_path: &str, clip: &Path) -> anyhow::Result<String> {
    // First, so every exit (busy, failed conversion, or a request dropped
    // mid-way because the phone closed the tab) removes the recording.
    let _cleanup = RemoveOnDrop([clip.to_path_buf(), clip.with_extension("16k.wav")]);
    let _permit = try_slot()?;
    let wav = convert_to_wav(clip).await?;
    run_whisper(whisper_bin, model_path, &wav).await
}

struct RemoveOnDrop([PathBuf; 2]);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn try_slot() -> anyhow::Result<tokio::sync::SemaphorePermit<'static>> {
    WHISPER_SLOT
        .try_acquire()
        .map_err(|_| anyhow::anyhow!("transcription is busy, try again in a few minutes"))
}

async fn run_queued(
    whisper_bin: &str,
    model_path: &str,
    wav_path: &Path,
) -> anyhow::Result<String> {
    let _permit = WHISPER_SLOT.acquire().await?;
    run_whisper(whisper_bin, model_path, wav_path).await
}

/// Run whisper-cli. The caller holds the slot.
async fn run_whisper(
    whisper_bin: &str,
    model_path: &str,
    wav_path: &Path,
) -> anyhow::Result<String> {
    let output = Command::new(whisper_bin)
        .args([
            "-m",
            model_path,
            "-f",
            wav_path.to_str().unwrap_or(""),
            "--no-timestamps",
            "-l",
            "auto",
        ])
        // Dropping the future frees the slot, so the process must die with it,
        // or a second whisper could start next to it.
        .kill_on_drop(true)
        .output()
        .await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("whisper-cli failed: {stderr}");
    }

    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake whisper-cli that fails if another copy is running: `mkdir` is
    /// atomic, so two overlapping runs make the second one exit 1.
    #[tokio::test]
    async fn transcribe_runs_one_whisper_process_at_a_time() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("myapps-whisper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("lock");
        let script = dir.join("fake-whisper");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nmkdir {l} || exit 1\nsleep 0.3\nrmdir {l}\necho ok\n",
                l = lock.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let bin = script.to_string_lossy();
        let wav = dir.join("in.wav");
        let (a, b) = tokio::join!(
            run_queued(&bin, "model", &wav),
            run_queued(&bin, "model", &wav)
        );
        assert_eq!(a.unwrap(), "ok");
        assert_eq!(b.unwrap(), "ok");

        // An interactive caller is turned away while a run holds the slot.
        let (held, busy) = tokio::join!(run_queued(&bin, "model", &wav), async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            try_slot().map(drop)
        });
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(held.unwrap(), "ok");
        assert!(busy.unwrap_err().to_string().contains("busy"));
    }

    /// A run whose future is dropped (the request went away) is killed, not
    /// left running outside the slot. The fake writes `done` after 1 s; a
    /// killed one never does.
    #[tokio::test]
    async fn a_dropped_run_kills_whisper() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("myapps-whisper-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let done = dir.join("done");
        let script = dir.join("slow-whisper");
        std::fs::write(
            &script,
            format!("#!/bin/sh\nsleep 1\ntouch {}\n", done.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let bin = script.to_string_lossy();
        let wav = dir.join("in.wav");
        let dropped = tokio::time::timeout(
            std::time::Duration::from_millis(200),
            // Not run_queued: the other test may hold the slot, and a run
            // dropped while still queued starts no process to kill.
            run_whisper(&bin, "model", &wav),
        )
        .await;
        assert!(dropped.is_err(), "the run should still be going at 200 ms");

        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let survived = done.exists();
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            !survived,
            "whisper kept running after its request was dropped"
        );
    }

    /// A clip turned away as busy still leaves no recording or WAV behind.
    /// The test holds the slot itself, so "busy" (the first thing that can
    /// fail) is the path taken every run: a cleanup guard moved below any
    /// fallible call then fails it.
    #[tokio::test]
    async fn a_busy_clip_leaves_no_files() {
        let dir = std::env::temp_dir().join(format!("myapps-whisper-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("dictate.webm");
        std::fs::write(&clip, b"not audio").unwrap();
        // Stands in for a WAV a converted clip would have left.
        std::fs::write(clip.with_extension("16k.wav"), b"wav").unwrap();

        let held = WHISPER_SLOT.acquire().await.unwrap();
        let result = clip_with("/nonexistent/whisper", "model", &clip).await;
        drop(held);
        let left = (clip.exists(), clip.with_extension("16k.wav").exists());
        std::fs::remove_dir_all(&dir).ok();
        assert!(result.unwrap_err().to_string().contains("busy"));
        assert_eq!(left, (false, false), "the clip or its WAV was left on disk");
    }
}

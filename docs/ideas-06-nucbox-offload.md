# Idea 06: Offload whisper and llama to the nucbox with Wake-on-LAN

## Summary

MyApps stays on the odroid, which is small and idle almost all the time. The
heavy work (whisper transcriptions and llama command-bar inference) moves to
the **nucbox** whenever the nucbox can do it in time:

- **Background voice jobs wake the nucbox.** A queued VoiceToText job sends a
  Wake-on-LAN packet, waits for the nucbox to boot, and transcribes there with
  a model the odroid cannot hold. When the queue is empty and nobody is using
  the machine, the nucbox powers itself off again.
- **Interactive calls never wait for a boot.** Command-bar inference, the
  command-bar mic and Notes dictation use the nucbox only if it is already
  awake. Otherwise they run on the odroid, as they do today.
- **The odroid is always the fallback.** If the nucbox doesn't wake, goes away
  mid-job or isn't configured, everything works as it does today. Only the
  speed changes.

Goals:

- Long recordings are transcribed in a few minutes with a large model, not in
  an hour with `base`.
- The command bar gets a bigger LLM whenever the nucbox is on (for example
  while Javier works at it), at no cost when it is off.
- The nucbox stays off when it has nothing to do. Waking it is a deliberate
  cost, paid only for work nobody is waiting on interactively.
- No user-visible failure mode is new: the worst case is today's behaviour.

Non-goals: moving MyApps itself, the database or FileClipboard to the nucbox;
a general job scheduler for other services; GPU sharing with whatever Javier is
running on the nucbox at the time (a background job may slow his session
down, see [Decisions](#decisions)).

## Current state

### MyApps

| Piece | Today | Role in offload |
| --- | --- | --- |
| `services::whisper::transcribe` | Runs `whisper-cli` locally on a 16 kHz WAV, queued on `WHISPER_SLOT` (one at a time, process-wide) | Gains a remote path that sends the audio to `whisper-server` on the nucbox and doesn't take the local slot |
| `services::whisper::transcribe_clip` | Interactive clips (Notes dictation, `/command/transcribe`): fail fast with "busy" instead of queueing | Uses the nucbox if it is up, otherwise the local path unchanged |
| `myapps-voice-to-text` worker | Polls every 5 s, claims the oldest `pending` job, converts with ffmpeg, runs whisper locally | Wakes the nucbox for jobs that ask for it, falls back to local |
| `voice_to_text_jobs.model_used` | Free text, the local model name (`base-q5_1`, …) | Records where the job actually ran (`nucbox` or the local model) |
| `voice_to_text_jobs.status` | `CHECK (status IN ('pending','processing','done','failed'))` | **Unchanged**: "waking" is in-memory state, so no table rebuild |
| `command::llm::run_inference` | `POST {LLAMA_SERVER_URL}/completion`, 120 s timeout, chatml prompt + JSON schema | Tries the nucbox URL first when it is up |
| `Config` | `WHISPER_CLI_PATH`, `WHISPER_MODELS_DIR`, `LLAMA_SERVER_URL` | Gains three optional variables (see [Configuration](#configuration)) |

llama is already behind HTTP, so pointing it elsewhere is one URL. whisper is
a subprocess, so it needs a second, HTTP-based path.

### Infra (`../infra/ansible`)

- **Wake-on-LAN already works.** The `wake_on_lan` role arms the nucbox's
  built-in NIC (`eno1`, `84:47:09:83:44:e0`, `192.168.0.93`, a DHCP
  reservation) on every boot. On the odroid it installs `/usr/local/bin/wake`,
  a Python script that sends the magic packet to the correct LAN broadcast
  address (the role's comments explain why neither Ansible's broadcast fact
  nor `255.255.255.255` works on the odroid) and optionally polls TCP 22
  until the box answers.
- **It wakes from power-off (S5),** which needs the firmware to keep the NIC
  powered. So a wake is a cold boot, probably tens of seconds to SSH and
  longer before a model is loaded. Measuring this is phase 1.
- **The nucbox has the hardware and the toolchain:** a Ryzen (Phoenix) with a
  Radeon 760M iGPU, up to 23 GiB of GTT for it (`gpu_memory`), and llama.cpp
  with the Vulkan backend installed (`llama_cpp`, plus `llama_cpp_git`). It
  doesn't run any inference *service*, and whisper.cpp isn't installed.
- **The odroid runs `llama_server`** on `127.0.0.1:8081` with
  `qwen2.5-1.5b-instruct-q5_k_m` and a 2048-token context.
- **The nucbox has no firewall role.** `ufw` is applied to the odroid only.

## Proposed UX

The design rule: **a person waiting on a screen never waits for a boot.** A
boot only happens for work that already runs in the background.

### VoiceToText upload (`/voice/new`)

When the nucbox is configured, the model selector gets one more option, first
and selected by default:

```
Model  [ nucbox — large model (fastest)  ▾ ]
       [ base-q5_1                          ]
       [ tiny-q5_1                          ]
```

Under the selector, one line of muted text shows the current state, read when
the page renders:

- *nucbox is awake.*
- *nucbox is asleep — it will be woken up; the first job takes about a minute
  longer.*

Choosing a local model keeps today's behaviour exactly, for when Javier knows
he wants the nucbox left alone.

### Job list (`/voice/`)

The list already polls. A pending `nucbox` job shows its status as
**"waking nucbox…"** while the worker waits for the boot, then
**processing**, then **done**. No new database status is needed: the list
handler reads the in-memory wake state and changes the label of the job the
worker holds.

### Job detail and notification

`model_used` says where the job ran. If the nucbox didn't come up, the job ran
on the odroid with the default local model, and the push notification says so:

> Transcription complete: interview.m4a (412 s, on odroid — nucbox did not wake)

The existing **retry with a different model** form lists `nucbox` as one of
the models, so a job that fell back can be sent to the nucbox again later.

### Command bar and Notes dictation

Nothing visible changes. When the nucbox is awake (Javier is working at it, or
a voice job just woke it), answers come faster and from a bigger model. When it
is off, the odroid handles them as today. They never send a wake packet: one
command-bar query is not worth a cold boot and 20 minutes of a workstation
idling.

### Phone

Everything above is text in existing layouts, so the 390 px layout doesn't
change. The state line wraps under the selector.

## Architecture

```
 phone ──https──▶ nginx ─▶ myapps (odroid)
                              │
              ┌───────────────┼──────────────────────┐
              │ interactive   │ voice worker         │
              │ (no wake)     │ (may wake)           │
              ▼               ▼                      │
        nucbox up? ──no──▶ local whisper-cli /       │
              │yes          local llama-server       │
              ▼                                      │
   nucbox: whisper-server :8082 ◀── /usr/local/bin/wake nucbox --no-wait
           llama-server   :8083     (UDP magic packet to LAN broadcast)
           idle-poweroff.timer
```

### MyApps: one small `services::nucbox` module in core

Three functions in `crates/myapps-core/src/services/nucbox.rs`. It is shared
by the whisper service, the command bar and the VoiceToText worker, so it
belongs in core like `whisper.rs`.

- `is_up(url) -> bool`: a TCP connect to the service's host and port with a
  300 ms timeout, cached for 15 s in a `static` so a busy page doesn't probe on
  every request. A TCP connect is what `wake` itself uses to tell if a box is
  up. On the LAN, a powered-off host fails fast (no ARP reply) and is caught
  by the timeout.
- `wake()`: runs `REMOTE_WAKE_COMMAND` (default unset = never wake). Set to
  `/usr/local/bin/wake nucbox --no-wait`, so MyApps reuses the script that
  already works out the broadcast address instead of sending UDP itself. The
  myapps unit's hardening (`NoNewPrivileges`, `ProtectSystem=strict`) allows
  both: the script is world-executable and a UDP broadcast needs no
  privileges.
- `wake_and_wait(url, timeout) -> bool`: `wake()`, then poll `is_up` every
  2 s until `timeout` (180 s in code, not a variable, until phase 1 measures
  the real boot time). It stores the state (`Asleep | Waking | Up`) in a
  `static` that the VoiceToText pages read.

Probing the *service* port, not SSH, matters: the box answers SSH well before
whisper-server has loaded its model.

### Whisper: a remote path next to the CLI

`whisper.cpp` ships `whisper-server`, an HTTP server with a multipart
`POST /inference` endpoint (`file`, `response_format=text`, `language=auto`),
which keeps one model loaded. Started with `--convert`, it runs ffmpeg itself,
so MyApps can send the **original upload** (a few MB of opus or m4a) instead
of the 16 kHz WAV (about 115 MB per hour of audio). That makes the upload
smaller and saves the odroid an ffmpeg run.

- `whisper::transcribe_remote(url, audio_path)`: streams the file into a
  multipart body (`reqwest` gains its `multipart` and `stream` features; the
  file is never read whole into the odroid's memory) with a long timeout
  (2 h). It returns the text or an error.
- **It doesn't take `WHISPER_SLOT`.** The slot exists to protect the odroid's
  RAM, and a remote job uses none. So Notes dictation keeps working locally
  while a long job runs on the nucbox, which is a bonus over today.
- `transcribe_clip` (interactive): `if is_up(remote) { remote } else { local
  as today }`. If the remote request fails, it falls back to local once, so a
  nucbox that disappears mid-request costs a retry, not an error.

### VoiceToText worker

The job loop stays as it is. Only `run_transcription` branches on the model:

```text
model == "nucbox":
    if wake_and_wait(WHISPER_REMOTE_URL, 180 s):
        text = transcribe_remote(...)          # on error → fall through
        if ok: model_used = "nucbox"; return
    model_used = default local model; note "nucbox did not wake"
    local path as today (ffmpeg + whisper-cli, holds WHISPER_SLOT)
local model:
    as today
```

`model_used` is updated in the same `UPDATE` that stores the result, so the
row always names the machine and model that produced the text. The note in the
notification comes from the same branch. There's no new column and no
migration.

A job that fails on the nucbox after it was up (the box was rebooted
mid-transcription) takes the same fallback. A long recording then runs slowly
on the odroid, which is today's behaviour, not a failure.

### Command bar LLM

`run_inference` gets the same pattern: if `LLAMA_REMOTE_URL` is set and up,
post there first. On a connection error, post to `LLAMA_SERVER_URL` as today.
The prompt is built for chatml, and the JSON schema constrains the output, so
the nucbox model must be a chatml model: Qwen2.5-7B-Instruct (Q4_K_M, about
4.7 GB) is the natural step up from the odroid's 1.5B. The KV-cache prefix
reuse (`cache_prompt` + `id_slot: 0`) works per server, so each one warms its
own cache.

The command bar stays enabled only when `LLAMA_SERVER_URL` is set: the remote
is an accelerator, never the only backend.

### nucbox side (infra repo, not this one)

New things for the nucbox play in `../infra/ansible/playbooks/site.yml`:

1. **`whisper_server` role.** whisper.cpp built with Vulkan (AUR
   `whisper.cpp-vulkan` or a git build in the style of `llama_cpp_git`), one
   model (`ggml-large-v3-turbo`, about 1.6 GB, a good speed/quality trade-off
   on an iGPU) and a systemd unit
   `whisper-server --host 192.168.0.93 --port 8082 --convert -m …`, plus
   ffmpeg.
2. **An inference `llama-server` unit** on `192.168.0.93:8083` with the 7B
   model, separate from Javier's ad-hoc `llama-server-git` use. The odroid's
   `llama_server` role is binary-download based and aarch64. The nucbox
   already has `/usr/bin/llama-server` from the AUR package, so this is a unit
   file, not a new install.
3. **Firewall.** Both ports accept the odroid only (`192.168.0.x/32`).
   whisper-server has no authentication, and audio is private. The cheapest
   way is the existing `ufw` role, applied to the nucbox with those two
   rules; llama-server additionally gets `--api-key`, kept in the vault.
4. **`idle_poweroff` role**, a systemd timer every minute that runs one
   script:
   - If the box has an established connection on 8082 or 8083, or a logged-in
     session (`loginctl list-sessions --no-legend` is non-empty), it touches
     `/run/idle-poweroff.stamp`.
   - If that stamp is older than 20 minutes (it is created at boot, so a fresh
     boot always gets 20 minutes),
     `systemctl poweroff --check-inhibitors=yes`.

   `--check-inhibitors=yes` makes the shutdown respect inhibitor locks, which
   a desktop session, a running restic backup (wrap it in `systemd-inhibit`)
   or anything else already takes. The default (`auto`) skips the check when
   there's no TTY, which a timer never has. With this rule, Javier sitting at
   the nucbox (or ssh'd into it) is never powered off under him.

   A one-minute sample misses short command-bar calls, which is fine: only
   the voice jobs woke the box, and they hold a connection for minutes.

## Configuration

Three optional variables. All unset means today's behaviour exactly, which is
also what `.env.example` and the test harness keep.

| Variable | Example | Meaning |
| --- | --- | --- |
| `WHISPER_REMOTE_URL` | `http://192.168.0.93:8082` | whisper-server on the nucbox; adds the `nucbox` model and the interactive fast path |
| `LLAMA_REMOTE_URL` | `http://192.168.0.93:8083` | llama-server on the nucbox; used first for the command bar when up |
| `REMOTE_WAKE_COMMAND` | `/usr/local/bin/wake nucbox --no-wait` | Command that sends the wake packet; split on whitespace, no shell. Unset: never wake, only use the nucbox when it happens to be up |

The llama API key adds a fourth variable (`LLAMA_REMOTE_API_KEY`) if phase 1
keeps it. Per AGENTS.md, each variable lands in the five places at once:
`.env.example`, `deploy/*.env.example`, the `deploy.sh` template, `cd.yml` (if
it becomes `DEPLOY_*`) and the table in `docs/deployment.md`.

## Failure modes

| What happens | Effect |
| --- | --- |
| nucbox not configured | Exactly today |
| WoL packet lost / firmware forgot WoL / nucbox unplugged | Job waits 180 s, then runs locally; notification says so |
| nucbox boots but whisper-server is broken | Port never opens → same as above |
| nucbox powered off mid-job (Javier rebooted it) | Request errors → job runs locally from the start |
| nucbox up but slow because Javier is gaming/compiling | Job is slower than usual; still far faster than the odroid |
| Interactive call while nucbox is off | Local, as today, plus at most 300 ms of probe once per 15 s |
| MyApps restarts while waiting for a wake | The job is `processing`, so `requeue_interrupted` puts it back to `pending` at startup, as for any interrupted job |
| Two pending nucbox jobs | One worker, one at a time: the second finds the box already up |

## Alternatives considered

- **Run whisper-cli over SSH** (`ssh nucbox whisper-cli …`). No daemon on
  the nucbox, encrypted transport and per-job model choice. But the `myapps`
  service user would need an SSH key and a login on the workstation, and it
  would reload the model for every job. Rejected for the larger attack
  surface; the HTTP services also give the command bar its fast path.
- **nucbox pulls jobs from MyApps** (a worker on the nucbox claims jobs over
  an authenticated API). This inverts the dependency nicely, but it adds an
  API, a credential and a second deployable. Overkill for one producer and
  one consumer on the same LAN.
- **Wake on every interactive call.** It would make the second command-bar
  query fast, but a single query would then cost a 20-minute workstation
  power-on. This is worth revisiting once suspend works (below).
- **Move MyApps to the nucbox.** That would undo the reason the odroid exists
  (always-on at a few watts).
- **Send magic packets from Rust.** About 20 lines, but the broadcast-address
  pitfalls are already solved in `wake`. Reusing it keeps one implementation.

## Decisions

- **Interactive calls never wake the nucbox.** Only background voice jobs
  pay for a boot.
- **Background work may slow down Javier's session on the nucbox.** One
  whisper job on the iGPU is short; if it bites, `Nice=`/`CPUWeight=` on the
  unit is the knob, not scheduling logic in MyApps.
- **Power-off first, suspend later.** WoL from S5 is what infra already
  proves. Suspend (S3/s2idle) would make a wake take seconds instead of a
  cold boot. That could change the interactive rule above, but WoL from
  suspend depends on the RTL8125 and the firmware, so it's an experiment
  for phase 5, not an assumption.
- **No new job status.** "waking nucbox…" is derived in memory, which avoids
  rebuilding `voice_to_text_jobs` for its `CHECK` constraint.

Open question for phase 1: the real time from magic packet to a whisper-server
answer. If it is well under 180 s, the timeout goes down. If it is over, the
timeout goes up and the UI hint says so.

## Implementation plan

Each phase ships on its own and is useful without the next one.

1. **Infra: services on the nucbox, by hand first.** `whisper-server` and the
   7B `llama-server` units, `ufw` rules, then from the odroid:
   `time (wake nucbox && curl -F file=@clip.m4a http://192.168.0.93:8082/inference)`.
   Measure boot-to-ready and transcription speed against the odroid. Turn the
   steps into roles once the numbers justify it.
2. **MyApps: command bar uses the nucbox LLM when it is up.** `services::nucbox::is_up`,
   `LLAMA_REMOTE_URL`, fallback to local on error. A test with the
   test harness: an unreachable remote (`127.0.0.1:9`) still answers from the
   local stub. This is the smallest change and gives an immediate win while
   Javier is at the nucbox.
3. **MyApps: remote whisper for interactive clips** (`transcribe_remote`,
   `WHISPER_REMOTE_URL`, the `transcribe_clip` branch, reqwest features). A
   test with a stub server checks that the remote path doesn't take
   `WHISPER_SLOT`.
4. **MyApps: voice jobs wake the nucbox** (`REMOTE_WAKE_COMMAND`,
   `wake_and_wait`, the `nucbox` model option, the state line, the
   "waking nucbox…" label and the fallback note). A test uses a fake wake
   command that opens a listener after a delay, and checks both the up and
   the timeout paths. Infra: `idle_poweroff` role.
5. **Later, if wanted:** WoL from suspend instead of power-off; then
   reconsider waking on interactive use, or a "wake nucbox" command-bar
   action in `ops.rs`.

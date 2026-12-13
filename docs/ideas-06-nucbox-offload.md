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
- *nucbox is not answering — it will be woken up; the first job takes about a minute
  longer.*

The four call sites in `jobs.rs` (the upload form, the upload handler, the
retry form and the retry handler) validate against
`Config::available_whisper_models()`, which lists the `ggml-*.bin` files on
disk. They switch to a small voice-crate helper that puts `nucbox` first when
`WHISPER_REMOTE_URL` is set. Without it, both handlers would drop the value
silently, and the upload would queue `base-q5_1`. The core function itself
stays local-only, because two other callers rely on it naming real files:
the command-bar mic takes `models.first()` as its local model, and
`whisper_available()` decides whether whisper exists at all. A `nucbox` job
that finds the URL unset (the variable was removed while jobs were queued)
takes the local fallback below.

When `REMOTE_WAKE_COMMAND` is unset, MyApps can't wake the box. The hint
then reads *nucbox is off — this job will run on the odroid unless it is
switched on*, and the worker probes once instead of waiting 180 s.

Choosing a local model keeps today's behaviour exactly, for when Javier knows
he wants the nucbox left alone.

### Job list (`/voice/`)

The list already polls. The worker claims a job (status `processing`)
before it wakes the nucbox, so while it waits for the boot that job shows
**"waking nucbox…"** instead of **processing**, then **processing**, then
**done**. No new database status is needed: the wake state in memory carries
the id of the job being waited for, and the list handler relabels that one
`processing` row. Only the text changes: the row keeps its `status-processing`
class, which is what keeps the list polling (`dashboard.rs`).

### Job detail and notification

`model_used` says where the job ran. If the nucbox didn't come up, or failed
partway through, the job ran on the odroid with the default local model, and
the push notification says which of the two happened:

> Transcription complete: interview.m4a (412 s, on odroid — nucbox did not answer)

> Transcription complete: interview.m4a (2210 s, on odroid — nucbox failed: connection reset)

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
  300 ms timeout. Interactive callers and page renders use a 15 s cache in a
  `static`, so a busy page doesn't probe on every request; `wake_and_wait`
  always probes fresh. A TCP connect is what `wake` itself uses to tell if a box is
  up. On the LAN, a powered-off host fails fast (no ARP reply) and is caught
  by the timeout.
- `wake()`: runs `REMOTE_WAKE_COMMAND` (default unset = never wake). Set to
  `/usr/local/bin/wake nucbox --no-wait`, so MyApps reuses the script that
  already works out the broadcast address instead of sending UDP itself. The
  myapps unit's hardening (`NoNewPrivileges`, `ProtectSystem=strict`) allows
  both: the script is world-executable and a UDP broadcast needs no
  privileges.
- `wake_and_wait(url, job_id, timeout) -> bool`: every 2 s until `timeout`
  (180 s in code, not a variable, until phase 1 measures the real boot time),
  run `wake()` and then probe `is_up`, uncached. Sending the packet on every
  poll matters. `wake` sends nothing while the box still answers SSH, so a
  nucbox that is halfway through its idle power-off would otherwise never get
  the packet that brings it back. Magic packets to a running box are
  harmless. While it waits, it keeps the job id in a `static
  Mutex<Option<i64>>`, which the job list reads to relabel that row. The
  awake/asleep hint on the upload page uses the cached `is_up`, not a stored
  state, so it can't go stale when the box powers off. With
  `REMOTE_WAKE_COMMAND` unset it probes once and returns, because nothing
  would wake the box.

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
  file is never read whole into the odroid's memory). A worker job gets a
  long timeout (2 h), and a clip gets a short one (60 s). The client sets TCP
  keepalive (`tcp_keepalive` 30 s, with reqwest's interval and retry
  settings), so a nucbox that loses power mid-job is detected within about a
  minute rather than after the 2 h timeout. It returns the text or an
  error.
- **It doesn't take `WHISPER_SLOT`; it takes `REMOTE_WHISPER_SLOT`.**
  `WHISPER_SLOT` exists to protect the odroid's RAM, and a remote job uses
  none. But whisper-server runs one inference at a time, so a second
  process-wide semaphore mirrors it. The worker queues on it; a clip
  `try_acquire`s it. So Notes dictation keeps working, locally, while a long
  job runs on the nucbox, instead of waiting behind it (nginx allows a
  request up to 3600 s).
- `transcribe_clip` (interactive): if the nucbox is up and
  `REMOTE_WHISPER_SLOT` is free, it goes remote; otherwise it runs locally as
  today. If the remote request fails or times out, it falls back to local
  once, so a nucbox that disappears mid-request costs a retry, not an
  error.

### VoiceToText worker

The job loop stays as it is. Only `run_transcription` branches on the model:

```text
model == "nucbox":
    repeat at most twice:                      # 2nd try: box was shutting down
        if wake_and_wait(WHISPER_REMOTE_URL, job.id, 180 s):
            text = transcribe_remote(...)      # holds REMOTE_WHISPER_SLOT
            if ok: model_used = "nucbox"; return
            note = "nucbox failed: <error>"
            if error was not a connect error: break
        else:
            note = "nucbox did not answer"; break
    model_used = default local model
    local path as today (ffmpeg + whisper-cli, holds WHISPER_SLOT)
local model:
    as today
```

`model_used` is updated in the same `UPDATE` that stores the result, both
the `done` and the `failed` one, so the row always names the machine and
model that actually ran. If a fallback run fails too, the row then says
`base-q5_1`, not `nucbox`, so the retry form still offers `nucbox`. The note in the
notification comes from the same branch. There's no new column and no
migration.

A connect error right after the box looked up usually means the idle timer
was powering it off, so the worker wakes it once more before giving up. A job
that fails on the nucbox after it started (the box was rebooted
mid-transcription, detected by keepalive) takes the local fallback. A long recording then runs slowly
on the odroid, which is today's behaviour, not a failure.

### Command bar LLM

`run_inference` gets the same pattern: if `LLAMA_REMOTE_URL` is set and up,
post there first, with a short timeout (20 s until phase 1 measures the 7B). On **any** remote failure (connect
error, timeout, or a non-2xx status: llama-server opens its port before the
model is loaded and answers 503 until then), post to `LLAMA_SERVER_URL` as
today, with its existing 120 s timeout.
The prompt is built for chatml, and the JSON schema constrains the output, so
the nucbox model must be a chatml model: Qwen2.5-7B-Instruct (Q4_K_M, about
4.7 GB) is the natural step up from the odroid's 1.5B. The KV-cache prefix
reuse (`cache_prompt` + `id_slot: 0`) works per server, so each one warms its
own cache.

The command bar stays enabled only when `LLAMA_SERVER_URL` is set: the remote
is an accelerator, never the only backend.

### nucbox side (infra repo, not this one)

New things for the nucbox play in `../infra/ansible/playbooks/site.yml`:

Binaries and models for both services live under `/opt`, like the odroid's
`/opt/llama.cpp/models`, not in `~/.local` or `~/Models`. The home directory
is mode 0700 and hidden by the units' own `ProtectHome=yes`, so a service
could not read anything kept there. Models downloaded to `~/Models` are
copied in.

1. **`whisper_server` role.** whisper.cpp built from git with
   `-DGGML_VULKAN=1` and its own ggml linked statically, installed to
   `/opt/whisper.cpp`. There is no AUR `whisper.cpp-vulkan`, and
   `extra/whisper-cpp` shares the `ggml` that `llama.cpp-vulkan` provides,
   which would tie whisper-server to every llama.cpp upgrade. One
   model (`ggml-large-v3-turbo`, about 1.6 GB, a good speed/quality trade-off
   on an iGPU) and a systemd unit
   `whisper-server --host 0.0.0.0 --port 8082 --convert -m …` with
   `Restart=on-failure`, plus ffmpeg. It binds to all addresses, not to
   `192.168.0.93`: after a cold boot the unit can start before DHCP has
   handed out that address, the bind fails, and every wake would fall back
   to the odroid. Point 3 is what limits who can connect.
2. **An inference `llama-server` unit** on port 8083 (same `0.0.0.0` bind and
   restart policy) with the 7B
   model, separate from Javier's ad-hoc `llama-server-git` use. The odroid's
   `llama_server` role is binary-download based and aarch64. The nucbox
   already has `/usr/bin/llama-server` from the AUR package, so this is a unit
   file plus the model: Qwen2.5-7B-Instruct is not on the box yet, so it is a
   new 4.7 GB download into `/opt/llama.cpp/models`.
3. **Access: the odroid only.** whisper-server has no authentication, and
   audio is private. Both units get `IPAddressDeny=any` plus
   `IPAddressAllow=<odroid IP>` (systemd's per-unit eBPF filter), which
   needs a DHCP reservation for the odroid. The existing `ufw` role is no
   fit: it installs with apt (the nucbox is Arch), opens the odroid's own
   ports, and its default-deny would cut off whatever else Javier serves on
   his workstation. With the IP filter, an `--api-key` on llama-server adds
   nothing, so there is none.

   The filter limits who can connect, not what a crafted file can do, and
   with `--convert` ffmpeg now parses uploaded audio on the workstation. So
   both units also run with `DynamicUser=yes`, `ProtectHome=yes` and
   `PrivateTmp=yes` (plus `SupplementaryGroups=render` for the Vulkan
   device), which keeps Javier's home out of reach.
4. **`idle_poweroff` role**, a systemd timer every minute that runs one
   script:
   - If the box has an established connection on 8082 or 8083, or a session
     of class `user` (`loginctl list-sessions --json=short | jq -e
     'any(.class == "user")'`; `-o json` is ignored and prints the table), or
     a running backup (`pgrep -x restic`), it touches
     `/run/idle-poweroff.stamp`. Counting any session would never power off:
     `restic_backup` enables lingering for javier, which keeps a `manager`
     session open, and a login screen adds a `greeter` one.
   - If any of those checks *fails* (not "false", but an error), it also
     touches the stamp. A broken check keeps the box on; it never shuts it
     down.
   - If that stamp is older than 20 minutes (it is created at boot, so a fresh
     boot always gets 20 minutes),
     `systemctl poweroff --check-inhibitors=yes`.

   The `user`-session check is what keeps Javier's work safe, at the desk or
   over SSH. Inhibitor locks can't do that job: a KDE session holds only
   delay locks and `handle-*` block locks, and neither stops a
   `systemctl poweroff`. `--check-inhibitors=yes` is kept anyway, so that a
   program that does take a shutdown block lock is respected. The default
   (`auto`) skips the check without a TTY, which a timer never has. Work that
   runs with nobody logged in (a rootless podman container, a
   `systemd-run --user` build) is kept alive the same way: wrap it in
   `systemd-inhibit --what=shutdown`.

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

They are set for the production instance only. `myapps-stage` runs on the
same odroid as a separate process, so its `REMOTE_WHISPER_SLOT` can't see
prod's jobs: a stage clip could queue behind a long prod transcription on
whisper-server, and a stage voice job would wake the workstation.

Per AGENTS.md, each variable lands in the five places at once:
`.env.example`, `deploy/*.env.example`, the `deploy.sh` template, `cd.yml` (if
it becomes `DEPLOY_*`) and the table in `docs/deployment.md`.

## Failure modes

| What happens | Effect |
| --- | --- |
| nucbox not configured | Exactly today |
| WoL packet lost / firmware forgot WoL / nucbox unplugged | Job waits 180 s, then runs locally; notification says so |
| nucbox boots but whisper-server is broken | Port never opens → same as above |
| nucbox powered off mid-job (Javier rebooted it, power cut) | Request errors, or keepalive notices within about a minute → job runs locally from the start |
| Job starts while the idle timer is powering the nucbox off | Connect error → wake again once → runs on the nucbox after the reboot |
| Dictation while a long job runs on the nucbox | `REMOTE_WHISPER_SLOT` is taken → clip runs locally, as today |
| nucbox llama-server still loading its model (503) | Command bar falls back to the odroid |
| nucbox llama-server slow (cold cache, GPU busy with Javier's work) | Command bar waits for the remote timeout, then the odroid: worse than today by that timeout, which is why phase 1 sets it from a measurement |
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
- **The services cost about 7 GB of the nucbox's RAM while it is on.** That
  is whisper large-v3-turbo plus the 7B llama with its context, held in GTT,
  which on the iGPU is system RAM, on a box with 30 GiB and no swap. When
  Javier needs that memory for his own models, he runs `systemctl stop
  whisper-server llama-server`. MyApps then falls back to the odroid, which
  is why the fallback has to be solid. While they are stopped, uploads
  should pick a local model: a `nucbox` job would wait 180 s for a port that
  never opens, then run locally. Both units get `OOMScoreAdjust=1000`,
  so if system RAM runs out the kernel kills them first, not his work. That
  doesn't protect GTT: the 23 GiB the iGPU may borrow is a separate cap that
  no OOM kill frees. While the services hold their share of it, a GPU model
  of Javier's that used to fill GTT fails to load instead, and stopping the
  services is the remedy. Phase 1
  measures the real cost as the change in
  `/sys/class/drm/card*/device/mem_info_gtt_used`: Vulkan weights and the KV
  cache live in GTT, which per-process RSS doesn't count.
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
   7B `llama-server` units with their `IPAddressAllow`, then from the odroid:
   `time (wake nucbox --no-wait; until curl -sf -F file=@clip.m4a
   http://192.168.0.93:8082/inference; do sleep 2; done)`. That measures
   packet-to-transcript, not packet-to-SSH, and doesn't give up after
   `wake`'s 120 s. Measure transcription speed against the odroid too, and
   confirm three things the design relies on: where `--convert` writes its
   temporary WAV (the unit may need a writable `WorkingDirectory` or
   `PrivateTmp`), whisper-server loads its model
   before it listens, and it serves one request at a time. Also time one
   command-bar prompt on the 7B, with an empty and with a warm prompt cache,
   and set the remote LLM timeout from that instead of the guessed 20 s.
   Turn the
   steps into roles once the numbers justify it.
2. **MyApps: command bar uses the nucbox LLM when it is up.** `services::nucbox::is_up`,
   `LLAMA_REMOTE_URL`, fallback to local on error. Tests with the test
   harness use a stub remote that accepts the connection and then answers
   503 or stalls past the 20 s timeout (an unreachable address would never
   reach the request), and check that the local stub answers. This is the smallest change and gives an immediate win while
   Javier is at the nucbox.
3. **MyApps: remote whisper for interactive clips** (`transcribe_remote`,
   `WHISPER_REMOTE_URL`, the `transcribe_clip` branch, reqwest features). A
   test with a stub server checks that the remote path doesn't take
   `WHISPER_SLOT`, that a clip goes local while `REMOTE_WHISPER_SLOT` is
   held, and that a remote that answers 503 falls back to local.
4. **MyApps: voice jobs wake the nucbox** (`REMOTE_WAKE_COMMAND`,
   `wake_and_wait`, the `nucbox` model option, the state line, the
   "waking nucbox…" label and the fallback note). A test uses a fake wake
   command that opens a listener after a delay, and checks the up path, the
   timeout path, and an up-then-503 remote, after which the row's
   `model_used` must name the local model. Infra: `idle_poweroff` role.
5. **Later, if wanted:** WoL from suspend instead of power-off; then
   reconsider waking on interactive use, or a "wake nucbox" command-bar
   action in `ops.rs`.

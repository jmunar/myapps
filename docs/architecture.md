# MyApps — Architecture

## Tech Stack

| Layer            | Choice                          |
|------------------|---------------------------------|
| Language         | Rust                            |
| HTTP framework   | Axum                            |
| Database         | SQLite (via sqlx, runtime-checked queries, per-app authorizer isolation) |
| Frontend         | HTMX + server-rendered HTML     |
| Charts           | Chart.js 4.x (client-side)      |
| Auth             | Argon2 + server-side sessions   |
| Bank aggregator  | Enable Banking PSD2 API         |
| Investment data  | Indexa Capital REST API (read-only) |
| Notifications    | Web Push API (VAPID)            |
| Speech-to-text   | whisper.cpp (via CLI subprocess) |
| LLM inference    | llama.cpp server (HTTP API)     |
| Audio conversion | ffmpeg                          |
| Reverse proxy    | nginx + certbot                 |
| Process manager  | systemd                         |

## Binary Structure

A single binary with subcommands:

```
myapps serve                # Start the HTTP server
myapps cron                 # Run scheduled tasks for all deployed apps (e.g. bank sync)
myapps create-user          # Create a user from the command line
myapps invite               # Generate a single-use invite link (48h)
myapps generate-vapid-keys  # Generate VAPID key pair for push notifications
myapps seed --user <name>           # Seed all apps for a user (cleans existing app data)
myapps delete-user --username <name>            # Delete a user and all their data
myapps delete-user-app-data --username <name>   # Delete all app data (keeps user account)
myapps delete-user-app-data --username <name> --app leanfin  # Delete data for one app only
myapps cleanup-users --days 7       # Delete users inactive for >7 days
```

All subcommands share the same configuration and database. Each app receives
a scoped connection pool whose SQLite authorizer restricts table access to
only the app's own prefixed tables (see *Database Isolation* below).

## Project Layout

The project is a Cargo workspace with separate crates for core infrastructure
and each app.

```
myapps/
├── Cargo.toml               # Workspace root + thin binary crate
├── src/
│   ├── main.rs              # CLI entrypoint (~10 lines, delegates to myapps_core::cli)
│   └── lib.rs               # Re-export facade for test compatibility
├── crates/
│   ├── myapps-core/         # Shared infrastructure
│   │   ├── migrations/      # Core SQLite migrations (auth, sessions, settings)
│   │   └── src/
│   │       ├── auth/        # Authentication & session management
│   │       ├── cli.rs       # CLI parsing + command dispatch (clap)
│   │       ├── command/     # Natural-language command bar (LLM-powered)
│   │       ├── components.rs # Shared rendering helpers (HTML/script escaping, JSON viewer)
│   │       ├── config.rs    # Configuration (env vars)
│   │       ├── db.rs        # Database pool and migrations
│   │       ├── i18n/        # Shared translations (auth, launcher, command bar)
│   │       ├── layout.rs    # Page shell + nav builder; inlines the shared page scripts
│   │       ├── models/      # Shared domain types (User, Session, Invite, settings)
│   │       ├── registry.rs  # App trait + registry (AppInfo, BoxFuture, deployed_app_instances)
│   │       ├── routes/      # Top-level router, auth routes, launcher, PWA, settings
│   │       └── services/    # Shared services (Web Push, Whisper transcription)
│   ├── myapps-leanfin/      # LeanFin expense tracker
│   │   ├── migrations/      # LeanFin database migrations
│   │   ├── static/          # style.css (App::css()) + chart and selector JS
│   │   ├── tests/           # LeanFin integration tests
│   │   └── src/             # Handlers, services, models, i18n, ops, period
│   ├── myapps-mindflow/     # MindFlow thought capture + mind map
│   │   ├── migrations/
│   │   ├── static/          # style.css + mind-map.js (d3 force graph)
│   │   ├── tests/
│   │   └── src/
│   ├── myapps-voice-to-text/ # VoiceToText audio transcription
│   │   ├── migrations/
│   │   ├── static/          # style.css + recorder.js (in-browser mic capture)
│   │   ├── tests/
│   │   └── src/
│   ├── myapps-form-input/      # FormInput custom forms with row sets
│   │   ├── migrations/
│   │   ├── static/          # style.css + column editor and entry/view grid JS
│   │   ├── tests/
│   │   └── src/
│   ├── myapps-notes/          # Notes markdown note-taking
│   │   ├── migrations/
│   │   ├── static/style.css
│   │   ├── tests/
│   │   └── src/
│   ├── myapps-file-clipboard/ # FileClipboard cross-device file sharing
│   │   ├── migrations/
│   │   ├── static/            # style.css + upload.js (drag-and-drop uploader)
│   │   ├── tests/
│   │   └── src/
│   ├── myapps-challenges/     # Challenges graded maths, physics and data-science practice
│   │   ├── migrations/
│   │   ├── static/            # style.css + challenges-math.js (KaTeX typesetting)
│   │   ├── tests/
│   │   └── src/               # bundle.rs: the prepared-dataset format
│   ├── myapps-challenges-prep/ # Workstation tool: prepares dataset bundles (never deployed); datasets/ holds the data-science deck, solves/ the kept solver runs
│   └── myapps-test-harness/ # Shared test utilities (spawn_app, spawn_app_with, Options, TestApp);
│                            # test servers bind 127.0.0.2 so sandbox metadata probes miss them
├── tests/                   # Root integration tests
│   ├── harness/mod.rs       # Platform spawners over myapps-test-harness (all apps registered)
│   └── auth_tests.rs        # Platform auth, launcher, settings, invite tests
├── models/                  # Whisper GGML model files (gitignored)
├── static/                  # core.css, vendor JS (htmx, chart.js, d3, notes bundle),
│                            # shared page scripts (nav-swipe, command-bar, push, sw-register), PWA assets
├── tools/
│   └── notes-vendor/        # npm + esbuild setup that produces static/notes-vendor.bundle.js
├── .opencode/               # OpenCode commands and subagent prompts
├── .openshell/              # osw agent image + provider profiles (see docs/openshell.md)
├── openshell.yaml           # osw sandbox manifest for this repo
├── .githooks/               # Git hooks installed by `make hooks`
├── .github/
│   ├── workflows/           # CI, CD, audit
│   └── dependabot.yml
├── Makefile                 # Dev shortcuts (workspace-wide: fmt, lint, test, check)
├── deploy.sh                # Deploy script (release-deploy for CI, build/install for local)
└── scripts/                 # Screenshot automation, git-hook scripts,
                             # osw + osw-gateway (OpenShell sandboxes) and their
                             # self-check test_osw.py
```

## Routing Structure

After login, the top-level router serves:

- `/` — App launcher (grid of visible apps + external app shortcuts, configurable per user)
- `/launcher/edit` — Edit mode: drag to reorder, toggle app visibility (HTMX partial)
- `/launcher/grid` — Normal mode grid fragment (HTMX partial)
- `POST /launcher/visibility` — Set app visibility preference (HTMX partial)
- `POST /launcher/order` — Save the card order (`order=key,key,…`), posted by
  `static/launcher-order.js` after a drag; 204
- `POST /settings/language` — Set user language preference (redirects back)
- `/manifest.json` — PWA manifest (dynamic, base_path-aware)
- `/sw.js` — Service worker (dynamic, base_path injected, push handlers)
- `/push/vapid-key` — VAPID public key (GET, protected)
- `/push/subscribe` — Register push subscription (POST, protected)
- `/push/unsubscribe` — Remove push subscription (POST, protected)
- `/invite/{token}` — Invite-link registration (GET form, POST submit; public)
- `/login`, `/logout` — Authentication (public)
- `POST /command/transcribe` — Record audio → whisper transcription (protected, requires whisper models)
- `POST /command/interpret` — Parse natural-language input via LLM (protected, requires `LLAMA_SERVER_URL`)
- `POST /command/execute` — Execute a confirmed command action (protected)
- `/leanfin/` — LeanFin sub-app (nested router)
  - `/leanfin/` — Transactions dashboard
  - `/leanfin/transactions` — Transaction list (HTMX partial)
  - `/leanfin/accounts` — Account management (bank + Indexa + manual)
  - `POST /leanfin/accounts/{id}/reauth` — Re-authorize expired bank session
  - `POST /leanfin/accounts/{id}/delete` — Delete account and its data
  - `POST /leanfin/accounts/{id}/archive` — Archive account (blocked if unallocated transactions; a tracked investment account holding a value is refused, a bank account holding a value redirects to the confirmation)
  - `/leanfin/accounts/{id}/archive-confirm` — Archive a bank account that still holds money: records a final balance on a chosen date (GET form, POST submit)
  - `/leanfin/accounts/{id}/track` — Start tracking a manual account as an investment, or change its start date (GET form, POST submit; asks whether it was funded after the date when there is no earlier entry)
  - `POST /leanfin/accounts/{id}/untrack` — Stop tracking (deletes its tracking row and money moved)
  - `POST /leanfin/accounts/{id}/unarchive` — Unarchive account
  - `/leanfin/accounts/{id}/name` — Rename an account in place (GET swaps in the editor, POST saves and swaps back; HTMX)
  - `/leanfin/accounts/indexa/link` — Link Indexa Capital accounts (GET selection form, POST submit)
  - `/leanfin/accounts/manual/new` — Create a manual account (GET form, POST submit)
  - `/leanfin/accounts/manual/{id}/edit` — Edit manual account metadata (GET form, POST submit)
  - `/leanfin/accounts/manual/{id}/value` — Record a new value for a manual account (GET form, POST submit)
  - `/leanfin/accounts/manual/{id}/import-csv` — Bulk-import balance history from CSV (GET form, POST multipart upload)
  - `POST /leanfin/sync` — Trigger transaction sync for the user (HTMX partial)
  - `/leanfin/balance-evolution?account_id=` — Balance evolution page (Chart.js line chart; `account_id` preselects one account)
  - `/leanfin/balance-evolution/data?account_id=&window=10w&current=1` — Balance chart data (HTMX)
  - `/leanfin/invest?year=` — Invest tab: savings split into earnings − costs and investment gain, one calendar year in month buckets
  - `/leanfin/invest/data?year=` — The tab's cards and chart payload (HTMX)
  - `POST /leanfin/invest/flows`, `POST /leanfin/invest/flows/{id}/delete` — Money moved in and out of a tracked account (Indexa's are imported and read-only)
  - `POST /leanfin/invest/rules`, `POST /leanfin/invest/rules/{id}/delete` — Deposit rules (a bank transfer matching a text is suggested as a deposit)
  - `POST /leanfin/invest/suggestions/{txn_id}/confirm`, `.../dismiss` — Write a suggested deposit (or re-date the existing one), or hide it
  - `/leanfin/breakdown` — Breakdown page (single-group selector + time series + per-label bar chart + transaction list)
  - `/leanfin/breakdown/chart?group_id=1&window=10w&current=1` — Breakdown chart payload (HTMX; one JSON payload drives both charts)
  - `/leanfin/expenses` — Permanent redirect to `/leanfin/breakdown` (the tab's former name)
  - `/leanfin/labels` — Create label, create group, then the groups list (labels as chips)
  - `/leanfin/labels/{id}/panel` — Label detail frame: rename, move, rules, delete (HTMX)
  - `POST /leanfin/labels/{id}/group` — Move a label to another group
  - `/leanfin/label-groups/{id}/panel` — Group detail frame: rename, delete (HTMX)
  - `POST /leanfin/label-groups/create` — Create an empty group
  - `POST /leanfin/label-groups/{id}/edit` — Rename a group
  - `POST /leanfin/label-groups/{id}/delete` — Delete a group (its labels fall back to the default group; `is_default` rows refuse)
  - `POST /leanfin/transactions/{id}/done` — Commit the rule-suggested allocation for a transaction
  - `/leanfin/settings` — Enable Banking credentials and Indexa API token (GET form, POST multipart)
- `/voice/` — VoiceToText sub-app (nested router)
  - `/voice/` — Job list dashboard (auto-polls for status updates via HTMX)
  - `/voice/new` — Upload form + browser mic recording (MediaRecorder API)
  - `POST /voice/upload` — Multipart file upload, queues transcription job
  - `/voice/jobs/list` — HTMX partial for polling job status updates
  - `/voice/jobs/{id}` — Job detail with transcription text + retry with different model
  - `POST /voice/jobs/{id}/delete` — Delete job and audio file (HTMX partial)
  - `POST /voice/jobs/{id}/retry` — Re-transcribe with a different model (redirects to jobs list)
- `/mindflow/` — MindFlow sub-app (nested router)
  - `/mindflow/` — Mind map page (D3.js visualization + quick capture)
  - `/mindflow/map-data` — Mind map JSON data (categories + thoughts as nodes/links)
  - `/mindflow/categories` — Category CRUD
  - `POST /mindflow/categories/create` — Create category
  - `POST /mindflow/categories/{id}/edit` — Edit category
  - `POST /mindflow/categories/{id}/archive` — Archive category
  - `POST /mindflow/categories/{id}/unarchive` — Unarchive category
  - `POST /mindflow/categories/{id}/delete` — Delete category
  - `POST /mindflow/capture` — Quick thought capture (HTMX partial)
  - `/mindflow/thoughts/{id}` — Thought detail (comments, actions, recategorize)
  - `POST /mindflow/thoughts/{id}/comment` — Add comment (HTMX partial)
  - `POST /mindflow/thoughts/{id}/archive` — Toggle thought archive status
  - `POST /mindflow/thoughts/{id}/recategorize` — Change thought category
  - `POST /mindflow/thoughts/{id}/action` — Create action from thought
  - `POST /mindflow/thoughts/{id}/sub-thought` — Create nested sub-thought
  - `/mindflow/inbox` — Uncategorized thoughts list
  - `POST /mindflow/inbox/recategorize` — Bulk recategorize selected thoughts
  - `/mindflow/actions` — All actions list
  - `POST /mindflow/actions/{id}/toggle` — Toggle action done/pending
  - `POST /mindflow/actions/{id}/delete` — Delete action
- `/forms/` — FormInput sub-app (nested router)
  - `/forms/` — Input list (all saved inputs)
  - `/forms/new` — New input page (tabs: fill grid manually, or upload CSV)
  - `POST /forms/inputs/create` — Save input as CSV
  - `POST /forms/inputs/create-from-csv` — Create an input by uploading a CSV
    (multipart). Validates column count; in fixed-row mode also enforces row
    count and first-column key alignment with the selected row set.
  - `/forms/inputs/{id}` — View input detail (editable spreadsheet grid with
    per-column sort and a single global search box; double-click any cell to
    edit in place; text columns flagged as multi-line render on their own row
    beneath the main row)
  - `POST /forms/inputs/{id}/cell` — Persist a single-cell edit (row, col, value)
  - `POST /forms/inputs/{id}/rows` — Append an empty row; responds with that
    row's markup, rendered by the same code path as the full page so the client
    can append it verbatim. Dynamic inputs only (400 for fixed-row inputs).
  - `POST /forms/inputs/{id}/rows/delete` — Delete row `row`; dynamic inputs
    only. Deleting renumbers the stored CSV, so the client re-indexes the
    remaining rows to keep later cell saves addressing the right record.
  - `POST /forms/inputs/{id}/rows/move` — Move CSV line `from` to line `to`,
    shifting the rows between; dynamic inputs only. The client sends moves one
    at a time and re-indexes its rows from the new order.
  - `POST /forms/inputs/{id}/delete` — Delete input
  - `/forms/row-sets` — Row set list + create form
  - `POST /forms/row-sets/create` — Create row set
  - `POST /forms/row-sets/{id}/delete` — Delete row set and its inputs
  - `/forms/form-types` — Form type list + create form
  - `POST /forms/form-types/create` — Create form type
  - `/forms/form-types/{id}/edit` — Edit form type (GET form, POST submit)
  - `POST /forms/form-types/{id}/delete` — Delete form type and its inputs
- `/notes/` — Notes sub-app (nested router). Local-first: body content lives
  in a Yjs CRDT per note, persisted to IndexedDB on each client and synced
  between peers over a per-note WebSocket relay. See "Notes sync" below.
  - `/notes/` — Notes list (grid of note cards, pinned first)
  - `POST /notes/new` — Create empty note (redirects to edit)
  - `/notes/{id}/edit` — Edit note (Tiptap + Yjs editor, mounted client-side)
  - `POST /notes/{id}/save` — Save note title (body flows through the
    WebSocket — this endpoint is title-only)
  - `POST /notes/{id}/delete` — Delete note
  - `POST /notes/{id}/toggle-pin` — Pin/unpin note
  - `POST /notes/{id}/dictate` — Voice dictation (audio upload → whisper
    transcription; the result is inserted into the Tiptap editor by the
    client bootstrap)
  - `GET /notes/{uuid}/ws` — WebSocket sync endpoint. Speaks the
    `y-protocols/sync` exchange (SyncStep1 / SyncStep2 / Update). Each note
    has an in-memory `Room` (a `yrs::Doc` + a `tokio::broadcast` channel);
    every accepted update is applied to the doc, persisted as a row in
    `notes_note_updates`, and rebroadcast to other peers connected to the
    same note. A background task evicts idle rooms (no subscribers for
    ≥60s), snapshotting their update log into a single row.

- `/file_clipboard/` — FileClipboard sub-app (nested router). File contents
  live on disk, not in SQLite; see "FileClipboard storage" below.
  - `/file_clipboard/` — Drop zone, retention setting, and file list
  - `GET /file_clipboard/files/list` — File list partial (HTMX)
  - `POST /file_clipboard/upload` — Streaming multipart upload. The route
    disables axum's 2 MB default body limit; size, quota and free-space limits
    are enforced while the bytes stream past
  - `GET /file_clipboard/files/{id}/download` — Download (range-capable,
    always `Content-Disposition: attachment` + `nosniff`)
  - `POST /file_clipboard/files/{id}/delete` — Delete file and its bytes
  - `POST /file_clipboard/settings` — Set the deletion period (1–365 days)

- `/challenges/` — Challenges sub-app (nested router). Problems come from a
  shared catalogue (`challenges_problems`, no `user_id`) loaded from bundles
  that `myapps-challenges-prep` writes on a workstation, with `myapps import
  --app challenges --dataset <file>`; problems a newer bundle drops are retired
  (`retired_at`), never deleted. The grader's estimates and rubric answers come
  in the same bundle as tags (`challenges_problem_tags`, one row per problem and
  kind), replaced on every load; draws at a dataset's top level rank problems
  by the `grade_prior` tag (see `selector.rs`). A problem may carry its own
  source (`source_url`, `source_title`; the data-science deck cites one per
  item), else the dataset's; an `answer_type` of `text` is a prose answer,
  shown as the solution's first line rather than typeset.
  Maths is typeset client-side by KaTeX, vendored under `static/katex/`.
  - `/challenges/` — Dataset picker (UGPhysics, Hendrycks MATH, Data science), minus the
    datasets the user hid, which are listed below it with a Show button
  - `POST /challenges/datasets/{key}/hidden` — Hide or show a dataset
    (`challenges_hidden_datasets`); returns the picker fragment to htmx
  - `/challenges/practice/{key}` — The problem in progress in that dataset
    (`challenges_current`), drawing one if there is none: a uniformly random
    subject, then a level near yours in it, unseen problems first. One URL per
    dataset, `Cache-Control: no-store`, so reloads, restarts and the back
    button all come back to the same problem
  - `POST /challenges/practice/{key}/attempt` — Record a self-marked attempt
    on the current problem, move the per-subject level (2-up/1-down) and draw
    the next; a stale problem id records nothing. htmx swaps the next problem
    (with any level-change notice) into the page, so no history entry is made
  - `POST /challenges/practice/{key}/skip` — Replace the current problem
    without recording anything; swapped in the same way
  - `/challenges/problems/{id}` — Old per-problem links: redirect to the
    problem's practice page
  - `/challenges/review` — Mistakes per dataset (due, waiting, cleared) and
    the cooling-off control. A mistake is a problem whose latest wrong attempt
    has fewer than two right ones after it; it is due once its last attempt is
    older than the user's cooling-off (`challenges_settings`, default 3 days).
    Derived from `challenges_attempts` on every read, never stored. The nav's
    Review tab carries the due count across visible datasets
    (`layout::NavBadge`)
  - `POST /challenges/review/delay` — Set the cooling-off to 0, 1, 3 or 7
    days (anything else is a 400); returns the landing fragment and the badge
    out of band
  - `/challenges/review/{key}` — The mistake being replayed in that dataset
    (`challenges_review_current`), taking the oldest due one if there is none,
    or a done panel. `Cache-Control: no-store`, like practice
  - `POST /challenges/review/{key}/attempt` — Record a replay
    (`is_review = 1`: never moves the level, the graded ability or the stats)
    and move to the next due mistake, never straight back to this one; swaps
    a one-line result, the next mistake and the badge
  - `POST /challenges/review/{key}/skip` — Not now: the next due mistake,
    recording nothing; the only one due stays
  - `/challenges/stats` — Accuracy and current level per subject and per level,
    over practice answers, plus each dataset's mistakes
  - `/challenges/diagrams/{hash}` — A rendered Asymptote diagram
    (`challenges_diagrams`, keyed by the SHA-256 of its source), served as
    `image/svg+xml` with a sandboxing CSP and cached as immutable

## Request Logging

Every completed request emits one INFO line carrying the method, the matched
route template, the numeric user id, the status and the latency:

```
INFO request{method=GET path=/file_clipboard/files/{file_id}/download user_id=1}:
  finished processing request method=GET path=/file_clipboard/files/{file_id}/download user_id=1 status=404 latency=0 ms
```

The values are in the message itself, not only on the `request` span, because
journald stores just the event message as `MESSAGE` and grafito renders
`MESSAGE` alone: a span-only field would be invisible in the log viewer. The
span still carries them for grouping and for the structured journal fields.

The template is logged, never the concrete path, so ids in the URL stay out;
neither is the query string (a search term, a file token) nor the username
(which may be an email address). The id still ties one session's requests
together. A request rejected before its router matches — an app sub-route
whose session expired — logs without a `path`.

## Database Schema

### users

| Column        | Type    | Notes                     |
|---------------|---------|---------------------------|
| id            | INTEGER | PK, autoincrement         |
| username       | TEXT    | UNIQUE, NOT NULL          |
| password_hash  | TEXT    | Argon2 hash               |
| created_at     | TEXT    | ISO 8601                  |
| last_active_at | TEXT    | Nullable, updated hourly by auth middleware |

### sessions (app login sessions)

| Column     | Type    | Notes                        |
|------------|---------|------------------------------|
| token      | TEXT    | PK, random 256-bit hex       |
| user_id    | INTEGER | FK → users                   |
| expires_at | TEXT    | ISO 8601                     |
| created_at | TEXT    | ISO 8601                     |

### invites

| Column     | Type | Notes                                  |
|------------|------|----------------------------------------|
| token      | TEXT | PK, random 256-bit hex                 |
| expires_at | TEXT | ISO 8601, 48h from creation            |
| used_at    | TEXT | Nullable, set when invite is consumed  |
| created_at | TEXT | ISO 8601                               |

App-specific table schemas live alongside their migrations in each crate's
`migrations/` directory (e.g. `crates/myapps-leanfin/migrations/`).

### user_app_visibility

| Column  | Type    | Notes                                          |
|---------|---------|-------------------------------------------------|
| user_id | INTEGER | FK → users, part of PK                          |
| app_key | TEXT    | Internal ('leanfin', 'mindflow', etc.) or external app key, part of PK |
| visible | INTEGER | 1 = shown, 0 = hidden, default 1               |

Missing rows default to visible — existing users see no change.

### user_app_order

| Column   | Type    | Notes                                    |
|----------|---------|------------------------------------------|
| user_id  | INTEGER | FK → users, part of PK                   |
| app_key  | TEXT    | Internal or external app key, part of PK |
| position | INTEGER | 0 = first card                           |

Replaced wholesale on each save. Apps with no row follow the saved ones in
registry order, internal before external.

### user_settings

| Column   | Type    | Notes                                          |
|----------|---------|------------------------------------------------|
| user_id  | INTEGER | PK, FK → users, ON DELETE CASCADE              |
| language | TEXT    | 'en' or 'es', default 'en'                     |

### push_subscriptions

| Column     | Type    | Notes                          |
|------------|---------|--------------------------------|
| id         | INTEGER | PK, autoincrement              |
| user_id    | INTEGER | FK → users, ON DELETE CASCADE  |
| endpoint   | TEXT    | NOT NULL, UNIQUE               |
| p256dh     | TEXT    | NOT NULL                       |
| auth       | TEXT    | NOT NULL                       |
| created_at | TEXT    | ISO 8601                       |

### push_notifications

Log of every notification generated by the system, per user. Written by
`notify::send` before delivery is attempted, so alerts are recorded even if
VAPID is unconfigured or delivery fails. `notify::send` opens its own unscoped
connection for this: callers hold their app's scoped pool, which may not write
core tables.

| Column     | Type    | Notes                                          |
|------------|---------|------------------------------------------------|
| id         | INTEGER | PK, autoincrement                              |
| user_id    | INTEGER | FK → users, ON DELETE CASCADE; NULL for rows logged before 0.30.6 |
| title      | TEXT    | Notification title                             |
| body       | TEXT    | Notification body                              |
| created_at | TEXT    | ISO 8601                                       |

## Database Isolation

All apps share a single SQLite file but each app gets its own scoped
connection pool with an `sqlite3_set_authorizer` callback that enforces
table-level access control:

| Operation | Own tables (`<app>_*`) | Core tables (`users`, `sessions`, …) | Other apps' tables |
|-----------|------------------------|--------------------------------------|--------------------|
| Read      | ✅ Allowed              | ✅ Allowed (needed for FK checks)     | ❌ Denied           |
| Write     | ✅ Allowed              | ❌ Denied                             | ❌ Denied           |
| DDL       | ✅ Allowed              | ❌ Denied                             | ❌ Denied           |

The core pool (unrestricted) is used for auth middleware, admin CLI
commands, and migration runner. App handlers, command-bar dispatch, cron
tasks, seed, and background workers all use scoped pools.

`AppState` holds both the core pool (`pool`) and a map of per-app scoped
pools (`app_pools`). Each app's router is mounted with its own `AppState`
clone where `pool` is swapped with the scoped pool, so app handlers
transparently use the restricted connection without code changes.

## Voice Transcription Flow

```
User uploads audio (or records via browser mic)
  │
  ├─ Axum handler saves file to data/voice_uploads/<uuid>.<ext>
  ├─ INSERT voice_to_text_jobs row with status = 'pending'
  │
  └─ Background worker (polls every 5s)
      ├─ Claims oldest pending job (atomic UPDATE...RETURNING)
      ├─ ffmpeg converts to 16kHz mono WAV
      ├─ whisper-cli transcribes using configured model
      ├─ UPDATE voice_to_text_jobs with transcription text (or error)
      └─ Send Web Push notification (success or failure)
```

## FileClipboard Storage

FileClipboard is the only app that stores data outside SQLite.

```
User drops a file (browser XHR, multipart)
  │
  ├─ nginx streams the body through (client_max_body_size 5g,
  │    proxy_request_buffering off)
  │
  ├─ Handler streams chunks to <dir>/<user_id>/<uuid>.part
  │    ├─ per-file size limit, per-user quota, and free-space floor
  │    │    are checked as bytes arrive — Content-Length is not trusted
  │    └─ on any breach: abort, delete the .part, return a 4xx fragment
  │
  ├─ fsync → atomic rename to <dir>/<user_id>/<uuid>
  │
  └─ INSERT INTO file_clipboard_files (… expires_at = now + retention)
```

Why not blobs: a 5 GB file exceeds SQLite's `SQLITE_MAX_LENGTH` (~1 GB by
default, 2 GB absolute), the per-app authorizer denies `ATTACH` so a side
database is not an option either, and blobs that size would bloat every copy of
the shared `myapps.db`.

Because rows and bytes are separate, deletions can leave one without the other:
`registry::delete_user_app_data` is pure SQL, `delete-user` relies on
`ON DELETE CASCADE`, and a crashed upload leaves a `.part` file. Rather than
hooking every deletion path, `services::retention::sweep` reconciles the two —
it deletes expired files and removes any file on disk with no matching row
(`.part` files only after a 24-hour grace period, so uploads in flight are
safe). It runs from the daily cron job and every six hours in-process.

## Authentication Flow

### Username/Password (default)

1. User submits username + password to `POST /login`.
2. Server verifies password against Argon2 hash.
3. Server creates a session row and returns a `Set-Cookie: session=<token>; HttpOnly; Secure; SameSite=Lax`.
4. Subsequent requests include the cookie. Axum middleware validates the session.
5. `GET /logout` deletes the session row and clears the cookie.

### Reverse-Proxy SSO (optional)

When `AUTH_SSO_HEADER` is set (e.g. `Remote-User` for Authelia), the `require_auth`
middleware checks the trusted header before falling back to cookie auth. If the
header is present, the user is looked up by username (or auto-created with a
placeholder password hash that blocks password login). The login page redirects
to the app root when SSO is active. Both modes can coexist: SSO takes precedence
when the header is present, cookie auth is used otherwise.

## Enable Banking Integration

### Per-User Credentials

Enable Banking credentials are stored **per user** in `leanfin_user_settings`.
Each user configures their own Application ID and RSA private key via
`/leanfin/settings`. The private key PEM content is encrypted at rest using
AES-256-GCM with a server-side `ENCRYPTION_KEY` (32-byte hex env var). The
nonce (12 bytes) is prepended to the ciphertext for storage as a BLOB.

The redirect URI is derived from the global `BASE_URL` config (infrastructure-level).

### API Authentication

Enable Banking does **not** use OAuth client credentials. Instead, the app
signs its own JWTs using the user's private RSA key:

- **Header**: `{"typ":"JWT", "alg":"RS256", "kid":"<app_id>"}`
- **Claims**: `{"iss":"enablebanking.com", "aud":"api.enablebanking.com", "iat":..., "exp":...}`
- **Max TTL**: 24 hours (we use 1 hour)
- A fresh JWT is generated per API call

### Bank Linking Flow

1. User configures Enable Banking credentials at `/leanfin/settings`.
2. User navigates to `/leanfin/accounts/link` and submits country + bank name.
   (If credentials are missing, they are redirected to settings.)
3. `POST /leanfin/accounts/link` fetches the user's credentials, creates a
   CSRF state token in `pending_links`, then calls Enable Banking `POST /auth`.
4. User is redirected to Enable Banking → bank's SCA page.
5. User authenticates with their bank (2FA, biometrics, etc.).
6. Bank redirects back to `GET /leanfin/accounts/callback?code=...&state=...`.
7. Backend validates the CSRF state, fetches the user's credentials, calls
   `POST /sessions` to exchange the code for a session.
8. The session response includes a list of accounts (each with a `uid`). All
   accounts are stored in the `accounts` table with the `session_id` and
   `session_expires_at`.
9. User is redirected to `/leanfin/accounts`.

### Sync Job Flow (cron)

```
myapps cron
  │
  ├─ Group all active bank accounts by user_id
  │
  ├─ For each user:
  │   ├─ Fetch Enable Banking credentials from leanfin_user_settings
  │   ├─ If credentials missing → skip user with warning
  │   ├─ Sign a fresh JWT using the user's private key
  │   │
  │   └─ For each active bank account (account_type = 'bank', archived = 0):
  │       ├─ Check session_expires_at
  │       ├─ If expired:
  │       │   ├─ Send push notification
  │       │   └─ Skip
  │       ├─ If expiring within 7 days:
  │       │   └─ Send push warning
  │       ├─ GET /accounts/{uid}/balances → pick best type → UPDATE accounts
  │       ├─ Record balance snapshot → get snapshot_id
  │       ├─ GET /accounts/{uid}/transactions (last 5 days, paginated)
  │       ├─ Apply credit_debit_indicator: DBIT → negative, CRDT → positive
  │       ├─ INSERT OR IGNORE with snapshot_id (dedup by external_id + account_id)
  │       ├─ Reconciliation (ITAV only): b1 - b0 == SUM(txns where snapshot_id = b1)
  │       └─ Run auto-labeling rules on newly inserted transactions
  │
  └─ Log summary: "Synced 42 new transactions across 3 accounts"
```

## Indexa Capital Integration

LeanFin tracks investment accounts held at Indexa Capital (depositary:
Cecabank). PSD2 covers payment accounts, not securities/custody accounts, so
Enable Banking cannot see these — before this integration they could only be
tracked as manual accounts with hand-entered values.

### Per-User Token

Indexa uses a long-lived **personal API token**, generated by the user in
Indexa's private area (Ajustes → Aplicaciones) and sent as the `X-AUTH-TOKEN`
header. It is read-only (no trading) and covers every account the user holds or
co-holds. The token is stored per user in `leanfin_user_settings.indexa_token`,
encrypted at rest with AES-256-GCM using the same `ENCRYPTION_KEY` scheme as the
Enable Banking private key.

Unlike a PSD2 consent, the token does not expire. Indexa accounts therefore use
a far-future `session_expires_at` sentinel (`9999-12-31`) and never surface
re-authorization prompts.

### Endpoints Used

| Endpoint | Purpose |
|----------|---------|
| `GET /users/me` | List linkable accounts (link flow only) |
| `GET /accounts/{n}/performance` | The whole daily valuation history with the money moved each day — the only data call, at link time and in the daily sync |

### Personal Data

`GET /users/me` and `GET /accounts/{n}` embed the user's postal address, email
and national ID document numbers, despite Indexa's documentation stating the API
excludes personal data. Consequently:

- Neither response is written to `leanfin_api_payloads`.
- The routine sync never calls either endpoint.
- Response structs deserialize only the fields LeanFin needs; serde discards the
  rest.

`/performance` carries no personal data. It is payload-logged under
`provider = 'indexa'` only when the call or the parse fails: a daily success
would keep a whole valuation history per account per day in
`leanfin_api_payloads`. The import's own failures (a refused row, an empty
`portfolios`) happen after the text is gone, so its error names the day and the
row's values.

### Account Linking Flow

1. User saves an Indexa API token at `/leanfin/settings`.
2. User opens `/leanfin/accounts/indexa/link`. (Without a token they are
   redirected to settings.)
3. The app calls `GET /users/me` and renders the linkable accounts as
   `acct_{number}` checkboxes. Account numbers already linked are shown as such.
4. `POST /leanfin/accounts/indexa/link` re-fetches the account list and accepts
   only numbers the token actually owns, then inserts rows with
   `account_type = 'indexa'` and `account_uid = <account_number>`.
5. The full history is imported from `performance.portfolios[]`, which reaches
   back to account opening. PSD2 offers 90 days at best. This is the same
   import the daily sync runs (see below), so a failure here heals at the next run.

### Sync Job Flow (cron)

Indexa accounts sync independently of Enable Banking — a user with only Indexa
accounts needs no Enable Banking configuration at all.

```
myapps cron
  │
  ├─ (Enable Banking bank accounts — see above)
  │
  └─ For each user with account_type = 'indexa', archived = 0:
      ├─ Decrypt the user's Indexa token (skip user if absent)
      │
      └─ For each Indexa account:
          ├─ GET /accounts/{n}/performance   (whole series)
          └─ import_performance, in ONE transaction:
              ├─ create leanfin_investments (tracked_since = day before the
              │  earliest valuation; afterwards only ever earlier)
              ├─ upsert a balance snapshot (balance_type = 'INDEXA') per day
              ├─ replace the account's 'indexa' rows in
              │  leanfin_investment_flows (one per day and direction)
              └─ set balance_amount from the row with the greatest date
                 (the response is newest-first; weekends repeat Friday)
```

Reading the whole series and replacing rather than appending means a missed run
heals at the next one instead of leaving a stale value or a deposit behind as
fake gain. Any failure rolls the whole account back. `inflows` and `outflows`
are the day's amounts, not running totals. `tax_outflows` is **not** turned into
a flow: it appears with no withdrawal (tax taken inside the account when a fund
is sold, already part of the value), and whether `outflows` includes it on a
real taxed withdrawal has not been seen yet, so a withdrawal's tax is recorded
as 0 until one is checked by hand.

There is no reconciliation step: Indexa reports a valuation, not a running
balance with transactions to reconcile against.

### Balance Series

Indexa accounts have balance snapshots but no transactions, so
`get_balance_series` routes every non-bank account type through the
snapshot-with-gap-filling path. The bank path reconstructs balances by walking
transactions backwards from a snapshot and would yield nothing here.

## Invest tab

`services::invest` is a pure engine over plain slices (values, flows, dividends)
plus an async loader. For a window `(a, b]`: savings = change in (bank +
tracked-investment values); an account's gain = change in value − Σ flows;
earnings − costs = bank change + Σ flows + tax withheld (the residual). Flows are
money crossing an investment account's boundary and live in
`leanfin_investment_flows`; `leanfin_investments` is the opt-in and holds each
account's `tracked_since` baseline. The year ends at the *cut date* (the oldest
latest-snapshot date among non-archived bank, Indexa and tracked manual
accounts); the engine never filters on `archived`, so a closed year does not
change when an account is archived. To keep that honest, archiving a bank account
that holds money records a final balance through a confirmation (an upsert, not
delete-and-insert), and a tracked investment account holding a value cannot be
archived. Deposit rules (`leanfin_investment_rules`) only ever *suggest* a flow;
nothing is written until confirm. Dividends (`leanfin_investment_dividends`) are
typed on the Update value form of a tracked manual account and shown apart from
price change. Gains are pre-tax and unrealised. Design and decisions:
[ideas-07-leanfin-investments.md](ideas-07-leanfin-investments.md).

## Deployment

See [deployment.md](deployment.md) for detailed instructions.

Development machine and server are separate. The workflow is:

1. Develop and test locally (using a local SQLite DB).
2. Merging to `main` triggers the CD pipeline (`.github/workflows/cd.yml`),
   which auto-bumps the version, cross-compiles for aarch64, packages a release
   tarball (binary + static assets), creates a GitHub Release, then deploys to
   staging and production (with smoke tests).
3. Manual deploys from a dev machine: `make deploy-stage` / `make deploy-prod`
   runs the same cross-compile (`cross` + Docker + sccache) locally, packages
   the binary + `static/`, and ships it via `./deploy.sh <env> release-deploy`.
   `./deploy.sh <env> deploy` (rsync + build on the Odroid) remains as a
   fallback.

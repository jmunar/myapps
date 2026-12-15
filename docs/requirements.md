# MyApps — Requirements

## Overview

MyApps is a multi-app personal platform. After login, users see an app launcher
and can navigate into individual applications. All apps share authentication,
database, layout/styling, and configuration.

### LeanFin (first sub-application)

LeanFin is a personal expense management application that automatically fetches
bank transactions, allows the user to label and categorize them, and provides
visibility into spending patterns.

## Functional Requirements

### Platform

- Single login for all applications (shared user accounts and sessions).
- App launcher page after login showing available applications.
- **App visibility configuration** — users can toggle which apps appear on
  their launcher via an inline edit mode (gear icon). Hidden apps are stored
  per-user; defaults to all visible. Edit mode shows all apps with hidden
  ones dimmed/dashed.
- **App order** — in the same edit mode each card has a drag handle (touch,
  mouse, or arrow keys on the focused handle); the order is saved per user as
  soon as a card is dropped.
- **Deployable app subset** — the `DEPLOY_APPS` environment variable
  (comma-separated app keys) limits which apps are mounted, shown in the
  launcher, and have background workers started. When unset, all apps are
  available.
- Shared navigation with brand ("MyApps"), app-level nav, and logout.
- **Voice command bar** — when both a llama.cpp server (`LLAMA_SERVER_URL`) and
  whisper models are available, a floating mic button appears on every page.
  Users press and hold to record a voice command, release to transcribe and
  interpret. The audio is transcribed via whisper-cli, then the LLM parses the
  text into a structured action shown in a floating window for confirmation.
  Users can edit the transcription before the LLM processes it. Swiping left
  while recording discards the input. Per-app `ops.rs` modules provide shared
  action functions used by both the command bar and web handlers.
- **External app shortcuts** — the `EXTERNAL_APPS` environment variable adds
  shortcut tiles to the launcher for services running outside MyApps (e.g.
  Vaultwarden, Cockpit). Each entry specifies a key, name, description, icon,
  and URL. External tiles open in a new browser tab with a visual ↗ badge.
  Users can hide/show external app tiles through the existing edit mode.
- **Version footer** — the launcher page displays the build version and
  timestamp at the bottom, embedded at compile time.
- **Multilingual support (i18n)** — English and Spanish. Users select their
  language on the login page (toggle link) or from a dropdown on the launcher.
  Preference is stored per-user in the database and propagated through the auth
  middleware. Compile-time struct-based translations with zero runtime cost;
  adding a new string field forces both language files to be updated.

### Bank account integration (LeanFin)

- Connect multiple bank accounts via **Enable Banking** (PSD2 aggregator).
- Each bank connection requires manual user authorization (SCA) through the
  bank's login page. Consent validity depends on the bank (typically 90–180
  days).
- A daily cron job fetches new transactions from all linked accounts. Users can
  also trigger a sync manually from the web UI.
- When a bank consent expires (or is close to expiry), the system notifies the
  user so they can re-authorize.

### Investment account integration (LeanFin)

- Connect **Indexa Capital** accounts using a personal, read-only API token
  generated in Indexa's private area. The token grants access to every account
  the user holds or co-holds, and does not expire — unlike a PSD2 consent, an
  Indexa account never needs re-authorization.
- Indexa accounts hold their assets at a depositary (Cecabank) as securities
  accounts, which PSD2 does not cover — Enable Banking cannot see them. Before
  this, they could only be tracked as manual accounts with hand-entered values.
- A daily cron job imports the account's whole `/performance` series — daily
  valuations and the money deposited and withdrawn each day — in one
  transaction; the manual sync button triggers the same import. Reading the
  whole series means a missed run heals at the next one.
- Linking an account runs the same import, so its entire valuation history,
  back to the account's opening date, populates the balance chart immediately
  and the account is tracked on the Invest tab from its first valuation.
- The accounts page gains an "Indexa Capital" section alongside "Bank Accounts"
  and "Manual Accounts". Indexa accounts appear in the balance evolution chart
  and the "All accounts" aggregate like any other account.
- Indexa's `/users/me` and `/accounts/{n}` responses contain personal data
  (postal address, email, national ID). LeanFin never logs those payloads and
  the routine sync never requests them.

### Transaction management (LeanFin)

- Transactions are stored locally and deduplicated by their external ID
  (provided by Enable Banking) scoped to the account. Amounts are signed using
  the `credit_debit_indicator` from the API (DBIT = negative, CRDT = positive).
- Each transaction records at minimum: date, amount, currency, description,
  counterparty name, and balance after transaction.
- The system never modifies or deletes upstream bank data; it is append-only.
- The transaction list can be filtered by free text (searches description and
  counterparty), by bank account, by label, by date range, and by allocation
  status (showing only transactions that are not fully allocated). All filters
  are reactive and update results as the user types or changes a selection.

### Labeling and allocations (LeanFin)

- Users can create labels (e.g. "Groceries", "Rent", "Salary"). Every label
  belongs to exactly one **group**, and takes its colour from that group —
  labels have no colour of their own.
- Groups are created empty and labels moved into them. New labels start in the
  default group ("No group"), which is the only one that cannot be deleted;
  deleting any other group returns its labels to it. A group's colour is derived
  from its id, so it is fixed when the group is created and is never picked by
  the user.
- Transactions are categorized via **allocations**: each allocation assigns a
  portion of the transaction amount to a label.
- A transaction can have one allocation (simple labeling) or multiple
  (splitting, e.g. a grocery receipt that includes dining items).
- The sum of allocation amounts should equal the transaction's absolute amount.
- Allocations can be created/removed through an inline editor in the
  transaction list.
- Users can define auto-labeling rules (pattern matching on description or
  counterparty). A rule never allocates on its own: it **suggests** its label
  for the full amount of any unallocated transaction it matches, shown as a
  pending badge in the transaction list and pre-filled in the allocation
  editor. The suggestion is written only when the user presses "Done" on that
  transaction, so a sync never reconciles transactions unattended.
- Rules can also be created directly from the allocation editor in the
  transaction list. The pattern is pre-filled from the transaction's
  counterparty or description. On creation it starts suggesting on every
  matching unallocated transaction, each still awaiting its own "Done".
- Manual allocations take precedence over auto-assigned ones.

### Notifications

- The system notifies the user when a bank consent is expired or about to
  expire (e.g. 7 days before).
- Notification channel: Web Push (standard browser push notifications via the
  Push API with VAPID authentication). Works on Android, iOS 16.4+, and desktop
  browsers. Users grant permission from the app launcher page.

### User interface

- Web application (responsive, mobile-friendly).
- Swipe between tabs — on a phone, a horizontal swipe across an area with no
  widget of its own moves to the neighbouring nav tab. Swipes that start on a
  control, a chart or anything that scrolls sideways are left alone.
  The page follows the finger: a half-swipe shows where it would land, names
  the tab it is heading for and springs back when released, and only a drag
  past a threshold (or a flick) commits. The page being left slides out and
  the one arriving slides in from the opposite edge. Under
  `prefers-reduced-motion` the swipe still changes tab, without the movement.
- Progressive Web App (PWA) — installable on mobile and desktop via web app
  manifest, service worker for offline static asset caching and network-first
  HTML page loading.
- Future: Android app (wrap the web app or build native).

## Non-Functional Requirements

### Resource efficiency

- The server is a Raspberry Pi (or equivalent) with very limited RAM and CPU.
- The backend must idle at under 10 MB RSS.
- SQLite is used as the database to avoid a separate DB process.
- **Large files stream, never buffer** — FileClipboard writes uploads to disk
  and reads downloads back in fixed-size chunks, so memory use is independent
  of file size: a multi-gigabyte transfer moves RSS by a couple of MB. File
  contents are held on the filesystem rather than in SQLite, which also keeps
  the shared database small enough to copy.

### Security

- The server is exposed to the internet behind nginx + certbot (HTTPS).
- User authentication via username/password with Argon2 hashing and
  session cookies.
- **Invite-link user onboarding** — admins generate a single-use,
  time-limited (48h) invite link via the CLI (`myapps invite`). New users
  open the link, choose their own username and password, and are
  automatically logged in. The admin never sees the user's password.
- **Auto-seed on registration** — when `SEED=true`, new users who register
  via invite automatically get demo data seeded for all deployed apps.
- **User deletion** — `delete-user --username <name>` deletes a user and all
  their data (CASCADE). `delete-user-app-data --username <name>` removes only
  app data while keeping the user account; an optional `--app <key>` flag
  targets a single app.
- **Inactive user cleanup** — `cleanup-users --days N` deletes users whose
  last activity was more than N days ago. Activity is tracked via
  `last_active_at` (updated hourly by auth middleware). Used in staging to
  keep the environment clean.
- **Per-app database isolation** — each app's connection pool has a SQLite
  authorizer that restricts writes to its own prefixed tables and denies reads
  on other apps' tables. Core tables are readable (for FK constraint checks)
  but not writable from app pools. This prevents bugs or malicious queries in
  one app from affecting another's data.
- Enable Banking API uses self-signed JWTs (RS256) for authentication. Private
  keys are stored per-user in the database, encrypted at rest with AES-256-GCM
  using a server-side encryption key.
- Indexa Capital API tokens are stored per-user with the same AES-256-GCM
  encryption. They are never rendered back to the browser, never logged, and
  never written to the API payload log.
- **Output escaping** — user-controlled strings (account names, label names) and
  provider-supplied text (transaction descriptions, counterparty names) are
  HTML-escaped before interpolation into server-rendered templates, via the
  shared `myapps_core::components::html_escape`. It escapes both quote
  characters, so it is safe in element bodies and in quoted attributes. Data
  reaching a `<script>` body goes through `json_for_script` instead, which
  escapes the markup characters so a value containing `</script>` cannot close
  the element early.
- **User-uploaded file downloads are inert** — FileClipboard serves stored
  files with `Content-Disposition: attachment`, `X-Content-Type-Options:
  nosniff`, and a neutral `application/octet-stream` type, never the
  client-supplied one. The bytes are arbitrary and served from the same origin
  as the session cookie, so an HTML or SVG file rendered inline would be stored
  XSS against the whole platform. Files are stored under generated UUID names;
  the uploader's filename is display-only and never used as a path.
- **App stylesheets carry no bare element selectors** — every app's CSS is
  concatenated into a single `/static/apps.css` served on every page, so an
  unscoped rule in one app restyles the others. Shared patterns live in
  `core.css` as opt-in utilities (e.g. `.table-cards`).
- No secrets are committed to the repository.

### CI/CD

- GitHub Actions enforces formatting (rustfmt), linting (clippy with
  warnings-as-errors, across all targets so test code is linted too), tests,
  and `scripts/test_osw.py` (the `osw` scripts are Python, which no Rust tool
  parses) on every push and pull request.
- Merging to `main` triggers automatic deployment: the CD pipeline auto-bumps
  the version, cross-compiles for aarch64, creates a GitHub Release with the
  binary, then deploys to staging and production (with smoke tests). Deploys
  use a dedicated SSH user with scoped sudo.
- A scheduled security audit (`cargo audit`) runs weekly and on Cargo.toml/lock
  changes.
- Dependabot opens weekly PRs for Cargo dependency updates and GitHub Actions
  version bumps.
- A Makefile provides local shortcuts that mirror CI checks (`make check`) and
  GitHub environment setup (`make gh-env`).

### Development environment

- Agent sessions can run in an OpenShell sandbox with its own checkout,
  toolchain and scoped capabilities, no host home directory, and no open
  network: `osw up <branch>` creates or resumes one per branch. OpenCode
  (OpenRouter) and Claude Code (Claude subscription) are both installed and
  preconfigured, with their credentials held by OpenShell providers outside
  the sandbox. See [openshell.md](openshell.md).

### Deployment

- Development happens on a separate machine (not the server).
- Release binaries are cross-compiled for aarch64 (in GitHub Actions on
  merge to `main`, or locally via `make deploy-stage` / `make deploy-prod`
  using `cross` + Docker + `sccache`) and deployed directly to the server.
  Manual deploys can still build natively on the Odroid via
  `deploy.sh deploy` as a fallback.
- The application runs as a systemd service on the server.
- The cron job is a system crontab entry that invokes the same binary with the
  `cron` subcommand, which runs each deployed app's scheduled tasks.

### Reliability

- The daily sync job is idempotent: re-fetching overlapping date ranges
  produces no duplicates.
- If the sync job fails (network error, token expired), it logs the error and
  continues with the next account.
- SQLite WAL mode is enabled for safe concurrent reads during sync.
- Database backups and rollback are manual. Migrations apply automatically on
  every service start, with no backup step, and `release-deploy` keeps no copy
  of the previous binary. See
  [deployment.md](deployment.md#backups-and-rollback) for the procedures.

## Roadmap

### Implemented

- **Label rule management UI** — create/edit/delete auto-labeling rules from
  the web interface, including inline rule creation from the transaction
  allocation editor with immediate application to unallocated transactions.
- **Transaction filtering** — filter the transaction list by free text search,
  account, or allocation status (not fully allocated). Filters are reactive
  and trigger on every change via HTMX.
- **Account management** — re-authorize expired bank sessions and delete
  accounts from the UI.
- **Integration test infrastructure** — HTTP-level tests using axum-test with
  in-memory SQLite, covering all apps: auth flows, launcher, settings, invite
  registration, and per-app route/CRUD testing for LeanFin, MindFlow,
  VoiceToText, and FormInput. An OpenCode subagent automates test
  generation for new features. The `/finish-development` command includes a
  frontend test generation step.
- **Account balances** — fetch and display account balances from Enable Banking
  during sync. Balances are shown on the accounts page and as a running balance
  column in the transaction list.
- **Manual sync button** — a sync button on the Transactions and Accounts pages
  that triggers an on-demand sync of the user's linked bank accounts. Shows
  real-time status feedback: spinning icon during sync, success/error pill badge
  on completion. The transaction list auto-refreshes after sync.
- **Balance evolution tracking** — a dedicated Balance page shows an interactive
  Chart.js line chart with the shared time-window selector (see below) and an
  account dropdown including an "All accounts" aggregated view. The dropdown
  lists each account by name only — no IBAN — so two accounts at the same bank
  are told apart by renaming one. Each sync
  fetches balances first, records a snapshot, then fetches transactions and
  links them to that snapshot via `snapshot_id`. Bank account balances between
  snapshots are interpolated using only the transactions linked to the next
  snapshot, ensuring exact attribution. Clicking a data point on the chart
  shows the transactions for that date below. Manual accounts use stored
  reported values with gap-filling. Balance snapshots store the bank's balance
  type (ITAV, CLAV, XPCD, ITBD, CLBD) with appropriate timestamps: intraday
  types use the sync time, closing types use end-of-day. Reconciliation checks
  use snapshot-linked transactions (`b1 - b0 == SUM(txns where snapshot_id =
  b1)`), running only for ITAV snapshots and alerting via push notification if discrepancies
  exceed 0.01.
- **Manual accounts** — users can create manually tracked accounts for assets not
  accessible through Open Banking (investments, real estate, vehicles, loans,
  crypto). Manual accounts support CRUD operations (create, edit metadata, update
  value with date, delete). Values are recorded as daily balance entries with
  carry-forward gap filling for sparse updates. The last entry before the
  selected period is carried into it, so an account with no recent updates
  still shows its balance and counts towards the aggregated total. The accounts
  page is split into
  "Bank Accounts", "Indexa Capital" and "Manual Accounts" sections. Balance evolution charts and
  the "All accounts" aggregated view include manual accounts seamlessly. The
  Enable Banking sync process filters to bank accounts only, skipping manual
  accounts (Indexa accounts sync through their own provider). Users can
  bulk-import historical balance data from CSV files (two-column format:
  date + value) with all-or-nothing validation and idempotent upserts.
- **Invest tab** — a LeanFin tab that answers "where did this year's savings
  come from?" for one calendar year in month buckets: savings (the change in
  bank and tracked-investment balances) split into earnings − costs, investment
  gain, dividends (where recorded) and tax withheld on withdrawals, with a
  per-account table (value, invested, gain, Modified Dietz return, gain since
  tracking began) and an invested-vs-value chart. It needs one input LeanFin
  cannot see otherwise, the money moved between the bank and each investment
  account, typed as an optional number on the Update value form or on the Money
  moved card (Indexa's is imported). The split starts where nothing is hidden,
  the year ends at the slowest account's last entry, and gains are shown
  pre-tax and unrealised. Bank transfers matching a user rule are suggested as
  deposits and written only on confirm. Archiving a bank account that still
  holds money records a final balance, and a tracked investment account with a
  value cannot be archived, so closed years never change.
- **Spending breakdown** — a dedicated Breakdown page (formerly Expenses;
  `/leanfin/expenses` still redirects) where the user picks exactly one label
  group. It shows a Chart.js time series of that group's total per interval
  (daily, weekly or monthly, using canonical end dates) with a dashed
  horizontal line at the average per period, and, below it, a horizontal bar
  per label in the group, sorted by magnitude. Money keeps its statement sign
  throughout: spending is negative, income positive. Over the whole window the
  bars show the per-period average rather than the total; selecting a single
  bucket switches them to that bucket's totals. One JSON payload drives both
  charts, so selecting a time bucket re-cuts the bar chart to that range
  without another request; clicking a bar lists the transactions behind it.
  The transaction list reuses the same endpoint as the Transactions page with
  label_ids and date range filters.

- **Time window selector** — the Balance and Breakdown tabs share one control:
  a single box showing the current window (30d / 10w / 6m / 12m), stepped by
  swiping up for a longer window and down for a shorter one (also arrow keys,
  the scroll wheel, and the two chevrons), plus a `+` button that includes the
  period currently in progress. A window is a whole number of *complete*
  calendar periods, so every bucket is comparable: on 4 Sep 2026 a 12m window
  runs from 1 Sep 2025 to 31 Aug 2026, with September 2026 as the extra bucket
  the `+` adds. Each bucket carries a weight — 1 for a closed period, the
  fraction elapsed for the running one — which is what the per-period averages
  divide by, so a three-day-old month cannot drag an average down.

- **Account naming** — every account (bank, Indexa or manual) can be renamed in
  place from the accounts list: the pencil beside the name swaps it for an
  input, and saving swaps it back. The name is stored in `account_name` and
  falls back to the bank's own when cleared; provider syncs never overwrite it.
  This is how two accounts at the same bank are told apart, so the pickers show
  the name rather than an IBAN.
- **Account coloring** — each account (bank or manual) can be assigned a custom
  color via an inline color picker on the accounts page. The color appears as a
  left-side stripe on account cards and as a left border on transaction rows,
  providing quick visual identification of which account a transaction belongs
  to. Allocation status (unallocated/misallocated) is shown via background
  color on the transaction row rather than the left border.
- **Account archiving** — accounts (bank or manual) can be archived to make them
  read-only. Archived bank accounts are skipped during sync; archived manual
  accounts cannot be edited or have their value updated. Archiving is blocked
  when the account has unallocated transactions. Archived accounts are hidden
  from the accounts list by default (a "Show archived" toggle reveals them) and
  excluded from the balance evolution page — both from the individual account
  dropdown and from the aggregated "All accounts" total. Transactions
  from archived accounts remain visible in the transaction list.
- **Pagination** — the transaction list paginates with 50 transactions per page.
  Prev/Next controls appear below the table with a "from–to of total" counter.
  Filters reset to page 1 automatically. Pagination buttons use HTMX with
  `hx-vals` to pass the page number while preserving all active filters via
  `hx-include`.

- **API payload logging** — all Enable Banking API calls (auth, session creation,
  transaction fetches, balance fetches) persist the full request/response bodies,
  HTTP status codes, and round-trip durations to an `api_payloads` table. This
  provides an audit trail for debugging sync issues, reconciliation mismatches,
  and provider behavior changes. Payloads are linked to the relevant account when
  available; pre-account calls (auth, sessions) store a NULL account_id.
- **Transaction details viewer** — a "More details" button in the allocation
  editor loads the raw Enable Banking API payload for a transaction. The payload
  is located by matching the transaction's external ID against stored API
  responses, with null fields stripped. The JSON is rendered using a reusable
  collapsible tree component (`myapps_core::components`) that uses
  `<details>`/`<summary>` elements for expand/collapse without JavaScript.
  Seed data includes matching API payloads for demo users.
- **Per-user Enable Banking credentials** — each user configures their own
  Enable Banking Application ID and RSA private key via a settings page
  (`/leanfin/settings`). Private keys are uploaded as PEM files, validated
  server-side, and stored encrypted (AES-256-GCM) in the database. The
  encryption key is a server-side env var (`ENCRYPTION_KEY`). The "Link bank
  account" button on the accounts page conditionally shows "Configure Enable
  Banking" if the user has not yet set up credentials. The sync job groups
  accounts by user and skips users without configured credentials.

### MindFlow (second sub-application)

MindFlow is a personal thought capture and mind map application. Users jot
thoughts throughout the day, categorize them into topics, and visualize the
connections on an interactive mind map.

#### Implemented

- **Categories CRUD** — predefined categories with name, color, and optional icon.
  Categories can be created, edited, archived, and deleted (if no thoughts
  reference them).
- **Thought capture** — quick inline capture from the mind map page with optional
  category picker. Uncategorized thoughts land in the Inbox.
- **Mind map visualization** — D3.js force-directed graph showing categories as
  large colored nodes and thoughts as smaller linked nodes. Supports zoom, drag,
  and click-to-navigate to thought details.
- **Thought detail** — full view of a thought with category badge, recategorize
  dropdown, archive toggle, inline comment thread (HTMX), action creation, and
  nested sub-thoughts displayed as a recursive tree.
- **Inbox** — list of uncategorized thoughts with bulk recategorize via checkboxes
  and category dropdown.
- **Actions** — to-do items linked to thoughts, with priority (low/medium/high),
  optional due date, toggle done/pending, and delete. Actions page shows all
  actions sorted by status and priority.
- **Seed data** — `cargo run -- seed --user <name>` populates demo categories,
  thoughts, comments, and actions for a given user.

#### Not yet implemented
- **Sub-categories** — hierarchical nesting within categories.
- **Alerts** — overdue actions, stale thoughts.
- **Date range filtering** on the mind map.
- **Web Push integration** for push notifications.
- **Local LLM integration** — MindFlow-specific: async auto-categorization,
  action extraction, connection finding.

### FormInput (fourth sub-application)

FormInput is a mobile-oriented app for capturing structured data with custom
forms. The user picks a form type (and optionally a row set, depending on the
form type's mode), then fills in a spreadsheet-like grid that saves data as CSV.

#### Implemented

- **Row set management** — create and delete row sets. A row set has a label
  (e.g. "1-A") and a list of row identifiers pasted from the clipboard (one
  per line, empty lines stripped).
- **Form type management** — create, edit, and delete form types. Each form type
  defines a set of columns with name and type (text, number, yes/no boolean, or
  link). Text columns can additionally be flagged as **multi-line**, which
  renders the cell on its own row beneath the main row both in the view and
  the entry grid. A form type also has a `fixed_rows` flag: when on, every
  input picks a row set and gets one row per item; when off, the user adds
  rows freely.
- **Link column type** — link cells open a small modal for URL + optional
  display text (default "link"/"enlace"). The view renders an anchor; storage
  is a single CSV cell formatted as `url|text`.
- **Input grid** — select a form type (and a row set when the form type is
  fixed-row), name the input, then fill a table. In fixed-row mode the row
  identifiers form a frozen left column; in dynamic mode the user adds and
  removes rows freely. On submit, the grid is serialized as CSV and stored in
  the database.
- **CSV upload** — alternatively, the new-input page exposes an "Upload CSV"
  tab that creates an input from a CSV file (multipart upload). Column count
  must match the form type; an optional header row matching the column names
  is detected and dropped. For fixed-row form types the CSV's first column is
  the row-set key and must match the row-set entries in order.
- **Input editing in place** — the view page reuses the input grid layout.
  Double-click any data cell to edit it; one cell save is persisted via AJAX
  (`POST /forms/inputs/{id}/cell`). The row identifier in fixed-row mode stays
  read-only.
- **Adding and deleting rows on a saved input** — dynamic inputs get a delete
  button per row, hidden until the row is hovered (always visible on touch
  devices), and a "+ Add row" strip in the table footer. Both persist via AJAX
  (`POST /forms/inputs/{id}/rows` and `/rows/delete`); the add endpoint returns
  the new row's markup rendered by the same code path as the full page.
  Deleting only prompts for confirmation when the row holds data. Rows of a
  fixed-row input are owned by its row set, so the controls are not rendered
  and both endpoints reject those inputs — rows there are changed by editing
  the row set. Because cells address rows by CSV line index, a delete
  renumbers the remaining rows client-side so later cell saves still land on
  the right record, including while a sort is active.
- **Moving rows on a saved input** — dynamic inputs get a drag handle in a
  leading column, frozen left so it stays reachable while the grid scrolls
  sideways on a phone. Dragging it with a finger or the mouse (or arrow keys on
  the focused handle) moves the row, and the new position is stored in the
  CSV (`POST /forms/inputs/{id}/rows/move`), so it survives a reload. Moving is
  disabled while a sort or search is active, since the visible order is not the
  stored one then. Fixed-row inputs keep their row set's order and get no
  handles.
- **Sort and global search on the view** — every column header carries
  small sort buttons (A→Z, Z→A); sort is exclusive across columns. Numeric
  columns sort by parsed value with empty cells last. A single search input
  above the table filters rows by matching the term against every cell's
  text (including multi-line cells); main rows and their multi-line follow-up
  rows are shown/hidden together. Sorting and search are presentation-only —
  saves still hit the underlying CSV row regardless of the visible order.
- **Input list and detail** — all inputs are listed with row set, form type,
  row count, and date. Each input can be viewed (and edited cell by cell) or
  deleted.
- **Seed data** — `cargo run -- seed --user <name>` populates row sets, form
  types (mix of fixed and dynamic), and sample inputs with realistic data
  for a given user.

#### Not yet implemented
- **CSV export** — download an input as a CSV file.
- **Bulk operations** — delete multiple inputs at once.

### VoiceToText (third sub-application)

VoiceToText is an audio transcription application that converts speech to text
using whisper.cpp running locally on the Odroid N2. Transcription is async —
users upload audio and are notified when the result is ready.

#### Implemented

- **Audio upload** — multipart file upload accepting common audio formats
  (wav, mp3, ogg, webm, m4a, flac). Files stored in `data/voice_uploads/`.
- **Browser recording** — in-browser microphone capture via the MediaRecorder
  API. Records as webm and uploads directly.
- **Dynamic model selection** — available models are discovered at runtime by
  scanning `WHISPER_MODELS_DIR` for `ggml-*.bin` files. Admin controls which
  models appear by downloading/removing model files. Supports quantized variants
  (e.g. base-q5_1, tiny-q5_1).
- **Background transcription worker** — a tokio task polls for pending jobs
  every 5 seconds, processes one at a time. Converts audio to 16kHz mono WAV
  via ffmpeg, then runs whisper-cli as a subprocess.
- **Job tracking** — each transcription is a job with status
  (pending/processing/done/failed), timing, and error messages. The job list
  auto-polls via HTMX when active jobs exist.
- **Web Push notifications** — browser push notification sent on job completion
  or failure.
- **Job detail page** — view transcription text, processing time, and metadata.
  Includes a re-transcribe form to submit the same audio with a different model
  for comparison.
- **Job deletion** — delete any job (any status) from the jobs list, removing
  the audio file from disk.

- **Integration tests** — frontend tests for dashboard, job detail, new form,
  delete, and list partial endpoints using axum-test.

#### Not yet implemented
- **Language selection** — currently auto-detected; allow explicit language choice.
- **Max duration enforcement** — limit upload size/duration to bound processing time.
- **Seed data** — demo jobs for development.

### Notes (fifth sub-application)

Notes is a markdown-based note-taking application with a live WYSIWYG editor
and voice dictation support.

#### Implemented

- **WYSIWYG Markdown editor** — Tiptap editor (StarterKit + Link + TaskList +
  TaskItem + Collaboration + tiptap-markdown) mounted into `#notes-editor`.
  Typed/pasted markdown is parsed on input and round-trips back to markdown
  on read, with a small set of cosmetic transformations (blank lines around
  block elements, normalized bullet markers, task items serialized as `[x]` /
  `[ ]` without the leading `-`). The legacy `- [x]` / `- [ ]` form is still
  accepted on parse for backwards compatibility.
- **Task checkboxes** — Markdown task items render as real `<input
  type="checkbox">` elements. Checking/unchecking persists immediately.
  Toggling a box moves the caret into that item first, so the editor
  refocus that applies the toggle doesn't scroll the view back to the
  previous caret position further up or down a long list.
- **Local-first sync (Yjs CRDT)** — body content lives in a Yjs document. Per
  note, a `Y.Doc` is persisted client-side to IndexedDB and shipped between
  peers through a per-note WebSocket relay (`/notes/{uuid}/ws`). Offline
  edits queue locally and converge with the server on reconnect; multiple
  devices editing the same note simultaneously merge without conflicts.
- **Update-log compaction** — the server's append-only
  `notes_note_updates` table is snapshotted into a single row when a room has
  zero subscribers and has been idle for ≥60s, so storage doesn't grow
  monotonically with edits.
- **Offline editor shell (PWA)** — service worker caches the editor HTML, the
  vendored Yjs + Tiptap bundle (~600 KB), and the bootstrap so previously
  visited notes open offline; the cache keys versioned-URLs and rotates on
  every `STATIC_VERSION` bump.
- **Note CRUD** — create, edit, and delete notes. Both title and body live
  in the CRDT and sync over the WebSocket; there is no `Save` button. The
  title input is bound two-way to a `Y.Text('title')` field with caret +
  IME handling, and pressing Enter focuses the editor body. Untitled notes
  show a placeholder.
- **Pin notes** — pin important notes so they appear at the top of the list.
  Pin state is server-side (not in the CRDT) and toggled via a dedicated
  form POST.
- **Voice dictation** — when whisper.cpp is configured, a dictate button
  records audio, transcribes it server-side, and `editor.commands
  .insertContent` inserts the text at the cursor; the CRDT propagates the
  edit to other peers.
- **Note list** — grid of note cards showing title, preview text, date, and
  pinned badge. Pinned notes sort first, then by last updated.
- **List-view denorm kept fresh** — the bootstrap POSTs the current title
  and rendered markdown back to `/notes/{id}/denorm` on a 3 s debounce
  after typing, on `pagehide`, and on `visibilitychange` (sendBeacon,
  best-effort). The endpoint updates `notes_notes.title`/`body` +
  `updated_at`, scoped to the owner.
- **Seed data** — `cargo run -- seed --user <name>` is currently a no-op
  for Notes (clears existing notes, inserts none). Producing realistic
  seed bodies requires a Rust-side Markdown→ProseMirror→Yjs serializer
  that doesn't exist yet (see backlog).
- **Integration tests** — 41 tests covering auth, CRUD, pin toggle, empty
  state, the WebSocket sync handshake, two-client convergence on body and
  title, idle-eviction compaction, and corrupted-update-row tolerance.

#### Not yet implemented
- **Note sharing** — share notes with other users of the app.
- **Full-text search** — search notes by content.
- **Folders/tags** — organize notes into categories.
- **Markdown→ProseMirror→Yjs serializer (Rust)** — needed to seed realistic
  demo bodies as CRDT update blobs (vs. plain `notes_notes.body` columns
  that the Tiptap editor would render as empty). Same blocker would
  unlock migrating any future pre-CRDT note bodies into the CRDT.

### FileClipboard (sixth sub-application)

FileClipboard is a cross-device file drop: leave a file on one device, pick it
up on another signed in to the same MyApps instance. Files are scoped to the
uploading user and deleted automatically after a configurable period.

#### Implemented

- **Drag-and-drop upload** — drop files onto the page or pick them with a file
  input. Uploads run one at a time through `XMLHttpRequest` with a per-file
  progress bar; htmx and `fetch()` both lack upload progress, and a
  multi-gigabyte upload with no feedback is indistinguishable from a hang.
- **Streaming storage** — bytes go straight from the multipart field to
  `<FILE_CLIPBOARD_DIR>/<user_id>/<uuid>.part` in fixed-size chunks, are
  fsynced, then atomically renamed, so a metadata row never points at an
  incomplete file. Contents are never stored in SQLite: the sizes involved
  exceed SQLite's ~1 GB blob ceiling, and the per-app authorizer denies
  `ATTACH`, so a side database is not an option either.
- **Limits enforced mid-stream** — per-file size, per-user quota and a
  free-space floor are checked as the bytes arrive rather than up front, since
  `Content-Length` is client-supplied. A breach aborts the upload, deletes the
  partial file and returns a 4xx fragment. axum's 2 MB default body limit is
  disabled on the upload route only.
- **File list** — name, size, upload date and expiry, with per-user storage
  usage against the quota. Expired rows are filtered out of the listing so it
  stays truthful even if the sweep has not run yet.
- **Resumable downloads** — served via `ServeFile`, so byte-range requests
  work and a dropped multi-gigabyte download resumes instead of restarting.
- **Configurable deletion period** — default 7 days
  (`FILE_CLIPBOARD_RETENTION_DAYS`), settable per user between 1 and 365 days.
  Changing it re-stamps existing files, so the expiry column always reflects
  the period in force. Expiry is stored per file rather than derived, leaving
  room for per-file overrides later.
- **Self-healing cleanup** — `services::retention` reconciles disk against the
  table: it deletes expired files and reclaims bytes with no metadata row.
  Rows disappear without files being touched in several places
  (`delete_user_app_data` is pure SQL, `delete-user` relies on
  `ON DELETE CASCADE`, a crashed upload leaves a `.part`), and scanning
  catches all of them without a hook in every deletion path. `.part` files are
  left alone for 24h so uploads in flight are safe. The sweep runs from the
  daily cron job and every six hours in-process, because the cron job is
  optional per environment and a full disk stalls every other app's database.
- **Deployment plumbing** — nginx needs `client_max_body_size` and
  `proxy_request_buffering off`; the systemd unit needs the storage directory
  in `ReadWritePaths`, since `ProtectSystem=strict` otherwise fails writes with
  EROFS whatever the ownership. `deploy.sh` writes the unit on every deploy
  (not only on `setup`), reading the path from the server's own `.env`. The
  server probes the directory at startup and logs the fix if it cannot write.
- **Integration tests** — 26 tests covering auth, upload and on-disk storage,
  size/quota rejection with partial-file cleanup, filename escaping and path
  traversal, download headers and range requests, cross-user access, deletion
  of both row and bytes, retention stamping and bounds, and the sweep's
  expiry/orphan/in-flight behaviour.

#### Not yet implemented

- **Sharing with other users** — files are private to the uploader; there is no
  share link or instance-wide drop.
- **Resumable uploads** — a dropped upload restarts from zero. Chunked upload
  (client-side slicing with server-side append) would fix it.
- **Deduplication** — identical files uploaded twice are stored twice.
- **Previews** — no thumbnails or in-browser preview for images and PDFs.
- **Command bar actions** — the app exposes no natural-language actions yet;
  `ops::commands()` is an empty list and `dispatch()` always errors.
- **Quota under concurrent uploads** — the remaining quota is read once when a
  request starts, so two uploads racing from the same user can each pass the
  check and jointly exceed it. Bounded by the per-file limit and harmless on a
  single-user instance; a transactional reservation would close it.

### Challenges (seventh sub-application)

Challenges is graded practice for undergraduate maths and physics, plus a
rapid-fire data-science deck: it draws one problem at a time near the user's
level, shows the worked solution on request, and records whether the user got
it right. Design notes and dataset research:
[ideas-03-graded-math-physics.md](ideas-03-graded-math-physics.md) and
[ideas-04-data-science-challenges.md](ideas-04-data-science-challenges.md).

#### Implemented

- **Three datasets** — UGPhysics (13 subjects, its `level` mapped to three
  tiers: knowledge recall, laws application, derivation/practical), Hendrycks
  MATH (7 subjects, levels 1–5), and a hand-written data-science deck (162
  items in 4 tracks: ML fundamentals, metrics, statistics, LLMs; levels
  recall, apply, judge). Problems with no level are dropped during
  preparation.
- **Data-science deck** — kept in the repository as JSONL
  (`crates/myapps-challenges-prep/datasets/`), checked item by item against
  the deck's rules when it is prepared. Each item has a one-line answer, shown
  as the first line of the solution with two to four explanatory bullets
  under it, and cites its own source, which the page links under the problem
  (bundle format 4). The 122-item starter deck was extended on 25 October 2026
  with 40 difficulty-3 items across the same four tracks; a test rejects
  duplicate questions.
- **Diagrams** — Hendrycks MATH's Asymptote (`[asy]`) figures are rendered to
  SVG during preparation, in a sandbox, and shipped in the bundle by the hash
  of their source; the page shows them as images (a placeholder where a
  solution's did not render). Problems whose own figure fails to render are
  dropped.
- **Prepared offline, loaded on the server** — `myapps-challenges-prep bundle <key>`
  runs on a workstation, reads the dataset from the Hugging Face
  datasets-server and writes a bundle: one SQLite file per dataset, with a
  versioned format. `myapps import --app challenges --dataset <file>` (or
  `./deploy.sh <env> import-dataset <file>`) loads it in one transaction after
  validating every row; the server never fetches or computes anything. A bundle
  is the whole dataset: problems are upserted on their key, so ids and the
  attempt history survive a reload, and problems it no longer has are retired
  (never drawn, never deleted) until a later bundle brings them back.
- **Problem selection** — a uniformly random subject, then a difficulty drawn
  around the user's level in that subject (L-1/L/L+1 weighted 15/60/25),
  preferring unseen problems, falling back to the nearest levels, then
  repeating the one seen longest ago. Skip draws again without the current one.
- **Per-subject staircase** — 2 right in a row moves up, 1 wrong moves down
  (converges near 71% correct), with a fast start that moves up on every right
  answer until the first wrong one. Cold start at the easiest level.
- **Self-marking** — the answer and worked solution sit behind a reveal, under
  which the user marks right or wrong; a double submit within 10 s is ignored.
- **Stats** — problems and accuracy per dataset on the picker; per subject
  (current level, correct/attempts, accuracy) and per level on the stats page,
  over practice answers only; due, waiting and cleared mistakes per dataset.
- **Review mistakes** — a Review tab replays problems you got wrong, per
  dataset, oldest first, once a cooling-off you choose (now, 1, 3 or 7 days)
  has passed since their last attempt. Two right answers in a row, each after
  its own wait, clear a mistake; a wrong one resets the count, and right
  answers in practice count too. Replays never move the level, the graded
  draw's ability or the practice stats. Nothing about mistakes is stored: the
  queue is derived from the attempt history. The tab carries a badge with the
  number due across visible datasets, and the picker links to each dataset's.
  Design: [ideas-05-challenges-replay-mistakes.md](ideas-05-challenges-replay-mistakes.md).
- **Graded difficulty, stored** — `myapps-challenges-prep grade` estimates
  every problem's difficulty offline with local LLMs (rubric flags, a pairwise
  judge, a Bradley-Terry ranking; a stronger solver as a check), into grades
  files committed per dataset. The bundle carries them as tags, which the
  server stores per problem (`challenges_problem_tags`).
- **Graded draws at the top level** — where the staircase has nowhere higher
  to go (Hendrycks level 5, UGPhysics' third tier), problems are ranked by the
  grader's prior: each gets its percentile within the subject's top level, the
  user's ability there is replayed from their answers (an Elo-style update on
  a logistic curve), and the draw takes an unseen problem near where they
  would get about 70% right, leaning harder. Nothing new is stored. A dataset
  without grades draws at random, as before.
- **Maths rendering** — KaTeX (vendored) typesets inline, display and
  `align`/`equation`-style environments client-side.
- **Command bar** — "next problem" (optionally per dataset), "review
  mistakes" (optionally per dataset) and "stats".
- **Integration tests** — auth, picker, problem rendering and escaping, level
  changes, double submit, draw order and fallbacks, skip, stats, review
  (cooling-off, clearing, resets, Not now, badge).

#### Not yet implemented

- **Answer checking** — typed answers checked numerically or symbolically
  instead of self-marking.
- **Drawing by graded difficulty below the top level** — the grader's ranking
  in place of the dataset's levels everywhere, which needs more failures than
  there are to check it against (see the design notes).
- **Extracted features** — per-dataset tags (concepts, techniques, problem
  type) from a fixed taxonomy, computed during preparation, so stats can show
  where a user fails most.
- **Learned difficulty** — Elo/IRT-style ratings updated on every attempt.
- **More datasets** — U-MATH, PhysUniBench, SciBench; `tabular` tables, which
  KaTeX cannot render.
- **Quiz features for the data-science deck** — a timer and keyboard
  shortcuts (Review covers the "missed this" list); and a human domain review
  of the deck, including the 40 items added on 25 October 2026, before it
  grows further.
- **Subject filter** and a **daily problem** notification.

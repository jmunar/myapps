# OpenShell Sandboxed Development

`osw` runs an OpenCode session for a branch inside an [OpenShell][os]
sandbox. The agent gets a real git checkout, a Rust toolchain and the
capabilities it needs; it does not get your home directory, `.env`, deploy
config, SSH keys, or an open network.

One command per branch:

```bash
osw up feat-add-category
```

Repo-specific configuration is one file, [`openshell.yaml`](../openshell.yaml).
The launcher, `scripts/osw`, is repo-agnostic; install it once and use it from
any repository that has a manifest.

[os]: https://docs.nvidia.com/openshell/latest/

## The model: the sandbox owns the checkout

OpenShell sandboxes have their own rootfs. Host files are copied in through the
gateway, not bind-mounted, so there is no live host worktree to keep in sync.
`osw` therefore treats the sandbox as the session's working copy:

- `up` clones the branch (or `main`, for a new branch) from `origin` **inside**
  the sandbox, then runs `git switch -c`.
- The agent commits, pushes and opens the PR from inside the sandbox, which is
  what `/finish-development` already expects.
- `down` refuses to delete a sandbox with uncommitted or unpushed work. Use
  `osw export` as the escape hatch.

`worktree.sh` stays as-is for host-only work. It is not used by `osw`, and the
two should not be mixed for the same branch: there is only one writer.

If you want an editor attached to the same checkout, use OpenShell's own
editor support:

```bash
openshell sandbox connect <name> --editor vscode
```

## Prerequisites

1. OpenShell installed with a local gateway. The Docker (or rootless Podman)
   driver is the right fit: the VM driver's rootfs is memory-backed, which is a
   poor match for Rust `target/` directories.
2. A container engine to build the agent image: Docker, or Podman (with the
   user socket running, `systemctl --user enable --now podman.socket`). `auto`
   uses the first of the two that works; on a Podman gateway set
   `image.builder: podman` and a `localhost/…` `image.ref` — see
   [Image builder](#image-builder).
3. Provider instances for the model and GitHub. Providers keep the real
   credential outside the sandbox; the agent sees an opaque placeholder.

```bash
openshell provider list-profiles
openshell provider create --name my-github --type github --from-existing   # reads GITHUB_TOKEN
openshell provider create --name my-model  --type <profile> --from-existing
```

Then edit `openshell.yaml`:

```yaml
providers: [my-github, my-model]
model:
  host: openrouter.ai        # must match your provider profile
```

Prefer providers. `agent.env_from` exists as a fallback for a quick trial, but
anything passed that way is readable by the agent.

## Install the launcher

```bash
mkdir -p ~/.local/bin
ln -sf "$PWD/scripts/osw" ~/.local/bin/osw
```

`osw` needs Python 3 and PyYAML on the host. If you would rather not install it,
`./scripts/osw` works from the repo.

## Local gateway (container, no system install)

The gateway can run as a loopback container instead of a system package. Note
that **Docker sandboxes require launch-scoped gateway authentication**, so the
plaintext plus `allow_unauthenticated_users` container recipe in the upstream
docs is not enough: `sandbox create` fails with "docker sandboxes require
launch-scoped gateway authentication". Use mTLS:

```bash
BASE=$HOME/.local/share/osw-gateway
mkdir -p "$BASE/state" "$BASE/config"

# The 0.1.12 supervisor image ships /openshell-supervisor (not /openshell-sandbox).
docker create --name osw-tmp-supervisor quay.io/ai-openshell/supervisor:latest
docker cp osw-tmp-supervisor:/openshell-supervisor "$BASE/openshell-supervisor"
docker rm osw-tmp-supervisor

docker run --rm --user "$(id -u):$(id -g)" \
  -v "$BASE/state:$BASE/state" -v "$BASE/config:$BASE/config" -e HOME="$BASE/state" \
  quay.io/ai-openshell/gateway:latest \
  generate-certs --output-dir "$BASE/state/tls" --server-san host.openshell.internal

docker run -d --name openshell-gateway --restart unless-stopped \
  --group-add "$(stat -c %g /var/run/docker.sock)" \
  --user "$(id -u):$(id -g)" \
  -p 127.0.0.1:8080:8080 \
  -v "$BASE/state:$BASE/state" \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -v "$BASE/openshell-supervisor:$BASE/openshell-supervisor:ro" \
  -e HOME="$BASE/state" -e XDG_DATA_HOME="$BASE/state" -e XDG_CONFIG_HOME="$BASE/config" \
  -e OPENSHELL_COMPUTE_DRIVER=docker \
  -e OPENSHELL_GRPC_ENDPOINT=https://127.0.0.1:8080 \
  -e OPENSHELL_DOCKER_SUPERVISOR_BIN="$BASE/openshell-supervisor" \
  -e OPENSHELL_DB_URL="sqlite:$BASE/state/openshell.db" \
  -e OPENSHELL_LOCAL_TLS_DIR="$BASE/state/tls" \
  -e OPENSHELL_TLS_CERT="$BASE/state/tls/server/tls.crt" \
  -e OPENSHELL_TLS_KEY="$BASE/state/tls/server/tls.key" \
  -e OPENSHELL_TLS_CLIENT_CA="$BASE/state/tls/ca.crt" \
  -e OPENSHELL_ENABLE_MTLS_AUTH=true \
  -e OPENSHELL_DOCKER_TLS_CA="$BASE/state/tls/ca.crt" \
  -e OPENSHELL_DOCKER_TLS_CERT="$BASE/state/tls/client/tls.crt" \
  -e OPENSHELL_DOCKER_TLS_KEY="$BASE/state/tls/client/tls.key" \
  quay.io/ai-openshell/gateway:latest

OPENSHELL_LOCAL_TLS_DIR="$BASE/state/tls" \
  openshell gateway add https://127.0.0.1:8080 --local --name local
```

Keep the published port equal to the container port (8080). The Docker driver
runs the sandbox supervisor with host networking and calls back to the
gateway's bind port, so `-p 18080:8080` leaves the sandbox unable to reach the
gateway even though the CLI connects fine.

### Podman gateway

OpenShell 0.1.12 treats Podman as an external isolation backend, and it asks
for more than the Docker recipe does:

- **Podman-flavoured gateway.** The 0.1.12 gateway tarball carries the Docker,
  Kubernetes and VM drivers but not Podman; take `openshell-driver-podman` from
  the release assets and install it in `~/.local/libexec/openshell`,
  `/usr/libexec/openshell`, or next to the gateway binary. Select it with
  `OPENSHELL_COMPUTE_DRIVER=podman` (the gateway logs `Using compute driver
  driver=podman`).
- **User Podman socket.** The driver talks to
  `/run/user/<uid>/podman/podman.sock`; `systemctl --user enable --now
  podman.socket` keeps it alive. `OPENSHELL_PODMAN_SOCKET` overrides the path.
- **`guest_tls_ca`.** A TLS-enabled Podman gateway refuses to start without
  `guest_tls_ca` under `[openshell.gateway]`; point it at the `ca.crt` the
  same `generate-certs` run wrote. The Docker recipe does not need this.
- **Launch signing.** Every Podman sandbox create fails with "Podman sandbox
  launch authentication is required" unless the gateway finds a JWT signing
  bundle: either `[openshell.gateway.gateway_jwt]` or the `jwt/` directory that
  `generate-certs` writes under `OPENSHELL_LOCAL_TLS_DIR`. The container recipe
  above does not set that variable, which is enough for Docker but not for
  Podman.

Point `osw` at the gateway with `OSW_OPENSHELL`, and set `image.builder: podman`
plus a `localhost/…` `image.ref` so the image lands in Podman's store, which is
the one a Podman gateway can see. If the engine drops the tag during a build
(Podman ≥ 6 showed the image as `<none>:<none>` under a concurrent build),
tag the resulting image ID explicitly: `podman tag <id>
localhost/myapps-agent:dev`.

## First run

```bash
osw doctor                  # CLI, policy lint, image, gateway, providers
osw up feat-add-category
```

`up` does, in order:

1. validates `openshell.yaml`, substitutes `${...}` placeholders, and runs
   `openshell policy lint` on the generated policy;
2. builds `myapps-agent:dev` if it is missing (`--rebuild` forces it);
3. creates a sandbox named `<branch-slug>-<hash>`, labelled with the repo and
   branch and annotated with the raw branch and manifest hash (OpenShell caps
   names at 19 characters, so the slug is truncated and the hash is over
   `repo:branch` to avoid cross-repo collisions);
4. waits for readiness, sets up the GitHub credential helper, clones the branch
   at `--depth 50`, and runs the manifest's `agent.setup` commands;
5. attaches to `opencode`.

Re-running `up <branch>` attaches to the existing sandbox. If the manifest
changed, it warns: filesystem, process and Landlock changes need a recreate
(`osw up --recreate <branch>`); network rules can be updated live.

### Resumable `up`

A create that dies before the clone finishes leaves a sandbox that is running
with no checkout. Every `up` therefore checks the workspace first, and, when
the path is missing, empty, or the remains of an interrupted clone (a `.git`
and nothing else), re-runs the credential helper, the clone and `agent.setup`.
On a healthy checkout the check is three git commands and changes nothing.

It never deletes a checkout. If the path exists but is not this checkout —
something else's files, a damaged repository that `git status` cannot read, a
different branch, or a rebase in progress — `up` warns and, except for a
different branch or a rebase, exits non-zero while leaving the directory alone.
Repair a damaged checkout with `git fetch --all` in `osw shell <branch>`, or
start over with `osw up --recreate <branch>`.

## Commands

| Command | What it does |
| --- | --- |
| `osw up [branch]` | Create/attach and run the agent, re-seeding a missing checkout (`--recreate`, `--rebuild`, `--no-forward`) |
| `osw down [branch]` | Refuse dirty/unpushed, then delete the sandbox |
| `osw export [branch]` | Download `.osw-export/worktree.patch` + `repo.bundle` to `~/osw-exports/` |
| `osw forward <sandbox>` | Start `agent.forward` ports for a sandbox that is already running |
| `osw shell [branch]` | Extra `bash -l` in the sandbox |
| `osw check [branch]` | Run `make check` inside the sandbox (`--sccache` to compile through the shared cache) |
| `osw logs [branch]` | Sandbox logs (`--tail`, `--since 10m`) |
| `osw policy [branch]` | Effective policy (`--generated` for the local file, `--lint`) |
| `osw ls` | Sandboxes for this repo |
| `osw doctor` | Preflight checks |

Global flags may appear before or after the subcommand: `--dry-run` prints
every mutation without running it; `--openshell PATH` selects a CLI binary.

## The manifest

| Key | Meaning |
| --- | --- |
| `repo`, `base_branch` | Names and the branch new sessions start from |
| `openshell.min_version` | Rejected by `doctor` if the CLI is older |
| `workspace` | Checkout path inside the sandbox (`/sandbox/repo`) |
| `image.ref/context/dockerfile` | Workload image and build context |
| `image.builder` | `auto` (first working of Docker, Podman), `docker` or `podman` |
| `image.cpu/memory` | Optional cgroup limits; omitted = host's full CPU/RAM |
| `agent.command` | The agent process (`["opencode"]`) |
| `agent.setup` | Commands run after clone, inside the sandbox |
| `agent.forward` | Host ports forwarded to the sandbox; empty by default (see [Port forwarding](#port-forwarding)) |
| `agent.env` | Non-secret environment |
| `agent.env_from` | Host env vars to copy in (fallback; prefer providers) |
| `providers` | Provider instances attached at create time |
| `model.host/binary` | Host and binary for the model endpoint rule |
| `policy` | Full OpenShell policy; `${...}` placeholders are substituted |

Available placeholders: `${repo}`, `${base}`, `${branch}`, `${branch_slug}`,
`${branch_hash}`, `${sandbox}`, `${workspace}`, `${repo_owner}`,
`${repo_name}`, `${manifest_sha}`, `${git_user_name}`, `${git_user_email}`,
`${model_host}`, `${model_binary}`, and `${env.NAME}`.

### CPU and memory

`image.cpu` and `image.memory` are optional. Omit them and OpenShell passes no
cgroup limit, so the sandbox uses the host's full CPU and memory. That is the
right default for one or two concurrent projects: a CPU cap only slows a large
Rust build, and on Podman a limit also depends on cgroups v2 plus the user
socket being delegated.

"No limit" does mean a runaway linker can trigger the host's OOM killer instead
of being stopped inside the sandbox. If you want a blast-radius guard, set only
`image.memory` (for example `24Gi` on a 32 GiB host) and leave CPU unlimited.
Without a CPU cap, cargo runs one rustc per core, so peak memory is higher; set
`CARGO_BUILD_JOBS` in `agent.env` if that becomes a problem.

The launcher owns the non-negotiable parts of the policy in the sense that it
never reads them from the agent's environment; they live committed in the
manifest where they can be reviewed. The network allowlist is the part you will
edit: Cargo registry, GitHub clone/push/API scoped to `${repo_owner}/${repo_name}`,
npm, and the model host. Everything else is denied by default.

### Image builder

`image.builder` selects the container engine that builds and inspects the agent
image. `auto` (the default) uses the first engine on `PATH` that answers
`image ls` — Docker first, then Podman — so a Docker install that is not
running falls through to Podman, and a host where `docker` is Podman's CLI shim
still builds into Podman. Set `builder: podman` (or `docker`) to pin one.

A Podman gateway and Docker do not share an image store, so on a Podman gateway
also name the image without the Docker Hub qualification the daemon adds: use
`localhost/myapps-agent:dev`, not a bare `myapps-agent:dev`. `image.context` is
relative to the repo root and `image.dockerfile` is relative to that context;
`osw doctor` prints the selected builder and whether the image was found.

A Podman gateway also needs host pieces `osw` does not set up — the user
Podman socket, the Podman-flavoured gateway, `guest_tls_ca` and a JWT signing
bundle. See [Podman gateway](#podman-gateway).

### Port forwarding

`agent.forward` lists host ports to forward into the sandbox's loopback, for the
dev server (`BIND_ADDR` is `127.0.0.1:3000` in `agent.env`). It is **empty by
default** on purpose: a host port can be held by only one sandbox, so a
non-empty list makes the second concurrent session start without a forward.
Set it to `[3000]` when you want to reach the dev server from the host.

`osw` forwards after create, not through `sandbox create --forward`, which hard
fails on a busy port. A port already held by another sandbox, or by an
unrelated process on the host, is skipped with a warning, so a second `osw up`
succeeds instead of failing. A port this sandbox already forwards is left
alone. `osw up --no-forward` skips the list for one run (and `OSW_NO_FORWARD=1`
for the whole shell), while `osw forward <sandbox>` starts it for a sandbox that
is already running.

The tunnel is ssh over the gateway's client certificate, opened through
`openshell ssh-proxy` — the same path `openshell forward start` uses — but not
through that command. `openshell forward start` records the (sandbox, port)
pair in `forward list` *before* it binds; if the tunnel later dies (sandbox
restart, port taken over), the entry stays and every later `forward start` for
that pair **hangs**, and `forward stop` cannot clear it because its process is
gone. `osw` therefore keeps its own record in `~/.cache/osw/<repo>/<sandbox>/`
and leaves `forward list` untouched; `openshell forward list` will not show
osw-opened forwards.

## Security invariants

- **No host checkout is uploaded.** The sandbox clones from `origin`, so
  `.env`, `deploy/*.env`, `data/`, `models/`, `target/` and SSH keys cannot
  cross the boundary by accident.
- **Credentials come from providers**, not `agent.env`. OpenShell resolves the
  placeholder at the proxy for allowed destinations only.
- **Deployment stays on the host.** The image has no Docker/cross, no deploy
  config and no route to the Odroid. `make deploy-*` is never run in a sandbox.
- **Filesystem enforcement is `hard_requirement`.** If Landlock cannot enforce
  the policy, the sandbox fails instead of running unrestricted.
- **GitHub push is repo-scoped.** The `github_git` rule only permits
  `git-receive-pack` for `${repo_owner}/${repo_name}.git`; the provider's
  broader read-only rules still apply.

## Known gaps

- The clone is shallow (`--depth 50`). If `/finish-development` cannot find a
  merge base with `main`, run `git fetch --unshallow` inside the sandbox first.
- The image is `rust:1-trixie`, not bookworm, on purpose. OpenShell 0.1.12's
  seccomp filter denies `setresuid`/`setresgid`, and GNU Make 4.3 (bookworm)
  calls them from `posix_spawn`, so every recipe fails with "Operation not
  permitted" ([OpenShell #4102](https://github.com/ai-openshell/openshell/issues/4102)).
  Make 4.4.1 (trixie) does not, and is the documented workaround. Do not switch
  the base back to bookworm until that issue is fixed.
- The image is Linux/amd64-or-arm64 and must be visible to the gateway. For a
  remote gateway, build and push it; a local `docker build` is not enough.
- Whisper models and the llama.cpp command-bar endpoint are absent. Those
  features are host-only for now.
- GPG commit signing is not configured; commits from the sandbox are unsigned
  unless you add a key.
- The pre-push `cargo-audit` hook is not installed (`make hooks` is omitted
  because the image has no `cargo-audit`). CI repeats the audit when manifests
  change.
- OpenShell is 0.1.x. `doctor` checks `openshell.min_version`; bump it
  deliberately.

## Troubleshooting

**A request is denied.** `osw logs <branch>` shows the destination, binary and
reason. Add a rule to `policy.network_policies` and re-run `up` (network changes
hot-reload on a running sandbox via `openshell policy update`, but re-creating
is simpler while iterating). Do not filter logs with `--level warn`; policy
events are INFO.

**Binary mismatch.** Rules match the executable that opens the connection or a
parent process. `git` spawns `/usr/lib/git-core/git-remote-https`; an
`opencode` npm install may run as `/usr/bin/node`. The log line names the real
path; add it.

**Push denied.** The GitHub provider is read-only by default. The manifest
already allows `git-receive-pack` for this repository; if the log shows a
different path, the remote URL or owner/repo parsing is wrong.

**`gh auth setup-git` failed.** The sandbox has no GitHub provider, or the
provider injects a variable name other than `GITHUB_TOKEN`/`GH_TOKEN`. Attach
the provider; for a public read-only clone the helper failure is harmless.

**Model denied.** `model.host` does not match the endpoint your OpenCode
provider calls. Change it in the manifest and re-run. Streaming model responses
go through the same L7 rule.

## Extending to another repo

Copy three things: `openshell.yaml`, `.openshell/agent.Dockerfile` (or point
`image.ref` at a shared image), and an `osw` on `PATH`. Change `repo`,
`image.ref`, `agent.command`, and the network allowlist. Nothing in
`scripts/osw` is myapps-specific.

## Open work (next session)

Status as of 2026-12-11. The design is validated end to end against a
**throwaway** OpenShell gateway: sandbox creation, clone from origin, policy
enforcement, `make check`, and a shared sccache. Nothing under `/tmp` is meant
to survive, so start a clean session by setting up a real gateway, then work
through the items below. Work in this order: items 1-3 are correctness blockers,
4-6 reach a durable daily setup, 7 is the ship step.

### What was validated

- `osw up <branch>` creates a trixie agent sandbox, clones the branch from
  `origin`, runs setup, and leaves it ready.
- Network policy: `git ls-remote` was allowed; `https://example.com` was denied.
- `make check` ran the whole workspace. Everything passed except one LeanFin
  test (item 3).
- sccache sharing: sandbox A populated Redis; sandbox B compiled with **100%
  cache hits** (453 Rust, 179 C/C++, 14 assembler), 53s warm vs 94s cold.
  Redis held 635 keys.
- `osw policy --lint`, `osw doctor`, `osw up --no-attach`, `--recreate` and
  `--dry-run` work.

### Throwaway environment from the trial

| Thing | Value |
| --- | --- |
| CLI | `/tmp/opencode/oshell/bin/openshell` (0.1.12, extracted from the release) |
| Gateway | container `osw-gateway`, mTLS, `https://127.0.0.1:8080` |
| Gateway state | `/tmp/opencode/openshell-gw/state` |
| Supervisor binary | `/tmp/opencode/openshell-gw/openshell-supervisor` |
| CLI config | `XDG_CONFIG_HOME=/tmp/opencode/openshell-config` |
| Redis | container `sccache-redis`, `127.0.0.1:6379`, **RAM only, no volume** |
| Sandboxes | `feat-osw-trial-4200`, `feat-cache-b-9435` |

To resume that exact environment (only useful for debugging the open items):

```bash
export XDG_CONFIG_HOME=/tmp/opencode/openshell-config
export XDG_DATA_HOME=/tmp/opencode/openshell-data
export OPENSHELL_LOCAL_TLS_DIR=/tmp/opencode/openshell-gw/state/tls
export OSW_OPENSHELL=/tmp/opencode/oshell/bin/openshell
```

When done, delete the sandboxes, `docker rm -f osw-gateway sccache-redis`, and
remove `/tmp/opencode/{oshell,openshell-gw,openshell-config,openshell-data}`.

### 1. Fix concurrent port forwarding (blocker) — done

`openshell sandbox create --forward` hard-fails when the host port is taken, and
`osw up` always passed `agent.forward` (`[3000]`). Forwarding now happens after
create, in `start_forwards()`: a port already forwarded for another sandbox, or
already bound on the host, is skipped with a warning instead of failing the run.
`agent.forward` is empty in the default manifest (opt-in), which keeps sessions
independent by default; `osw up --no-forward` and `OSW_NO_FORWARD=1` skip the
list for one run, and `osw forward <sandbox>` starts it for a sandbox that is
already running.

Two traps were found while testing, both from `openshell forward start`:

- It records the (sandbox, port) pair in `forward list` before binding. After
  its tunnel dies, the entry stays and **every later `forward start` for that
  pair hangs**; `forward stop` cannot clear it because the process is gone. This
  is what made `osw up` hang for minutes even after the port was free. `osw` now
  opens the ssh tunnel itself (through `openshell ssh-proxy`, the same path the
  CLI uses) and keeps its own pid record under `~/.cache/osw/<repo>/<sandbox>/`.
- `alive` in `forward list` is unreliable, so ownership is decided by which
  process holds the socket (`ss -ltnp`), not by the listing.

Tested with the throwaway gateway (rebuilt from the recipe above):

- two sandboxes, `forward: [3000]`: B takes 3000; A starts with a warning and no
  forward; a second `osw up B` says "already forwarded".
- a foreign listener on 3001: skipped with a warning, no hang.
- traffic: `python3 -m http.server` inside the sandbox, `curl
  http://127.0.0.1:3006/` from the host → 200.

### 2. Podman image builder — done

`ensure_image()` and the `doctor` image check go through
`container_builder()`, which honours `image.builder` (`auto` | `docker` |
`podman`; `auto` picks the first engine that answers `image ls`). The manifest,
"Prerequisites" and "Image builder" document it, and `doctor` prints the
selected builder and whether the image is present.

Tested on a rootless Podman gateway (6.2.1, netavark/pasta, its own state on
`:8081`): `builder: podman` + `localhost/myapps-agent:dev` builds, `osw up
--no-attach` creates the sandbox, clones from GitHub, runs setup, and `osw`'s
own ssh-proxy tunnel returns HTTP 200 from a loopback server in the sandbox.

Found while testing, all fixed or documented:

- `image.dockerfile` was resolved from the repo root; the manifest's value is
  relative to `image.context`. Docker only worked by falling back to a name
  that happened to exist.
- `exec_in` stripped `XDG_CONFIG_HOME`, so every `sandbox exec` failed and
  `wait_ready` hung for its full timeout; it also inherited the host's
  toolchain variables. It now passes only the OpenShell-side config.
- A Podman gateway needs `guest_tls_ca` and a JWT signing bundle
  (`OPENSHELL_LOCAL_TLS_DIR`) or every create fails. Both are in the
  [Podman gateway](#podman-gateway) recipe.
- Under two concurrent builds this Podman store dropped the final tag
  (`<none>:<none>`); a finished rebuild kept it. A manual build followed by
  `osw up` is the reliable order until that reproduces.

Still unverified: the supervisor reaching `host.openshell.internal:6379` under
Podman (no Redis in the trial). `osw check` now
compiles without the shared cache unless given `--sccache`, because the
sandbox's sccache pointer outlives whatever Redis existed when it was set.

### 3. `delete_manual_account` / a red `make check` in a sandbox — done

The symptom was a phantom: one test failing with `405` and a different test
name on each run. Two harness bugs were behind it, both fixed in
`crates/myapps-test-harness`:

- **`expect_success_by_default()`.** The harness panicked on any non-2xx
  response, but dozens of tests deliberately provoke 4xx/3xx (validation
  errors, unauthenticated requests, redirects). axum-test records that panic in
  a thread-local that whichever test thread polls next picks up, so the message
  ("got 405") was attributed to an unrelated test — the delete request itself
  answered 303. Removed; `expect_failure()` still enforces failure where used.
- **Binding the test server to `127.0.0.1`.** Once the masking panic was gone,
  the real error appeared: roughly once per full run, a request to the test
  server's ephemeral port failed with `tcp connect error: Permission denied`.
  An OpenShell sandbox answers a Google-metadata-style probe on a `127.0.0.1`
  port through a listener its own socket table does not show; a test server
  that draws that port is unreachable. The harness now binds `127.0.0.2` (the
  whole `127.0.0.0/8` block is loopback on Linux), which the sandbox never
  touches.

Verified: `cargo test --workspace` green on the host (32 suites) and in the
Podman sandbox, and `osw check` (fmt, clippy, full test suite) green there.

### 3a. `osw` must forward `XDG_CONFIG_HOME` into `sandbox exec` (fixed)

`exec_in()` builds the exec environment from scratch (to keep the host env out
of the sandbox). It dropped `XDG_CONFIG_HOME`, so the CLI could not find the
selected gateway: every exec failed, and `wait_ready` retried until its timeout.
That is what made `osw up` hang. `exec_in` now also passes the OpenShell-side
variables (`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `OPENSHELL_GATEWAY*`,
`OPENSHELL_LOCAL_TLS_DIR`, `OPENSHELL_WORKSPACE`). `wait_ready` also bounds each
probe with a 30s timeout so a hung exec fails fast instead of eating the budget.

### 4. Make `up` resumable — done

`up` used to attach to a sandbox left behind by an interrupted create and call
it ready, even though `/sandbox/repo` did not exist. Every `up` now classifies
the workspace first (`inspect_workspace`) and `prepare_workspace` re-runs
`pre_setup`, `seed_repo` and `post_setup` when there is nothing to keep.

- `missing` — no path, an empty directory, or a `.git` and nothing else — is
  re-seeded, which is the interrupted-create case.
- `foreign`, `broken` (a checkout `git status` cannot read), a checkout on a
  different branch, and a detached HEAD (a rebase in progress) are **never**
  deleted: `up` warns and leaves the work alone, exiting non-zero except for the
  last two.
- `git -C <dir> rev-parse` walks up to an enclosing repository, so the check
  requires the work tree's top level to be the workspace itself; an empty
  leftover directory was otherwise indistinguishable from a good checkout.

Tested against the Podman throwaway gateway by mutating `/sandbox/repo` in
`osw-podman-tes-c9e3` between runs: removed, empty, `.git` only, a stray file,
cloned on `main`, detached HEAD and a commit with its tree object deleted; the
healthy path re-runs nothing.

### 5. Real gateway and providers

- Install OpenShell properly (system installer, or the container recipe above
  with `$HOME` paths). Do not keep using `/tmp`.
- Create the providers:

  ```bash
  openshell provider create --name my-github --type github --from-existing
  openshell provider create --name my-model  --type <profile> --from-existing
  ```

- Set `providers: [my-github, my-model]` and `model.host` to the endpoint
  OpenCode actually calls. Run `osw doctor`; expect no provider warnings.
- Run `osw up <branch>` interactively, make a trivial change, and run
  `/finish-development` from inside the sandbox.

### 6. Redis durability

The trial Redis holds the cache in RAM with no volume. Choose one:

- Redis: `-v sccache-redis-data:/data --appendonly yes --maxmemory 2gb
  --maxmemory-policy allkeys-lru`; or
- MinIO/S3 if the shared cache will outgrow the RAM you want to give it.

Re-run the two-sandbox proof after the change: second `cargo check` should hit
the cache and `redis-cli dbsize` should stay non-zero across a restart.

### 7. Teardown and ship

- Test `osw down` with clean and dirty work; test `osw export` then
  `osw down --force`.
- Remove the throwaway gateway, sandboxes and Redis.
- Commit on a branch (`make bump-minor` for a new capability), update docs for
  any behavior that changed, and open the PR.

Current files for this work: `openshell.yaml`, `.openshell/agent.Dockerfile`,
`scripts/osw`, this document, plus the `.gitignore`/`AGENTS.md` entries. The
agent image is `myapps-agent:dev`; it is built on `rust:1-trixie` for the Make
4.4.1 workaround and includes sccache 0.15.0.


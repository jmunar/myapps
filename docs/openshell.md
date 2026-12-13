# OpenShell Sandboxed Development

`osw` gives a branch a real git checkout, a Rust toolchain and the
capabilities it needs, inside an [OpenShell][os] sandbox. It does not get your
home directory, `.env`, deploy config, SSH keys, or an open network.
OpenCode is installed in the image as an ordinary app: `osw up` drops you at a
shell in the checkout and you start `oc` (or `opencode`) when you want it.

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

The clone is shallow (`--depth 50`). A checkout `up` finds is only ever
re-seeded or left alone, never deleted; `down` never deletes the remote branch.
See [Resumable `up`](#resumable-up) and [Export](#export) for the details.

`worktree.sh` stays as-is for host-only work. It is not used by `osw`, and the
two should not be mixed for the same branch: there is only one writer.

If you want an editor attached to the same checkout, use OpenShell's own
editor support:

```bash
openshell sandbox connect <name> --editor vscode
```

## Prerequisites

1. OpenShell installed with a local gateway. `scripts/osw-gateway install`
   downloads the 0.1.12 CLI, gateway and Podman driver, verifies the release
   checksums and installs them under `~/.local`, so nothing lives in `/tmp` and
   a reboot keeps the gateway, its state and its sandboxes. The Docker (or
   rootless Podman) driver is the right fit: the VM driver's rootfs is
   memory-backed, which is a poor match for Rust `target/` directories.
2. A container engine the gateway can see: Podman with the user socket
   running (`systemctl --user enable --now podman.socket`), or a real Docker
   daemon. `scripts/osw-gateway start` defaults to the Podman driver. `osw`
   itself builds the agent image with whichever engine `image.builder` names;
   on a Podman gateway set `image.builder: podman` and a `localhost/…`
   `image.ref` — see [Image builder](#image-builder).
3. Provider instances for the model and GitHub. Providers keep the real
   credential outside the sandbox; the agent sees an opaque placeholder.
   OpenShell 0.1.12 ships no provider profiles, so the three this repo needs
   live in [`.openshell/providers/`](../.openshell/providers/) and are
   imported once per gateway:

```bash
scripts/osw-gateway install
# The installer links the CLI into ~/.local/bin, which a shell that started
# before the install does not have on PATH yet; open a new shell or:
export PATH="$HOME/.local/bin:$PATH"

scripts/osw-gateway start
openshell gateway add https://127.0.0.1:8080 --local --name local \
  --env OPENSHELL_LOCAL_TLS_DIR="$HOME/.local/share/osw-gateway/state/tls"

# Profiles (platform scope: visible to every workspace on the gateway).
openshell profile lint   -f .openshell/providers/github.yaml
openshell profile import -f .openshell/providers/github.yaml --global
openshell profile lint   -f .openshell/providers/openrouter.yaml
openshell profile import -f .openshell/providers/openrouter.yaml --global
openshell profile lint   -f .openshell/providers/anthropic.yaml
openshell profile import -f .openshell/providers/anthropic.yaml --global

# Providers. `--from-existing` reads the env var the profile names, so it has
# to be set *for this command*: an exported empty value is the same error as
# an unset one. Keep the key out of the shell history as well as the sandbox.
OPENROUTER_API_KEY="$(pass show openrouter)" \
  openshell provider create --name my-model --type openrouter --from-existing
GITHUB_TOKEN=$(gh auth token) \
  openshell provider create --name my-github --type github --from-existing
# Claude Code on a subscription: `claude setup-token` (on the host) prints a
# year-long OAuth token. Paste it at the prompt; nothing is echoed.
read -rs CLAUDE_CODE_OAUTH_TOKEN
CLAUDE_CODE_OAUTH_TOKEN="$CLAUDE_CODE_OAUTH_TOKEN" \
  openshell provider create --name my-claude --type anthropic --from-existing --global-profile
unset CLAUDE_CODE_OAUTH_TOKEN
```

The gateway stores provider credentials in its own database,
`~/.local/share/osw-gateway/state/openshell.db`; treat that directory, and any
backup of it, as holding the tokens.

The `openrouter.yaml` here differs from upstream in one line: `binaries` is
`/opt/opencode/bin/opencode`, the OpenCode 2 binary the image installs (reached
as `oc` / `opencode` through `/usr/local/bin`). A profile that names a path
missing from the image matches nothing, and the model request is denied.

`anthropic.yaml` binds the token to `/opt/claude/bin/claude`, where the image
installs Claude Code (read only, so it cannot be swapped for another binary and
does not self-update; bump `CLAUDE_VERSION` in the Dockerfile instead). Start it
with `claude` in the sandbox shell. It needs `platform.claude.com` as well as
`api.anthropic.com` (the account check at startup); without it, it stops at
"Unable to connect to Anthropic services".

Claude Code's preferences are baked into the image, so a new sandbox starts
with no setup: [`.openshell/claude/settings.json`](../.openshell/claude/settings.json)
sets the theme and lists marketplaces (`extraKnownMarketplaces`, GitHub sources)
and plugins (`enabledPlugins`), which the build installs; the build also marks
onboarding done and `/sandbox/repo` trusted. Plugins are installed at build time
because the sandbox's git may only reach this repo. Edit the file and
`osw up --rebuild` to change them; to update an installed plugin without
editing it, build with `podman build --no-cache` (a rebuild reuses the cached
install layer).

OpenCode's defaults (model, plugins) are baked in the same way from
[`.openshell/opencode/opencode.json`](../.openshell/opencode/opencode.json).
Its plugins are not installed at build time: OpenCode fetches them from npm on
first start with its own binary, which is why `npm_registry` lists
`/opt/opencode/bin/opencode`. A failed fetch is remembered by the running
OpenCode server (`oc plugin list` shows the plugin with no version); fix the
cause, then `oc reload`.

To change a profile that is already imported, `import` refuses ("already
exists") and `update` wants the live `resource_version` in the file. Running
sandboxes pick up the change without a restart:

```bash
rv=$(openshell profile export anthropic --global | grep -oP 'resource_version:\s*\K\d+')
{ echo "resource_version: $rv"; cat .openshell/providers/anthropic.yaml; } > /tmp/anthropic.yaml
openshell profile update anthropic --file /tmp/anthropic.yaml --global
```

`openshell.yaml` already lists `providers: [my-github, my-model, my-claude]` and
`profiles: [github, openrouter, anthropic]`; `osw doctor` reports each provider and each
profile as `ok` or `MISSING`. `model.host` is `openrouter.ai`, the endpoint
OpenCode's OpenRouter provider calls; the imported profile contributes the
same endpoint, so the manifest's `model_api` rule is redundant and may be
dropped if the gateway ever rejects the pair.

Prefer providers. `agent.env_from` exists as a fallback for a quick trial, but
anything passed that way is readable by the agent.

## Install the launcher

```bash
mkdir -p ~/.local/bin
ln -sf "$PWD/scripts/osw" ~/.local/bin/osw
```

`osw` needs Python 3 and PyYAML on the host. If you would rather not install it,
`./scripts/osw` works from the repo. It finds the CLI through `--openshell`,
`OSW_OPENSHELL`, `PATH`, or else `~/.local/bin/openshell` (where
`osw-gateway install` puts it), so an old shell without the new PATH entry
still works.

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

with `OPENSHELL_LOCAL_TLS_DIR="$HOME/.local/share/osw-gateway/state/tls"` set
for that one command. The [scripted setup](#prerequisites) does the same under
`~/.local`.

`scripts/osw-gateway` writes this recipe out under `~/.local` instead of `/tmp`
and keeps the flags that make it work:

| Command | What it does |
| --- | --- |
| `scripts/osw-gateway install` | Download the 0.1.12 CLI, gateway and Podman driver; verify the release SHA-256; install to `~/.local/bin` and `~/.local/libexec/openshell` |
| `scripts/osw-gateway start` | Generate TLS on first run, write the gateway config, start the gateway on `127.0.0.1:8080` (`--driver podman` by default) |
| `scripts/osw-gateway stop` | Stop the gateway it started |
| `scripts/osw-gateway status` | Whether it runs, and `openshell status` |
| `scripts/osw-gateway redis` | Start the shared sccache Redis on `127.0.0.1:6379` with a volume and AOF (see [sccache](#sccache)) |
| `scripts/osw-gateway install-units` | Install and enable `systemd --user` units so the gateway and Redis start at boot |

State lives in `~/.local/share/osw-gateway/` (`state/`, `config/`,
`gateway.log`, `gateway.pid`). The script refuses to start while another
process holds 8080, so a leftover `docker-proxy` is named instead of silently
shadowing the gateway. It also refuses to start while a gateway for the same
data directory runs, because one data directory has one gateway: a second
checkout of the script would otherwise start a second one over the same state,
and `stop` from either would take down the other's. `gateway.pid` is trusted
only while the process it names is the gateway, so after a crash or a reboot
`start` starts one instead of reporting a stranger as healthy, and `stop` never
signals that stranger.

Nothing starts at boot on its own. `install-units` writes
`~/.config/systemd/user/osw-gateway.service` and `osw-redis.service` (both
calling this script with its absolute path), enables them, and the gateway's
unit wants redis so the first sandbox of the day already has a cache. A user
unit still stops at logout unless the user's manager lingers: `sudo loginctl
enable-linger <user>` keeps both running.

The installed CLI goes to `~/.local/bin/openshell`. A shell opened before
`install` does not have that directory on `PATH`, so `openshell …` fails there
with "command not found" until a new shell is opened (or `PATH` is exported).
`osw` does not depend on it: it falls back to `~/.local/bin/openshell` and
runs the resolved path, because `sandbox exec` runs with an environment built
from scratch that has no `PATH` at all.

Keep the published port equal to the container port (8080). The Docker driver
runs the sandbox supervisor with host networking and calls back to the
gateway's bind port, so `-p 18080:8080` leaves the sandbox unable to reach the
gateway even though the CLI connects fine.

### sccache

The agent image compiles through `sccache` with a **Redis backend shared by
every sandbox**: each sandbox runs its own daemon (local disk caches must not
be shared: "multiple concurrent servers will race"), and hits land in one
Redis on the host, reachable as `host.openshell.internal:6379`. The trial made
a second sandbox compile with 100% cache hits, 53s against 94s cold.

```bash
scripts/osw-gateway redis          # sccache-redis, AOF on the sccache-redis-data volume
scripts/osw-gateway install-units  # and it comes back on reboot
```

`redis` runs `sccache-redis` from `docker.io/library/redis:8-alpine` with
`--appendonly yes --appendfsync everysec --maxmemory 2gb
--maxmemory-policy allkeys-lru`, the volume on `/data`. A container keeps the
command it was created with, so the command compares the running container's
`Config.Cmd` and recreates it when the flags above change (`podman start`
cannot add `--appendonly` to an existing container).

Redis serves the cache from memory under `maxmemory`, and `allkeys-lru` evicts
old entries instead of failing writes. That is a bounded cost and cheaper than
the object-store alternative: sccache's S3 backend (MinIO or any S3) puts one
object per cache entry, which is tens of thousands of small files on disk and
materially more RAM for the server, plus a bucket to pre-create because
sccache's `--max-idle` check creates one and a container cannot. Revisit S3
only when the cache has to be shared across machines, or has outgrown the
memory you want to give it.

The pointer lives in `agent.env` (`SCCACHE_REDIS_ENDPOINT`) and outlives the
Redis container: with Redis down, sccache falls back to the sandbox's own disk
cache (the image sets `SCCACHE_CACHE_SIZE=5G`) rather than failing the build.
`osw doctor` reports whether the container is running, and `osw check` strips
`RUSTC_WRAPPER` unless given `--sccache`, so a check that fails never does so
because of the cache.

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

The shared sccache Redis runs on the same rootless Podman as the gateway
(`scripts/osw-gateway redis`, which calls `podman run … -p
127.0.0.1:6379:6379`); a Docker-daemon gateway on the same host can still
reach it on `127.0.0.1`.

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
5. opens the manifest's `agent.command` — `bash -l` in `/sandbox/repo`.

Start the agent from that shell with `oc` (OpenCode 2; `opencode` is an alias),
or anything else the image has: `cargo`, `make`, `git`, `gh`, `sqlite3`.
`osw shell <branch>` gives another shell, `osw shell <branch> --agent` runs
the manifest command without attaching to the existing sandbox.

Re-running `up <branch>` opens another shell in the existing sandbox. If the
manifest changed, it warns: filesystem, process and Landlock changes need a
recreate (`osw up --recreate <branch>`); network rules can be updated live.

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
| `osw up [branch]` | Create/attach a sandbox and open a shell in the checkout, re-seeding a missing one (`--recreate`, `--rebuild`, `--no-forward`) |
| `osw down [branch]` | Refuse dirty/unpushed, then delete the sandbox |
| `osw export [branch]` | Download `.osw-export/worktree.patch` + `repo.bundle` to `~/osw-exports/` (see [Export](#export)) |
| `osw forward <sandbox>` | Start `agent.forward` ports for a sandbox that is already running |
| `osw shell [branch]` | Another shell in the sandbox (`--agent`: the manifest's command) |
| `osw check [branch]` | Run `make check` inside the sandbox (`--sccache` to compile through the shared cache) |
| `osw logs [branch]` | Sandbox logs (`--tail`, `--since 10m`) |
| `osw policy [branch]` | Effective policy (`--generated` for the local file, `--lint`) |
| `osw ls [--json]` | Sandboxes for this repo (`--json` when piping: the CLI's table prints nothing to a pipe) |
| `osw doctor` | Preflight checks (CLI, policy, image, gateway, providers, sccache) |

Global flags may appear before or after the subcommand: `--dry-run` prints
every mutation without running it; `--openshell PATH` selects a CLI binary.

### Export

`export` saves two things, and only the patch is meant to be used: it applies
with `git apply` to the branch's tip as the sandbox has it. The bundle is
created with `--all`, which over a shallow clone is a bundle that `git clone`
rejects ("remote did not send all necessary objects"). If you built commits in
the sandbox that never reached the remote, `git fetch --unshallow` in
`osw shell` first, or push the branch.

`down` deletes the sandbox and its forwards, and says the remote branch is
still there: delete it with `git push origin --delete` after the PR merges.
`--force` skips the dirty/unpushed check.

## The manifest

| Key | Meaning |
| --- | --- |
| `repo`, `base_branch` | Names and the branch new sessions start from |
| `openshell.min_version` | Rejected by `doctor` if the CLI is older |
| `workspace` | Checkout path inside the sandbox (`/sandbox/repo`) |
| `image.ref/context/dockerfile` | Workload image and build context |
| `image.builder` | `auto` (first working of Docker, Podman), `docker` or `podman` |
| `image.memory` | Optional cgroup memory limit; omitted = host's full RAM |
| `agent.command` | What `osw up` opens (`["bash", "-l"]`) |
| `agent.setup` | Commands run after clone, inside the sandbox |
| `agent.forward` | Host ports forwarded to the sandbox; empty by default (see [Port forwarding](#port-forwarding)) |
| `agent.env` | Non-secret environment for `agent.setup` and provisioning; not for every shell (see [Security invariants](#security-invariants)) |
| `agent.env_from` | Host env vars to copy in (fallback; prefer providers) |
| `providers` | Provider instances attached at create time |
| `profiles` | Provider profiles those instances are created from; `osw doctor` checks them |
| `model.host/binary` | Host and binary for the model endpoint rule |
| `policy` | Full OpenShell policy; `${...}` placeholders are substituted |

Available placeholders: `${repo}`, `${base}`, `${branch}`, `${branch_slug}`,
`${branch_hash}`, `${sandbox}`, `${workspace}`, `${repo_owner}`,
`${repo_name}`, `${manifest_sha}`, `${git_user_name}`, `${git_user_email}`,
`${model_host}`, `${model_binary}`, and `${env.NAME}`.

### CPU and memory

`image.memory` is optional. Omit it and OpenShell passes no cgroup limit, so
the sandbox uses the host's full memory. That is the right default for one or
two concurrent projects.

"No limit" does mean a runaway linker can trigger the host's OOM killer instead
of being stopped inside the sandbox. For a blast-radius guard, set `image.memory`
(for example `24Gi` on a 32 GiB host). There is no `image.cpu`: a CPU cap mostly
slows a single Rust build, and on Podman it also depends on cgroups v2 plus the
user socket being delegated. Without one cargo runs one rustc per core, so peak
memory is higher; set `CARGO_BUILD_JOBS` in `agent.env` if that becomes a
problem.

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
dev server (`BIND_ADDR` is `127.0.0.1:3000` in `agent.env`). An entry is `port`
or `bind_host:port[:guest_host:guest_port]`; the guest side defaults to the
sandbox's `127.0.0.1` and the same port number, so a service on another guest
host or port is written out. It is **empty by default** on purpose: a host port
can be held by only one sandbox, so a non-empty list makes the second concurrent
session start without a forward. Set it to `[3000]` when you want to reach the
dev server from the host.

`osw` forwards after create, not through `sandbox create --forward`, which hard
fails on a busy port. A port already held by another sandbox, or by an
unrelated process on the host, is skipped with a warning, so a second `osw up`
succeeds instead of failing. A port this sandbox already forwards is left
alone, including a tunnel a second terminal's `osw` opened for the same sandbox:
the tunnel process is recognised by its `ssh_config` under
`~/.cache/osw/<repo>/<sandbox>/`, and an OpenShell forward by the sandbox id in
its environment. `OSW_NO_FORWARD=1` (or `osw up --no-forward`) skips the list for
one run, while `osw forward <sandbox>` starts it for a sandbox that is already
running.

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
- **`/etc` is not writable.** `/etc` is listed file by file under `read_only`
  (`/etc/ssl`, `resolv.conf`, `gitconfig.d`, …), never as a directory and never
  in `read_write`: writing `/etc/profile`, `/etc/ld.so.preload` or a systemd
  drop-in is a way out of the sandbox on a host reachable from it. Add an entry
  when a tool needs one, not the whole directory.
- **`agent.env` is not applied to every shell.** It is handed to `agent.setup`
  and to provisioning; `osw shell`, `osw check` and every `sandbox exec` see the
  sandbox's own environment plus `PATH`, so a change made with
  `openshell policy update` is not silently overridden by the manifest.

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
- `agent.env` reaches `agent.setup` and provisioning only. A command that needs
  one of those values in an `osw shell` (for example `DATABASE_URL` before
  `cargo run`) sets it itself, or the image's `ENV` carries it.
- The gateway's pid file is trusted only while `/proc/<pid>/cmdline` is the
  gateway. A process that reused the number cannot make `start` a no-op or make
  `stop` signal it, but a gateway whose argv lost the binary name would be
  reported as not running.
- One data directory per host: `osw-gateway start` refuses while another
  checkout's gateway runs on it, and `stop` is meant for the checkout that
  started it.
- `scripts/osw-gateway install-units` is manual: it is a one-off per host, and
  again if this checkout moves. The units are verified by a stop/start, not by
  a real reboot.

## Troubleshooting

**A request is denied.** `osw logs <branch>` shows the destination, binary and
reason. Add a rule to `policy.network_policies` and re-run `up` (network changes
hot-reload on a running sandbox via `openshell policy update`, but re-creating
is simpler while iterating). Do not filter logs with `--level warn`; policy
events are INFO.

**Binary mismatch.** Rules match the executable that opens the connection or a
parent process. `git` spawns `/usr/lib/git-core/git-remote-https`; OpenCode 2
runs from `/opt/opencode/bin/opencode` (`oc` and `opencode` are symlinks to
it). The log line names the real path; add it.

**Push denied.** The GitHub provider is read-only by default. The manifest
already allows `git-receive-pack` for this repository; if the log shows a
different path, the remote URL or owner/repo parsing is wrong.

**`gh auth setup-git` failed.** The sandbox has no GitHub provider, or the
provider injects a variable name other than `GITHUB_TOKEN`/`GH_TOKEN`. Attach
the provider; for a public read-only clone the helper failure is harmless.

**`oc`/`opencode` seems to hang, with no output.** It is drawing into a
terminal it cannot reach, or it is retrying a request the policy denies. Check
in this order:

1. **It is a TUI, not a server.** `openshell sandbox connect` gives a shell,
   not a second view of a running `oc`, so nothing appears to "join". Each
   `oc` is its own process with its own terminal. Run `osw up` from a real
   terminal.
2. `osw logs <branch>` (not `--level warn`) shows `NET:OPEN ... DENIED` lines
   naming the host and the resolved binary. OpenCode 2 contacts
   `models.opencode.ai` at startup (its catalogue) and fetches plugins
   through bun. The manifest allows both, matched on
   `/opt/opencode/bin/opencode`. A missing entry there is a silent deny,
   retried forever.
3. OpenCode's own log, `/home/sandbox/.local/share/opencode/log/opencode.log`,
   has the same picture from its side.

**`oc: Permission denied`, or `git status` inside `/sandbox/repo` says "not a
git repository".** The filesystem policy is enforced by Landlock and needs
every component listed: OpenCode 2 lives in `/opt/opencode` (so `/opt` is in
`read_only`), and `git` refuses a checkout that it cannot confirm it owns.
Both are in the manifest; re-apply with `osw up`, or `osw up --recreate` after
changing them, since filesystem changes do not hot-reload.

**Want a newer OpenCode.** The image pins `OPENCODE_VERSION` (an
`@opencode/cli-linux-<arch>` release, currently 2.5.1) and `BUN_VERSION`. Bump
them in `.openshell/agent.Dockerfile` and `osw up --rebuild`. Note that
`npm install -g opencode-ai` only ever installs OpenCode 1: that package's npm
`latest` is frozen at 1.19.6, which is why the old image looked years behind.
If a future OpenCode moves its binary out of `/opt/opencode`, update
`read_only`, `model.binary` and `.openshell/providers/openrouter.yaml`
together: the policy matches the resolved path, not the `oc` symlink.

Policy changes hot-reload: `openshell policy update <sandbox> --add-endpoint
host:443:read-only:rest:enforce --binary <path> --rule-name <name> --wait` adds
one without recreating the sandbox.

**Model denied.** `model.host` does not match the endpoint your OpenCode
provider calls. Change it in the manifest and re-run. Streaming model responses
go through the same L7 rule.

## Extending to another repo

Copy three things: `openshell.yaml`, `.openshell/agent.Dockerfile` (or point
`image.ref` at a shared image), and an `osw` on `PATH`. Change `repo`,
`image.ref`, `agent.command`, and the network allowlist. Import a provider
profile whose `binaries` name the paths in your image. Nothing in
`scripts/osw` is myapps-specific.

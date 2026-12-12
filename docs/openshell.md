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
   OpenShell 0.1.12 ships no provider profiles, so the two this repo needs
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

# Providers. `--from-existing` reads the env var the profile names, so it has
# to be set *for this command*: an exported empty value is the same error as
# an unset one. Keep the key out of the shell history as well as the sandbox.
OPENROUTER_API_KEY="$(pass show openrouter)" \
  openshell provider create --name my-model --type openrouter --from-existing
GITHUB_TOKEN=$(gh auth token) \
  openshell provider create --name my-github --type github --from-existing
```

The `openrouter.yaml` here differs from upstream in one line: `binaries` is
`/opt/opencode/bin/opencode`, the OpenCode 2 binary the image installs (reached
as `oc` / `opencode` through `/usr/local/bin`). A profile that names a path
missing from the image matches nothing, and the model request is denied.

`openshell.yaml` already lists `providers: [my-github, my-model]` and
`profiles: [github, openrouter]`; `osw doctor` reports each provider and each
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
| `osw export [branch]` | Download `.osw-export/worktree.patch` + `repo.bundle` to `~/osw-exports/` |
| `osw forward <sandbox>` | Start `agent.forward` ports for a sandbox that is already running |
| `osw shell [branch]` | Another shell in the sandbox (`--agent`: the manifest's command) |
| `osw check [branch]` | Run `make check` inside the sandbox (`--sccache` to compile through the shared cache) |
| `osw logs [branch]` | Sandbox logs (`--tail`, `--since 10m`) |
| `osw policy [branch]` | Effective policy (`--generated` for the local file, `--lint`) |
| `osw ls [--json]` | Sandboxes for this repo (`--json` when piping: the CLI's table prints nothing to a pipe) |
| `osw doctor` | Preflight checks (CLI, policy, image, gateway, providers, sccache) |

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

Reviewed later, three ownership bugs made that logic answer the wrong question:

- The `ss` filter was `sport = :PORT` with a space, which `ss` never matches, so
  an OpenShell forward was never recognised; `[::1]` listeners were not queried
  at all. It is `sport = :PORT`, tried for both families.
- The sandbox id was read from `/proc/<pid>/cmdline`, where an environment
  variable does not live. It is read from `/proc/<pid>/environ`, and compared
  with `sandbox list -o json` so a sandbox's own forward says "already
  forwarded" instead of "held by another sandbox".
- A tunnel another terminal's `osw` started for the same sandbox (no pid file in
  this process) was treated as foreign. It is recognised by its `-F` pointing at
  this sandbox's `ssh_config`.

Entry syntax is `port` or `bind_host:port[:guest_host:guest_port]`, so a guest
service somewhere other than `127.0.0.1:<same port>` can be reached.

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

### 5. Real gateway and providers — done (pending the model key and an interactive run)

Nothing under `/tmp` remains: the throwaway Podman sandbox, its `:8081`
gateway, the `/tmp/opencode/{oshell,podman-os,openshell-*}` trees and a
`dockerd` left running from the 2026-12-11 trial (its deleted binary still
held `:8080`) were removed.

- **Installed.** `scripts/osw-gateway install` fetches the 0.1.12 CLI, gateway
  and Podman driver from the release, verifies them against the published
  SHA-256 lists and installs them under `~/.local`. The system installer was
  not used; the scripted route keeps the gateway unprivileged.
- **Gateway.** `scripts/osw-gateway start` runs the Podman driver on
  `127.0.0.1:8080` with state under `~/.local/share/osw-gateway/`, registered
  as the `local` gateway. `openshell status` reports connected, mTLS,
  0.1.12.
- **Profiles.** 0.1.12 ships **no** built-in provider profiles
  (`provider list-profiles` is empty), so `github` and `openrouter` are
  imported from [`.openshell/providers/`](../.openshell/providers/), copies of
  the upstream 0.1.12 examples. The OpenRouter copy points `binaries` at
  `/opt/opencode/bin/opencode`, the OpenCode 2 binary in this image; upstream's
  `/usr/local/bin/opencode` is a symlink that OpenShell's policy matching
  resolves to that path anyway.
- **Providers.** `my-github` is created from `gh auth token`. `my-model`
  was deleted when the profile moved to OpenCode 2's binary (the provider
  stores the credential *and* the profile revision, so it has to be
  re-created against the new profile). It needs `OPENROUTER_API_KEY`, which
  the host does not have:

  ```bash
  OPENROUTER_API_KEY=… openshell provider create --name my-model --type openrouter --from-existing
  ```

  That error (`no existing local credentials/config found for provider type
  'openrouter'`) means the variable was unset *or empty* for the command; it
  is not a missing profile. A dummy value creates the provider (checked, then
  deleted), so the profile and `--from-existing` lookup are known good.
  `openshell provider create --name my-model --type openrouter --credential
  OPENROUTER_API_KEY` is the same lookup with a clearer error when the
  variable is empty.

- **Doctor.** `osw doctor` checks `profiles` as well as `providers` and reports
  gateway, providers, profiles and `agent.env_from` in one run.
- **Still to do.** Create `my-model`, then run `osw up <branch>` interactively,
  make a trivial change and run `/finish-development` inside the sandbox. The
  push path depends on `my-github` plus the manifest's `git-receive-pack`
  rule; the profile's `api.github.com` access stays read-only, which is enough
  for `gh pr create`.

### 5a. Bugs found on the first real session (fixed)

A session on the durable gateway exposed a chain of `osw` bugs. All are fixed
in `scripts/osw`; the sandbox then seeded, cloned, ran setup and started the
agent.

- **`sandbox exec` had no gateway.** `XDG_CONFIG_HOME` is unset on this host
  (KDE uses `XDG_CONFIG_DIRS`), and `exec_in` passed only the variables that
  were set, so every exec ran without it and the CLI answered "No active
  gateway". `wait_ready` then retried for its full 300s against a sandbox that
  was ready. The exec now always gets `XDG_CONFIG_HOME`, defaulted to
  `~/.config`, where `gateway add` stored the gateway.
- **A failed exec became `sandbox start`.** `start_if_needed` treated any
  non-zero exec as "stopped" and started a sandbox Podman already had running,
  which then sat in `Starting` until restarted. It now starts only when the
  sandbox's phase is not `Ready`.
- **`get_sandbox` confused "provisioning" with "absent".** `sandbox get`
  answers an empty result for a name that is not listed, so `up` took the
  attach path, skipped the seed and waited. It now lists names first, and `up`
  creates the sandbox idempotently from the manifest's image before resuming
  the checkout.
- **Creating without `--from` gives the wrong image.** A bare
  `sandbox create --name …` falls back to `nvcr.io/nvidia/base/ubuntu:24.04`,
  which has no git, node or opencode: the clone failed with "git: command not
  found" and nothing said the image was wrong. The resume create now passes
  the same `--from`/`--policy`/`--env` as `up`.
- **`attach` hid failures.** It discarded the agent's output and always printed
  "sandbox is still running", so an agent that exited at once looked like a
  hang. It now reports the exit code and output, and forwards `TERM` so the
  TUI can draw.
- **`attach` piped the TUI.** `exec_in` ran every command with
  `capture_output=True`, the TTY attach included, so `openshell sandbox exec
  --tty` saw a non-terminal, never went raw, and opencode drew into a pipe:
  it was running (37 threads, no errors, no denies) and nothing reached the
  screen, while Ctrl-C went to `osw` instead of opencode. `osw up` and
  `osw shell` now inherit the terminal (`run(..., inherit_tty=True)`) and
  treat Ctrl-C as a normal exit.
- **The policy named symlinks, not binaries.** opencode starts and then talks
  to `models.opencode.ai` (its model catalogue) and `registry.npmjs.org` (its
  background plugin install). Both were denied: the policy matches the
  kernel-resolved binary, and the rules only listed the symlinks. Fixed by
  listing the resolved path; it no longer applies now the image ships
  OpenCode 2 in `/opt/opencode`, but the rule stands.

### 5b. The sandbox opens a shell, and OpenCode is 2.x

Two changes to the same area, after a working session made them obvious:

- **`osw up` opens a shell, not the agent.** `agent.command` is now
  `["bash", "-l"]`, from `/sandbox/repo`. opencode is just an app on `PATH`
  (`oc`, with `opencode` as an alias) and you start it when you want it. The
  shell and `osw check` no longer share a terminal with a TUI, and nothing
  pretends to "attach" to a running agent. `osw shell <branch> --agent` runs
  the manifest command instead.
- **The image ships OpenCode 2.** `npm install -g opencode-ai` only ever
  installs OpenCode 1; that package's npm `latest` is frozen at **1.19.6**,
  which is why the agent was so old — not a stale image. The image now takes
  `@opencode/cli-linux-<arch>` (pinned `OPENCODE_VERSION=2.5.1`) into
  `/opt/opencode` and installs bun (`BUN_VERSION`) beside it, which OpenCode 2
  uses to fetch models and plugins.
  - **`/opt` had to join `read_only`.** Landlock checks every path component;
    without it every `oc` failed with "Permission denied".
  - `model.binary`, the `opencode_models`/`model_api` binaries and the
    OpenRouter profile now name `/opt/opencode/bin/opencode`; `npm_registry`
    allows `/usr/local/bin/bun`.
  - `my-model` was re-created from the new profile revision and still needs
    `OPENROUTER_API_KEY`.

Verified on the rebuilt image: `oc --version` is `opencode v2.5.1`, bun
1.4.5, git 2.47.3; a fresh sandbox seeds, clones, runs setup, and `oc` opens
the TUI at `/sandbox/repo` with no `DENIED` lines and no errors in its log.
The OpenRouter call itself is still unproven.

Two more findings from the same session:

- **npm's audit POST was denied.** npm's background audit call, `POST
  registry.npmjs.org/-/npm/v1/security/advisories/bulk`, was the last silent
  retry. `access: read-only` expands to GET/HEAD/OPTIONS only, so
  `npm_registry` spells the rules out and adds that one POST (kept: the image
  still has npm).
- **The git credential helper was configured twice.** `gh auth setup-git`
  writes `credential.https://github.com.helper`, and the fallback helper
  `osw` adds used a plain `git config`, which git refuses over multiple values
  ("cannot overwrite multiple values with a single value"). It now uses
  `--replace-all`.

Not durable across reboot: the gateway has no systemd unit yet; run
`scripts/osw-gateway start` after a reboot (item 6 territory, with Redis).

### 6. Redis durability — decided: Redis, durable and started at boot

The trial Redis held the cache in RAM with no volume and nothing started it
after a reboot. Redis stays; S3/MinIO does not replace it (see
[sccache](#sccache) for why). Implemented in `scripts/osw-gateway`:

- `redis` runs `sccache-redis` with `-v sccache-redis-data:/data
  --appendonly yes --appendfsync everysec --maxmemory 2gb
  --maxmemory-policy allkeys-lru`, and recreates the container when those
  flags change (a container keeps the command it was created with).
- `install-units` installs `osw-gateway.service` and `osw-redis.service` as
  `systemd --user` units, enables them, and the gateway wants redis.

Verified on 2026-12-12 against the real gateway, a sandbox and a full
stop/start of both units (everything here except a physical reboot):

- A sandbox reached `host.openshell.internal` (198.18.0.3), `cargo check`
  through `RUSTC_WRAPPER=sccache` took the cache from 5 to 1000 keys, and
  `sccache --show-adv-stats` reported `Cache location redis, name:
  redis://host.openshell.internal:6379` with 0 cache read/write errors. gcc
  preprocess hits were 50%; rust hits were 0 only because the trial's entries
  were gone.
- `systemctl --user stop osw-gateway osw-redis` then `start` brought both back
  with all 1000 keys, and a cold target dir checked in 35.6s.
- A hand-started container with only `--appendonly yes` was recreated with the
  full flags.

Traps found while testing, fixed in `scripts/osw-gateway`:

- `start` forks the gateway and exits, so the unit is `Type=forking`;
  `Type=simple` ran `ExecStop` the moment `start` returned.
- A `Type=oneshot` unit has no process for systemd to stop, so the stop waited
  out `TimeoutStopSec` (90s) and SIGKILLed podman, skipping Redis's clean AOF
  close. The unit now has `ExecStop=podman stop sccache-redis`; the data
  survived the kill, but the unit reported `failed` after 90s.
- `gateway.pid` was trusted without checking it names the gateway. A gateway
  that died without `stop` (crashed, or SIGKILLed by systemd after the stop
  timeout) left a pid that a later process reused, so `start` reported a healthy
  gateway and exited 0. A pid now counts only while
  `/proc/<pid>/cmdline` is the gateway; `start` clears a stale file and `stop`
  never signals a stranger. Repro: write a `sleep`'s pid into `gateway.pid` in a
  throwaway data dir, and `start` came back "already running" with the port
  free.
- Two checkouts of the script shared one data directory, so one could start a
  gateway over another's state and `stop` it. `start` now refuses while a
  gateway for that data directory runs.

Not yet done: a real reboot (only the unit restart stands in for it), and
nothing calls `install-units` automatically; it is a one-off per host, and
again if this checkout moves.

`redis` also takes `--name`, `--volume` and `--port` (the container name in
`osw doctor` is still hard-coded), which is how the drift case was tested
without touching the real cache.

### 7. Teardown and ship

- Test `osw down` with clean and dirty work; test `osw export` then
  `osw down --force`.
- Remove the throwaway gateway, sandboxes and Redis.
- Commit on a branch, update docs for any behavior that changed, and open the
  PR. The version stays a patch bump: `CD` requires a version higher than the
  last tag, and a minor bump is a separate decision from shipping this.

Current files for this work: `openshell.yaml`, `.openshell/agent.Dockerfile`,
`.openshell/providers/`, `scripts/osw`, `scripts/osw-gateway`, this document,
plus the `.gitignore`/`AGENTS.md` entries. The
agent image is `localhost/myapps-agent:dev`; it is built on `rust:1-trixie` for
the Make 4.4.1 workaround, includes sccache 0.15.0, OpenCode 2 (`oc`) and bun.


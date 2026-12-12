# Agent image for the myapps repo.
#
# Built by `osw up` from the `.openshell` context, then passed to
# `openshell sandbox create --from myapps-agent:dev`.
#
# Deliberately absent: Docker/cross, ssh keys, deploy config. Cross-compiling
# and `deploy.sh` stay on the host, outside the sandbox boundary.

FROM rust:1-trixie
# trixie (not bookworm) because GNU Make 4.4.1 is the documented workaround for
# OpenShell issue #4102: the sandbox seccomp filter denies setresuid/setresgid,
# which bookworm's Make 4.3 calls from posix_spawn(RESETIDS). With Make 4.3 every
# recipe fails with "Operation not permitted".

ARG NODE_MAJOR=22

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl git gh jq make pkg-config sqlite3 libssl-dev ripgrep strace procps unzip \
 && curl -fsSL "https://deb.nodesource.com/setup_${NODE_MAJOR}.x" | bash - \
 && apt-get install -y --no-install-recommends nodejs \
 && rm -rf /var/lib/apt/lists/*

# rustfmt/clippy are what `make check` needs.
RUN rustup component add rustfmt clippy

# sccache: shared through a remote Redis backend, one daemon per sandbox.
# Local disk caches must never be shared between sandboxes (sccache docs:
# "multiple concurrent servers will race").
ARG TARGETARCH
ARG SCCACHE_VERSION=0.15.0
RUN set -eu; \
    case "${TARGETARCH:-$(uname -m)}" in \
      amd64|x86_64) arch=x86_64 ;; \
      arm64|aarch64) arch=aarch64 ;; \
      *) echo "unsupported architecture: ${TARGETARCH:-$(uname -m)}" >&2; exit 1 ;; \
    esac; \
    curl -fsSL "https://github.com/mozilla/sccache/releases/download/v${SCCACHE_VERSION}/sccache-v${SCCACHE_VERSION}-${arch}-unknown-linux-musl.tar.gz" \
      | tar -xz --strip-components=1 -C /usr/local/bin \
        "sccache-v${SCCACHE_VERSION}-${arch}-unknown-linux-musl/sccache"; \
    chmod +x /usr/local/bin/sccache; \
    sccache --version

RUN useradd --create-home --uid 1000 --shell /bin/bash sandbox

# Debian's /etc/profile resets PATH for login shells, which is what the agent's
# shell tool and `sandbox exec` use. Put the Rust toolchain back.
RUN printf '%s\n' \
      'export CARGO_HOME=/home/sandbox/.cargo' \
      'export RUSTUP_HOME=/usr/local/rustup' \
      'export PATH=/usr/local/cargo/bin:$PATH' \
      > /etc/profile.d/rust.sh

ENV HOME=/home/sandbox \
    CARGO_HOME=/home/sandbox/.cargo \
    RUSTUP_HOME=/usr/local/rustup \
    PATH=/usr/local/cargo/bin:/home/sandbox/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

# OpenCode 2, as the app image ships it: the per-platform binary from
# @opencode/cli-<os>-<arch>, and bun beside it (it fetches models and plugins
# through bun). Not `npm install opencode-ai`, which only ever carries
# OpenCode 1: that package's npm `latest` is frozen at 1.19.6, and its own
# installer refuses 2.x. The versions are pinned so a rebuild is reproducible;
# bump OPENCODE_VERSION deliberately.
ARG OPENCODE_VERSION=2.5.1
ARG BUN_VERSION=1.4.5

RUN arch="$(uname -m)" \
 && case "$arch" in aarch64) arch=arm64 ;; *) arch=x64 ;; esac \
 && mkdir -p /opt/opencode \
 && curl -fsSL "https://registry.npmjs.org/@opencode/cli-linux-${arch}/-/cli-linux-${arch}-${OPENCODE_VERSION}.tgz" -o /tmp/opencode.tgz \
 && tar xzf /tmp/opencode.tgz -C /opt/opencode --strip-components=1 \
 && rm /tmp/opencode.tgz \
 && ln -s /opt/opencode/bin/opencode /usr/local/bin/oc \
 && ln -s /opt/opencode/bin/opencode /usr/local/bin/opencode

RUN arch="$(uname -m)" \
 && case "$arch" in aarch64) arch=aarch64 ;; *) arch=x64 ;; esac \
 && curl -fsSL "https://github.com/oven-sh/bun/releases/download/bun-v${BUN_VERSION}/bun-linux-${arch}.zip" -o /tmp/bun.zip \
 && unzip -q /tmp/bun.zip -d /tmp/bun \
 && install -m 0755 "/tmp/bun/bun-linux-${arch}/bun" /usr/local/bin/bun \
 && rm -rf /tmp/bun.zip /tmp/bun

RUN mkdir -p /sandbox /home/sandbox/.cargo \
 && chown -R sandbox:sandbox /sandbox /home/sandbox

WORKDIR /sandbox
USER sandbox

CMD ["sleep", "infinity"]

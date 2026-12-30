# syntax=docker/dockerfile:1
# purrclaws in one image: the web page, the server, the two engines (thClaws, omp) and herdr. compose.yaml runs it.
#
#   release     the official release files, each refused unless its checksum is the one written here
#   tools       Ubuntu with the programs an agent uses
#   rust        the server and thClaws' own terminal program, compiled from crates/
#   bun, omp, web, packages, cli     what is made from them, side by side
#   runtime     all of it, the user and the entrypoint: everything but a server
#   server-*    the server on top. SERVER says which one is built and runs: rust, or the old one (bun) to compare with
#
# Nothing is ever cleaned up here: package lists, archives, downloads and compiled parts stay in cache mounts or in a
# stage that is not shipped, so no layer carries them.
ARG SERVER=rust

# ── versions ────────────────────────────────────────────────────────────────────────────────────────────────────────
# A newer one: change the address and the checksum, for both machines. Checksums come from the release itself:
#   bun  SHASUMS256.txt     herdr  https://herdr.dev/latest.json
# omp is not here: docker/omp/bun.lock pins it and everything it depends on. thClaws neither: Cargo.toml names its version
# and Cargo.lock its commit.
FROM scratch AS release-amd64
ADD --checksum=sha256:dcb23a18a1c2fff12d57bcef696dbbb42eb67fde29f43816ecb595459a24c463 https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/bun-linux-x64-baseline.zip /bun.zip
ADD --checksum=sha256:14d9e8bc8b4a9e0118d77c32266f76d461f09b40342eb23752960bd89f59929d https://github.com/herdrdev/herdr/releases/download/v0.9.5/herdr-linux-x86_64 /herdr

FROM scratch AS release-arm64
ADD --checksum=sha256:18656a3bf0ea5641f5796ae4213b75255579a70a0fded2f337933785568cdf84 https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/bun-linux-aarch64.zip /bun.zip
ADD --checksum=sha256:17d7536f2da50859523680ef279dffcac8e4a235f4e46fe8da6c2ec44141897c https://github.com/herdrdev/herdr/releases/download/v0.9.5/herdr-linux-aarch64 /herdr

FROM release-${TARGETARCH} AS release

# ── what an agent finds on the machine (poppler-utils: thClaws reads a PDF with its pdftotext) ─────────────────────
FROM ubuntu:24.04 AS tools
ENV LANG=C.UTF-8
RUN --mount=type=cache,sharing=locked,target=/var/lib/apt/lists --mount=type=cache,sharing=locked,target=/var/cache/apt \
    apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates curl direnv git jq less openssh-client poppler-utils procps python3 ripgrep tzdata unzip

# ── bun: runs omp, the plugins and the command line, and builds the page ────────────────────────────────────────────
FROM tools AS bun
COPY --from=release /bun.zip /dl/bun.zip
RUN unzip -q -j /dl/bun.zip '*/bun' -d /usr/local/bin && ln -s bun /usr/local/bin/bunx && bun --version

# ── omp ─────────────────────────────────────────────────────────────────────────────────────────────────────────────
FROM bun AS omp
WORKDIR /opt/omp
COPY docker/omp/package.json docker/omp/bun.lock ./
RUN --mount=type=cache,target=/root/.bun/install/cache bun install --frozen-lockfile --production

# ── the server and thClaws, in Rust ─────────────────────────────────────────────────────────────────────────────────
# thClaws runs inside the server. The program `thclaws` is for a terminal: the same source, without its desktop window, so
# it needs no GTK and no WebKit. Debian 12 has an older C library than "tools": what is linked here starts there.
FROM rust:1.94-slim-bookworm AS rust
ARG TARGETARCH
# how many crates are compiled at once. Without a number: one more than there are times 2.2 GB of memory, at most one per
# processor. thClaws alone takes 2.9 GB; with three at once a 4 GB machine ran out, with two it built.
ARG JOBS
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY docs/contract docs/contract
COPY crates crates
# touch: compiled parts are kept from build to build, and cargo goes by the time of a file. One that is older than the last
# build (another clone, an older version) would count as compiled already. The empty file is one thClaws' build looks for:
# without it, or with a new date on it, thClaws would be compiled again each time.
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,id=purrclaws-target-$TARGETARCH,sharing=locked,target=/build/target \
    set -eu; find crates docs -type f -exec touch {} +; \
    mkdir -p ~/.config/thclaws; touch -d @0 ~/.config/thclaws/bundled-sso.env; \
    fits=$(awk '/^MemTotal/ { print int($2 / 2200000) + 1 }' /proc/meminfo); [ "$fits" -lt "$(nproc)" ] || fits=$(nproc); \
    cargo build --release --locked --jobs "${JOBS:-$fits}" -p purrclaws --bin purrclaws -p thclaws-core --bin thclaws; \
    mkdir /out; cp target/release/purrclaws target/release/thclaws /out/

# ── the web page ────────────────────────────────────────────────────────────────────────────────────────────────────
FROM bun AS web
WORKDIR /app
COPY package.json bun.lock ./
RUN --mount=type=cache,target=/root/.bun/install/cache bun install --frozen-lockfile
COPY vite.config.ts tsconfig.json ./
COPY scripts/prune-assets.ts scripts/
COPY web web
RUN bun --bun vite build && bun scripts/prune-assets.ts

# ── everything but the server ───────────────────────────────────────────────────────────────────────────────────────
FROM tools AS runtime
COPY --from=rust /out/thclaws /usr/local/bin/thclaws
# 0715 and the group den (990): a program like any other for whoever calls it, but the server starts it with that group to
# run what holds its keys (omp's host, plugins, your `purrbot`), and the group may not read it. Linux shuts the /proc of a
# program its starter cannot read, so no command of an agent looks into those (crates/server/src/core/den.rs)
COPY --from=bun --chown=0:990 --chmod=715 /usr/local/bin/bun /usr/local/bin/bun
COPY --from=omp /opt/omp /opt/omp
COPY docker/omp/settings.yml /opt/omp/settings.yml
COPY --from=release --chmod=755 /herdr /usr/local/bin/herdr
COPY --chmod=755 docker/entrypoint.sh /usr/local/bin/purrclaws-entrypoint
COPY --chmod=755 docker/purrbot.sh /usr/local/bin/purrbot
# the omp host's source, root's: the server runs it from here, not from a folder an agent can write
COPY crates/omp-sdk/host /usr/local/lib/purrclaws/omp-host
# The user is purr, uid 1000; Ubuntu's image has a user "ubuntu" there. The group den is for the server alone: purr is not
# in it, and /var/lib/purrclaws/data is its folder (docs/security.md).
RUN ln -s bun /usr/local/bin/bunx && ln -s /opt/omp/node_modules/.bin/omp /usr/local/bin/omp \
 && userdel --remove ubuntu && useradd --create-home --uid 1000 --shell /bin/bash purr && groupadd --system --gid 990 den \
 && thclaws --version && omp --version && herdr --version
# there is no keychain here, and the image decides which thClaws and omp run. PURRCLAWS_CONTAINER: the server may treat a
# browser at the published port as one at this computer (compose.yaml publishes it on 127.0.0.1 only)
ENV PURRCLAWS_CONTAINER=1 THCLAWS_DISABLE_KEYCHAIN=1 THCLAWS_UPDATE_CHECK=0 PI_CONFIG_FILES=/opt/omp/settings.yml
# bun keeps what it transpiles under the home and runs it from there the next time. Agents write the home, and the server's
# plugins and your own purrbot run on bun
ENV BUN_RUNTIME_TRANSPILER_CACHE_PATH=0
WORKDIR /app
COPY --from=web /app/dist dist
# the team a new install opens with. The first start copies it to ~/charter, in the volume, and that copy counts from then on
COPY charter charter
ENV PURRBOT_CHARTER=/app/charter
EXPOSE 4747
ENTRYPOINT ["purrclaws-entrypoint"]

# ── the server ──────────────────────────────────────────────────────────────────────────────────────────────────────
# the packages without the optional ones: those are Claude Code's own program (280 MB), which purrclaws never runs
FROM bun AS packages
WORKDIR /app
COPY package.json bun.lock tsconfig.json ./
RUN --mount=type=cache,target=/root/.bun/install/cache bun install --frozen-lockfile --production --omit=optional

# the command line, in one file: docker compose exec -u purr purrclaws purrbot help
FROM packages AS cli
COPY bin bin
COPY sdk sdk
COPY server server
RUN bun build bin/purrbot.ts --target=bun --outfile=/out/purrbot

FROM runtime AS server-rust
COPY --from=rust /out/purrclaws /usr/local/bin/purrclaws
COPY --from=cli --chmod=755 /out/purrbot bin/purrbot
COPY package.json ./
COPY plugins plugins
RUN purrclaws --version && bun bin/purrbot --version
# what the entrypoint starts when it is given no other command
ENV PURRCLAWS_SERVER=purrclaws
# glibc gives every thread that meets another one an arena of its own, up to 8 for each core, and keeps what was freed in
# it: after a burst of requests the server held 290 MB, with 8 arenas 120 MB, as fast (docs/bench.md). An agent's commands
# inherit it
ENV MALLOC_ARENA_MAX=8

# ── the old server, on Bun ──────────────────────────────────────────────────────────────────────────────────────────
# The Rust one was written after it. To compare the two: docker compose build --build-arg SERVER=bun
FROM runtime AS server-bun
COPY --from=packages /app/node_modules node_modules
COPY package.json tsconfig.json server.ts ./
COPY bin bin
COPY mcp mcp
COPY plugins plugins
COPY sdk sdk
COPY server server
COPY scripts/prove-engine.ts scripts/
COPY web/src web/src
# what the entrypoint starts when it is given no other command
ENV PURRCLAWS_SERVER="bun /app/server.ts"

# ── the image ───────────────────────────────────────────────────────────────────────────────────────────────────────
FROM server-${SERVER}

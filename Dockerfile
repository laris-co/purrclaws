# syntax=docker/dockerfile:1
# purrclaws in one image: the web page, the server, the two engines (thClaws, omp) and herdr. compose.yaml runs it.
#
#   release     the official release files, each refused unless its checksum is the one written here
#   tools       Ubuntu with the programs an agent uses
#   bun, omp, thclaws, web     what is made from them, side by side
#   runtime     all of it, the user and the entrypoint: everything but a server
#   server-*    the server on top. SERVER says which one is built and runs (bun today)
#
# Nothing is ever cleaned up here: package lists, archives and downloads stay in cache mounts or in a stage that is
# not shipped, so no layer carries them.
ARG SERVER=bun

# ── versions ────────────────────────────────────────────────────────────────────────────────────────────────────────
# A newer one: change the address and the checksum, for both machines. Checksums come from the release itself:
#   thClaws  the .sha256 file beside each archive     bun  SHASUMS256.txt     herdr  https://herdr.dev/latest.json
# omp is not here: docker/omp/bun.lock pins it and everything it depends on.
FROM scratch AS release-amd64
ADD --checksum=sha256:94e4a8c4fd67ded78ec7e1834652f0b60ac8a7f12fe5b47b7974f433ab7d7017 https://github.com/thClaws/thClaws/releases/download/v0.162.0/thclaws-v0.162.0-x86_64-unknown-linux-gnu.tar.gz /thclaws.tar.gz
ADD --checksum=sha256:dcb23a18a1c2fff12d57bcef696dbbb42eb67fde29f43816ecb595459a24c463 https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/bun-linux-x64-baseline.zip /bun.zip
ADD --checksum=sha256:14d9e8bc8b4a9e0118d77c32266f76d461f09b40342eb23752960bd89f59929d https://github.com/herdrdev/herdr/releases/download/v0.9.5/herdr-linux-x86_64 /herdr

FROM scratch AS release-arm64
ADD --checksum=sha256:aee4c1a246f35b9510276df8157ba79267015c93ee8a68ac4671f229fedfb253 https://github.com/thClaws/thClaws/releases/download/v0.162.0/thclaws-v0.162.0-aarch64-unknown-linux-gnu.tar.gz /thclaws.tar.gz
ADD --checksum=sha256:18656a3bf0ea5641f5796ae4213b75255579a70a0fded2f337933785568cdf84 https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/bun-linux-aarch64.zip /bun.zip
ADD --checksum=sha256:17d7536f2da50859523680ef279dffcac8e4a235f4e46fe8da6c2ec44141897c https://github.com/herdrdev/herdr/releases/download/v0.9.5/herdr-linux-aarch64 /herdr

FROM release-${TARGETARCH} AS release

# ── what an agent finds on the machine (poppler-utils: thClaws reads a PDF with its pdftotext) ─────────────────────
FROM ubuntu:24.04 AS tools
ENV LANG=C.UTF-8
RUN --mount=type=cache,sharing=locked,target=/var/lib/apt/lists --mount=type=cache,sharing=locked,target=/var/cache/apt \
    apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates curl direnv git jq less openssh-client poppler-utils procps python3 ripgrep tzdata unzip

# ── bun: runs omp, the plugins and (for now) the server, and builds the page ────────────────────────────────────────
FROM tools AS bun
COPY --from=release /bun.zip /dl/bun.zip
RUN unzip -q -j /dl/bun.zip '*/bun' -d /usr/local/bin && ln -s bun /usr/local/bin/bunx && bun --version

# ── omp ─────────────────────────────────────────────────────────────────────────────────────────────────────────────
FROM bun AS omp
WORKDIR /opt/omp
COPY docker/omp/package.json docker/omp/bun.lock ./
RUN --mount=type=cache,target=/root/.bun/install/cache bun install --frozen-lockfile --production

# ── thClaws ─────────────────────────────────────────────────────────────────────────────────────────────────────────
# The release is the desktop program: it is linked to GTK and WebKit and does not start without them, even where it
# never opens a window. Their packages bring Mesa, LLVM, icon themes and a media stack along: 520 MB. It needs only the
# libraries it is linked to, so those are picked out here, without the ones "tools" has already: 185 MB.
FROM tools AS thclaws
RUN find /usr/lib -name '*.so*' | sort > /had
RUN --mount=type=cache,sharing=locked,target=/var/lib/apt/lists --mount=type=cache,sharing=locked,target=/var/cache/apt \
    apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      libdbus-1-3 libgtk-3-0t64 libsoup-3.0-0 libwebkit2gtk-4.1-0 libxdo3
COPY --from=release /thclaws.tar.gz /dl/thclaws.tar.gz
RUN set -eu; mkdir -p /out/bin /out/lib; tar xzf /dl/thclaws.tar.gz -C /out/bin thclaws; \
    ldd /out/bin/thclaws > /linked; if grep 'not found' /linked; then exit 1; fi; \
    awk '$3 ~ /^\// { print $3 }' /linked | while read -r lib; do \
      real="/usr/lib${lib#*/lib}"; grep -qxF "$real" /had || cp -L "$lib" /out/lib/; done; \
    ls /out/lib | wc -l; du -sh /out/lib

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
COPY --from=thclaws /out/lib /opt/thclaws/lib
COPY --from=thclaws /out/bin/thclaws /usr/local/bin/thclaws
# 0715 and the group den (990): a program like any other for whoever calls it, but the server starts it with that group to
# run what holds its keys (omp's host, plugins, your `purrbot`), and the group may not read it. Linux shuts the /proc of a
# program its starter cannot read, so no command of an agent looks into those (crates/server/src/core/den.rs)
COPY --from=bun --chown=0:990 --chmod=715 /usr/local/bin/bun /usr/local/bin/bun
COPY --from=omp /opt/omp /opt/omp
COPY docker/omp/settings.yml /opt/omp/settings.yml
COPY --from=release --chmod=755 /herdr /usr/local/bin/herdr
COPY --chmod=755 docker/entrypoint.sh /usr/local/bin/purrclaws-entrypoint
COPY --chmod=755 docker/purrbot.sh /usr/local/bin/purrbot
# thClaws' libraries come last in the search order (zz-): a library Ubuntu has is always Ubuntu's own.
# The user is purr, uid 1000; Ubuntu's image has a user "ubuntu" there. The group den is for the server alone: purr is not
# in it, and /var/lib/purrclaws/data is its folder (docs/security.md).
RUN echo /opt/thclaws/lib > /etc/ld.so.conf.d/zz-thclaws.conf && ldconfig \
 && ln -s bun /usr/local/bin/bunx && ln -s /opt/omp/node_modules/.bin/omp /usr/local/bin/omp \
 && userdel --remove ubuntu && useradd --create-home --uid 1000 --shell /bin/bash purr && groupadd --system --gid 990 den \
 && thclaws --version && omp --version && herdr --version
# there is no keychain here, and the image decides which thClaws and omp run
ENV THCLAWS_DISABLE_KEYCHAIN=1 THCLAWS_UPDATE_CHECK=0 PI_CONFIG_FILES=/opt/omp/settings.yml
WORKDIR /app
COPY --from=web /app/dist dist
# the team a new install opens with. The first start copies it to ~/charter, in the volume, and that copy counts from then on
COPY charter charter
ENV PURRBOT_CHARTER=/app/charter
EXPOSE 4747
ENTRYPOINT ["purrclaws-entrypoint"]

# ── the Bun server ──────────────────────────────────────────────────────────────────────────────────────────────────
# its packages without the optional ones: those are Claude Code's own program (280 MB), which purrclaws never runs
FROM bun AS bun-packages
WORKDIR /app
COPY package.json bun.lock ./
RUN --mount=type=cache,target=/root/.bun/install/cache bun install --frozen-lockfile --production --omit=optional

FROM runtime AS server-bun
COPY --from=bun-packages /app/node_modules node_modules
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
# Another server is one more stage above (server-rust: its program and its own PURRCLAWS_SERVER) and SERVER=rust at the top.
FROM server-${SERVER}

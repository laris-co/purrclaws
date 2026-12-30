#!/bin/sh
# For .github/workflows/image.yml: what the Dockerfile's cache mounts keep of cargo, into a file and back. A runner starts
# empty, and docker carries no cache mount from one machine to another.
#   docker/ci-cache.sh take <file.tar.zst>      docker/ci-cache.sh put <file.tar.zst>
set -eu
file=$(realpath "$2")
arch=$(docker version -f '{{.Server.Arch}}')
work=$(mktemp -d)
mounts="--mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/usr/local/cargo/git"
mounts="$mounts --mount=type=cache,id=purrclaws-target-$arch,target=/build/target"
# NOW, and not --no-cache: that one empties cache mounts too
case $1 in
  take)
    docker build --build-arg NOW="$(date)" --output "$work" - <<EOF
FROM ubuntu:24.04 AS kept
ARG NOW
RUN $mounts mkdir /out && tar cf /out/cache.tar -C / --exclude=build/target/release/purrclaws --exclude=build/target/release/thclaws usr/local/cargo build/target
FROM scratch
COPY --from=kept /out/cache.tar /
EOF
    zstd -q -T0 -3 "$work/cache.tar" -o "$file"
    ;;
  put)
    zstd -q -d "$file" -o "$work/cache.tar"
    docker build --build-arg NOW="$(date)" -f - "$work" <<EOF
FROM ubuntu:24.04
ARG NOW
RUN $mounts --mount=type=bind,target=/in tar xf /in/cache.tar -C /
EOF
    ;;
  *)
    echo "take or put" >&2
    exit 2
    ;;
esac
ls -lh "$file"

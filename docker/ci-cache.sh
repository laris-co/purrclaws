#!/bin/sh
# For .github/workflows/image.yml: the Dockerfile's cache mounts of cargo, into a file and back. A runner starts empty, and
# neither compose nor docker carries cache mounts from one machine to another.
#   docker/ci-cache.sh take <file.tar.zst>      docker/ci-cache.sh put <file.tar.zst>
set -eu
file=$(realpath "$2")
arch=$(docker version -f '{{.Server.Arch}}')
work=$(mktemp -d)
mounts="--mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/usr/local/cargo/git \
--mount=type=cache,id=purrclaws-target-$arch,target=/build/target"
case $1 in
  take)
    # what is ours is compiled again anyway
    printf 'FROM ubuntu:24.04 AS kept\nRUN %s mkdir /out && cd / && tar cf /out/cache.tar --exclude=build/target/release/purrclaws --exclude=build/target/release/thclaws usr/local/cargo build/target\nFROM scratch\nCOPY --from=kept /out/cache.tar /\n' "$mounts" |
      docker build --no-cache --output "$work" -
    zstd -q -T0 -3 "$work/cache.tar" -o "$file"
    ;;
  put)
    zstd -q -d "$file" -o "$work/cache.tar"
    printf 'FROM ubuntu:24.04\nRUN %s --mount=type=bind,target=/in tar xf /in/cache.tar -C /\n' "$mounts" | docker build --no-cache -f - "$work"
    ;;
  *) echo "take or put" >&2; exit 2 ;;
esac
ls -lh "$file"

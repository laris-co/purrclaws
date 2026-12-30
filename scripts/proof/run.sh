#!/usr/bin/env bash
# Take proof pictures of a running purrclaws container.
#   scripts/proof/run.sh <container> <scenario.mjs> <out dir>       e.g. scripts/proof/run.sh purrclaws scripts/proof/engines.mjs docs/proof/2
# The browser (Playwright's own image) joins the container's network, so it reaches the server as "this computer". Behind the
# fence (docs/security.md) that is nobody: there it comes in by the pairing link of the container's log.
# LOOK=claude|purple|oracle picks a look, SIZE=390x844 a phone, SCHEME=dark the dark page, LANGUAGE=th the Thai one.
# BOX, ENGINE and PART are for the chat scenarios (chats.sh).
set -euo pipefail
box=${1:?which container} scenario=${2:?which scenario} out=${3:?where to}
here=$(cd "$(dirname "$0")" && pwd)
PW=${PLAYWRIGHT_VERSION:-1.66.1}
cache=${PROOF_CACHE:-$HOME/.cache/purrclaws-proof}
mkdir -p "$out" "$cache"
PAIR=$(docker logs "$box" 2>&1 | sed -n 's/.*[?]pair=//p' | tail -1)
export PAIR
[ -d "$cache/node_modules/playwright" ] || docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -v "$cache:/w" -w /w "mcr.microsoft.com/playwright:v$PW-noble" \
  npm install --silent --no-audit --no-fund "playwright@$PW"
docker run --rm --init --ipc=host -u "$(id -u):$(id -g)" -e HOME=/tmp -e LOOK -e SIZE -e SCHEME -e LANGUAGE -e ONLY -e STRICT -e BASE -e BOX -e ENGINE -e PART -e PAIR \
  --network "container:$box" -v "$cache/node_modules:/proof/node_modules:ro" -v "$here:/proof/s:ro" -v "$(cd "$(dirname "$scenario")" && pwd):/proof/scenario:ro" \
  -v "$(cd "$out" && pwd):/out" -w /proof "mcr.microsoft.com/playwright:v$PW-noble" \
  sh -c "cp s/shot.mjs /tmp/ 2>/dev/null; ln -sfn /proof/node_modules /tmp/node_modules; node /tmp/shot.mjs /proof/scenario/$(basename "$scenario") /out"

#!/bin/sh
# How the container starts. This script runs twice:
#   1. as root, only to hand the model key to the server's user (the key file belongs to whoever made it on the host,
#      so that user may not be able to read it), then it becomes that user for good: no capabilities, no way back;
#   2. as purr (uid 1000), to start the server and to say where to open it once it answers.
# With a command (docker compose run --rm purrclaws <command>) it runs that as purr instead of the server.
# What it says goes to stderr: stdout belongs to the command.
set -eu
secret=/run/secrets/glm_key
key=/run/purrclaws/glm_key # compose.yaml puts /run/purrclaws in memory, so the copy never reaches a disk
port=4747                  # inside the container; PURRCLAWS_PORT is the one on the host
say() { echo "purrclaws: $*" >&2; }

if [ "$(id -u)" = 0 ]; then
  mkdir -p /run/purrclaws
  # The key is the first line that has something in it, without what a paste brings along (spaces, a Windows line end):
  # chats and terminals read this copy, each in its own way, so it holds the key and nothing else.
  why=$( (umask 077 && awk '{ gsub(/^[ \t\r]+|[ \t\r]+$/, "") } $0 != "" { print; exit }' "$secret" > "$key") 2>&1) || true
  if [ -s "$key" ]; then
    chmod 400 "$key" && chown purr:purr "$key" # in this order: once it is purr's, root may not change its mode
  else
    say "no model key${why:+ ($why)}: chats cannot answer yet. On the host, in purrclaws' folder:"
    say "  (umask 077; cat > ${PURRCLAWS_GLM_KEY_ON_HOST:-secrets/glm_key})    # paste the key, press Enter, then Ctrl-D"
    say "  docker compose restart"
  fi
  # a folder of the host in place of the volume may belong to root
  [ "$(stat -c %u /home/purr)" = "$(id -u purr)" ] || chown purr:purr /home/purr
  export HOME=/home/purr USER=purr LOGNAME=purr SHELL=/bin/bash
  exec setpriv --reuid=purr --regid=purr --init-groups --inh-caps=-all --bounding-set=-all --no-new-privs "$0" "$@"
fi

[ -r "$key" ] || key=$secret # started as purr to begin with (docker run --user): the secret itself, if it may be read
export PURRCLAWS_GLM_KEY_FILE="$key" PATH="$HOME/.local/bin:$PATH"
[ $# -eq 0 ] || exec "$@"

# The address, once the server answers. Through the published port nobody is "this computer" for the server, so the
# link carries the pairing token: it signs that browser in and is not needed again there.
announce() {
  # thClaws' own check whether this kernel can hold its shell inside a chat's folder; it goes on without, so say it
  thclaws __confine --selftest > /dev/null 2>&1 ||
    say "note: no Landlock in this computer's kernel, so thClaws' shell can write in all of /home/purr, not only in a chat's folder"
  tries=0
  until curl -fsS -m 2 -o /dev/null "http://127.0.0.1:$port/api/working" 2>/dev/null; do
    tries=$((tries + 1))
    [ "$tries" -lt 240 ] || { say "the server does not answer after a minute: docker compose logs"; return; }
    sleep 0.25
  done
  token=$(curl -fsS -m 5 -X POST -H 'content-type: application/json' -d '{}' "http://127.0.0.1:$port/api/pair" | jq -er .token) ||
    { say "ready, but the server gave no pairing token: docker compose restart"; return; }
  say "ready. Open this link in a browser on this computer: http://127.0.0.1:${PURRCLAWS_PORT:-$port}/?pair=$token"
  [ -z "${PURRBOT_PAIR_BASE:-}" ] || say "from another device: ${PURRBOT_PAIR_BASE%/}/?pair=$token"
}
(announce &) # its own parent is gone at once, so init reaps it, not the server

export PURRBOT_HOST=0.0.0.0
# shellcheck disable=SC2086 # a command line, split on purpose
exec $PURRCLAWS_SERVER

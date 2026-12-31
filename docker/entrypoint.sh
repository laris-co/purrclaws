#!/bin/sh
# How the container starts. This script begins as root and gives that up for good before anything of yours runs:
#   - it reads the model keys (a key file belongs to whoever made it on the host, so the server's user may not be able to
#     read it), shuts the files' folder, and makes the folder that only the server opens (docs/security.md, "Inside the
#     container");
#   - then it is the server, with the keys on its standard input. The server becomes purr (uid 1000) in its first line: no
#     capabilities, no way back. It does that itself, because it keeps one group that nothing it starts gets.
# With a command (docker compose run --rm purrclaws <command>) it runs that as purr instead. `backup` and `restore` are
# commands of its own (README.md).
# What it says goes to stderr: stdout belongs to the command.
set -eu
secret=/run/secrets/glm_key
key=/run/purrclaws/glm_key # only for the old server; compose.yaml puts /run/purrclaws in memory, so it never reaches a disk
own=/var/lib/purrclaws     # a volume; its top folder is root's, so nobody can put another one in place of what is in it
port=4747                  # inside the container; PURRCLAWS_PORT is the one on the host
say() { echo "purrclaws: $*" >&2; }
# The Rust server keeps the den, and takes the key on its standard input: a pipe that is empty once it was read, so no
# command of an agent, which is the same user, finds it in a file. The old one (bun) knows nothing of the den (it gave it to
# every command it starts), and it and its engines read a file
fenced() { [ "${PURRCLAWS_SERVER%% *}" = purrclaws ]; }

if [ "$(id -u)" = 0 ]; then
  case "${1:-}" in
    backup) exec tar cz -C / home/purr var/lib/purrclaws ;;
    restore) exec tar xz -C / ;;
  esac
  mkdir -p /run/purrclaws
  # The mounted file often belongs to uid 1000 on the host, and that is purr in here: shut the folder it is in.
  chmod 700 "${secret%/*}" 2> /dev/null || true
  # The key is the first line that has something in it, without what a paste brings along (spaces, a Windows line end).
  glm=$(awk '{ gsub(/^[ \t\r]+|[ \t\r]+$/, "") } $0 != "" { print; exit }' "$secret" 2> /run/purrclaws/why) || true
  if [ -n "$glm" ]; then
    # in this order: once it is purr's, root may not change its mode
    fenced || { (umask 077 && echo "$glm" > "$key") && chmod 400 "$key" && chown purr:purr "$key"; }
  else
    why=$(cat /run/purrclaws/why)
    say "no model key${why:+ ($why)}: chats cannot answer yet. On the host, in purrclaws' folder:"
    say "  (umask 077; cat > ${PURRCLAWS_GLM_KEY_ON_HOST:-secrets/glm_key})    # paste the key, press Enter, then Ctrl-D"
    say "  docker compose restart"
  fi
  # The keys of other model services (Settings, Engines): a file each, named by the address the key belongs to. They go the
  # same way, behind the GLM key: "<address> <key>".
  others=$(
    for f in "${secret%/*}"/keys/*; do
      case "${f##*/}" in (*[!A-Za-z0-9._-]*) continue ;; esac
      [ ! -f "$f" ] || awk -v at="${f##*/}" '{ gsub(/^[ \t\r]+|[ \t\r]+$/, "") } $0 != "" { if (!/[ \t]/) print at, $0; exit }' "$f"
    done
  ) || true
  # a folder of the host in place of the volume may belong to root
  [ "$(stat -c %u /home/purr)" = "$(id -u purr)" ] || chown purr:purr /home/purr
  export HOME=/home/purr USER=purr LOGNAME=purr SHELL=/bin/bash
  become="setpriv --reuid=purr --regid=purr --init-groups --inh-caps=-all --bounding-set=-all --no-new-privs"
  if [ $# -gt 0 ] || ! fenced; then
    # shellcheck disable=SC2086 # a command line, split on purpose
    exec $become "$0" "$@"
  fi

  # What only the server opens (data), and plugins you add yourself (docs/security.md says why neither is in the home).
  # First whose it is, then its mode: root may change the mode of its own folders only.
  mkdir -p $own/data $own/plugins
  chown root:root $own $own/plugins && chmod 755 $own $own/plugins
  chown root:den $own/data && chmod 770 $own/data
  export PURRCLAWS_USER=purr PURRBOT_DATA_DIR=$own/data PURRCLAWS_OPEN_DIR="$HOME/.config/purrbot"
  export PURRBOT_PLUGIN_DIRS="/app/plugins:$own/plugins" PURRCLAWS_GLM_KEY_FILE=- PURRBOT_HOST=0.0.0.0
  # shellcheck disable=SC2086
  if $become test -r "$secret" || $become ls "${secret%/*}/keys" > /dev/null 2>&1; then
    say "warning: the agents' commands can read the keys' files in ${secret%/*}: that folder could not be closed to them"
  fi
  # shellcheck disable=SC2086
  $become thclaws __confine --selftest < /dev/null > /dev/null 2>&1 ||
    say "note: no Landlock in this computer's kernel, so thClaws' shell can write in all of /home/purr, not only in a chat's folder"
  # the program that gets the key is the image's, looked up before the agents' folder is on the PATH
  server="$(command -v purrclaws)${PURRCLAWS_SERVER#purrclaws}"
  # last: what an agent puts there is found, but never in place of a program the server starts (bun, git, direnv)
  export PATH="$PATH:$HOME/.local/bin"
  # shellcheck disable=SC2086 # a command line, split on purpose. dash hands such a text over in a pipe, never in a file
  exec $server << KEY
$glm
$others
KEY
fi

# ~/.local/bin goes on the PATH last, for what runs from here on. It is the agents' to write and it outlives a restart: a
# program that one of them put there under a name this start uses (purrclaws, curl) would be handed the key
if [ "${PURRCLAWS_GLM_KEY_FILE:-}" != - ]; then
  [ -r "$key" ] || key=$secret # started as purr to begin with (docker run --user): the secret itself, if it may be read
  export PURRCLAWS_GLM_KEY_FILE="$key"
elif [ -r "$secret" ]; then
  say "warning: the agents' commands can read the key's file, $secret: its folder could not be closed to them"
fi
[ $# -eq 0 ] || PATH="$HOME/.local/bin:$PATH" exec "$@"

# The address, once the server answers; the Rust server prints it itself. Through the published port nobody is "this
# computer" for the server, so the link carries the pairing token: it signs that browser in and is not needed again there.
announce() {
  tries=0
  # -q, the first word: no ~/.curlrc. The agents can write one, and this runs while the server is still to read its key
  until curl -q -fsS -m 2 -o /dev/null "http://127.0.0.1:$port/api/working" 2>/dev/null; do
    tries=$((tries + 1))
    [ "$tries" -lt 240 ] || { say "the server does not answer after a minute: docker compose logs"; return; }
    sleep 0.25
  done
  # thClaws' own check whether this kernel can hold its shell inside a chat's folder; it goes on without, so say it.
  # After the server answers, so that it has its key before anything else of this user runs
  thclaws __confine --selftest > /dev/null 2>&1 ||
    say "note: no Landlock in this computer's kernel, so thClaws' shell can write in all of /home/purr, not only in a chat's folder"
  token=$(curl -q -fsS -m 5 -X POST -H 'content-type: application/json' -d '{}' "http://127.0.0.1:$port/api/pair" | jq -er .token) ||
    { say "ready, but the server gave no pairing token: docker compose restart"; return; }
  say "ready. Open this link in a browser on this computer: http://127.0.0.1:${PURRCLAWS_PORT:-$port}/?pair=$token"
  [ -z "${PURRBOT_PAIR_BASE:-}" ] || say "from another device: ${PURRBOT_PAIR_BASE%/}/?pair=$token"
}
(announce < /dev/null &) # its own parent is gone at once, so init reaps it, not the server

export PURRBOT_HOST=0.0.0.0
server=$PURRCLAWS_SERVER
# the program that gets the key is the image's, looked up before the agents' folder is on the PATH
! fenced || server="$(command -v purrclaws)${PURRCLAWS_SERVER#purrclaws}"
export PATH="$HOME/.local/bin:$PATH"
# shellcheck disable=SC2086 # a command line, split on purpose
exec $server

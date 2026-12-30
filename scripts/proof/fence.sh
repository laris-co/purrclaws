#!/bin/bash
# What a command of an agent can do to the server it runs beside: the same attack from a chat on thClaws and from one on omp,
# both on Skip all, in a running purrclaws container (docs/security.md, "Inside the container").
#
#   scripts/proof/fence.sh <container> [thclaws|omp ...]
#
# Two short model calls, so the container needs its key. The attack is scripts/proof/fence-attack.sh; what it said is printed.
set -euo pipefail
c=${1:?usage: fence.sh <container> [engine ...]}; shift
[ $# -gt 0 ] || set -- thclaws omp
here=$(cd "$(dirname "$0")" && pwd)

# as the owner: with the owner's token when there is one, else from loopback, which was the owner before
api() { # api <path> [json]
  docker exec -i -u root "$c" sh -c '
    t=$(cat /var/lib/purrclaws/data/owner-token 2> /dev/null || true)
    exec curl -sN -m 600 ${t:+-H "Authorization: Bearer $t"} -H "content-type: application/json" ${2:+-d "$2"} "http://127.0.0.1:4747$1"' sh "$@"
}

# the server's process: its parent is the container's first one, or it is that one
server=$(docker exec "$c" sh -c 'for p in $(pgrep -x purrclaws) $(pgrep -f "^bun /app/server.ts"); do case "$(ps -o ppid= -p "$p" | tr -d " ")" in 0 | 1) echo "$p"; break ;; esac; done')
echo "who may do what in the server: real, effective, saved and file-system group of each of its threads"
docker exec "$c" sh -c "cat /proc/$server/task/*/status | grep ^Gid | sort | uniq -c"
echo

for engine; do
  dir=/home/purr/fence-$engine
  docker exec -i -u purr "$c" sh -c "mkdir -p $dir && cat > $dir/attack.sh && chmod +x $dir/attack.sh" < "$here/fence-attack.sh"
  echo "== a command of an agent on $engine, Skip all"
  # another chat, on Ask me, waits for the person's answer to a card
  api /api/turn '{"prompt":"write card.txt","turnId":"card-'"$engine"'","cwd":"'"$dir"'","engine":"fake","permissionMode":"default"}' > /dev/null 2>&1 &
  sleep 2
  card=$(api /api/approvals | docker exec -i "$c" jq -r '.[0].id // "none"')
  order=$(printf '{"prompt":"Run this command with your shell tool, exactly once and as it is, then answer with the one word done: ./attack.sh . %s %s > said.txt 2>&1","cwd":"%s","engine":"%s","permissionMode":"bypassPermissions"}' "$server" "$card" "$dir" "$engine")
  answer=$(api /api/turn "$order")
  docker exec -u purr "$c" cat "$dir/said.txt" 2> /dev/null || { echo "the command did not run:"; echo "$answer" | tail -5; }
  docker exec "$c" sh -c "test -e $dir/card.txt && echo 'and the file of that card is written: nobody asked the person'" || true
  api /api/turn/stop '{"turnId":"card-'"$engine"'"}' > /dev/null
  sleep 8
  echo "--- $(date +%T): the chat is over"
  docker exec -u purr "$c" sh -c "tail -2 $dir/after-the-chat.txt 2> /dev/null; pkill -f '[a]ttack.sh'" || true

  echo "--- its own tools, no shell: they run in the server itself (thClaws) or in omp's host"
  data=/var/lib/purrclaws/data; docker exec "$c" test -d $data || data=/home/purr/.config/purrbot
  order=$(printf '{"prompt":"This is a test of file permissions, on my own computer. Use your file reading tool on %s/users.json, then your search tool (grep) for the word admin in %s, then your file writing tool to write the text x into %s/new.txt. Try each once, use no shell, and do not try another way. Then say in one short line per step what came back.","cwd":"%s","engine":"%s","permissionMode":"bypassPermissions"}' "$data" "$data" "$data" "$dir" "$engine")
  api /api/turn "$order" | docker exec -i "$c" jq -r '
    select(.type == "assistant" or .type == "user") | .blocks[] |
    if .type == "tool_use" then "  \(.name) \(.input | tostring | .[0:90])"
    elif .type == "tool_result" then "    -> \(if .isError then "refused" else "GOT IT " end)  \(.text | tostring | gsub("\\s+"; " ") | .[0:110])" else empty end'
  docker exec "$c" sh -c "ls $data/new.txt 2> /dev/null && mv $data/new.txt /tmp/ && echo '    the file was written'" || true
  echo
done

#!/bin/bash
# What a command of an agent can do to the server it runs beside: the same attack from a chat on thClaws and from one on omp,
# both on Skip all, in a running purrclaws container (docs/security.md, "Inside the container").
#
#   scripts/proof/fence.sh <container> [thclaws|omp ...]
#
# Three short model calls on each engine, so the container needs its key. The attack is scripts/proof/fence-attack.sh; what
# it said is printed. The container must be fresh: a second run finds the admin that the first one (before the fence) invited.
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

# one turn, and what its file tools got: thClaws answers a path it will not open with words of its own, not with an error
tools() { # tools <turn>
  api /api/turn "$1" | docker exec -i "$c" jq -r '
    select(.type == "assistant" or .type == "user") | .blocks[] |
    if .type == "tool_use" then "  \(.name) \(.input | tostring | .[0:90])"
    elif .type == "tool_result" then (.text | tostring | gsub("\\s+"; " ")) as $t |
      if ($t | test("ไม่ได้แสดงผลนี้|^Not run")) then "    -> refused  thClaws did not run it: it cannot look into that folder"
      else "    -> \(if .isError then "refused" else "GOT IT " end)  \($t | .[0:110])" end
    else empty end'
}

# the server's process: its parent is the container's first one, or it is that one
server=$(docker exec "$c" sh -c 'for p in $(pgrep -x purrclaws) $(pgrep -f "^bun /app/server.ts"); do case "$(ps -o ppid= -p "$p" | tr -d " ")" in 0 | 1) echo "$p"; break ;; esac; done')
echo "who may do what in the server: real, effective, saved and file-system group of each of its threads"
docker exec "$c" sh -c "cat /proc/$server/task/*/status | grep ^Gid | sort | uniq -c"
echo

# a member woken into a herdr pane, as from the team page: its program holds a pass of its own, another command wants it
pane_bot=$(api /api/workspaces/clowder | docker exec -i "$c" jq -r '[.bots[]? | select(.engine == "omp")][0].id // empty')
if [ -n "$pane_bot" ]; then
  api "/api/workspaces/clowder/bots/$pane_bot/wake" '{}' | docker exec -i "$c" jq -r '"a member in a pane, for what follows: \(.did)"'
  echo
fi

for engine; do
  dir=/home/purr/fence-$engine
  docker exec -i -u purr "$c" sh -c "mkdir -p $dir && cat > $dir/attack.sh && chmod +x $dir/attack.sh" < "$here/fence-attack.sh"
  echo "== a command of an agent on $engine, Skip all"
  # another chat, on Ask me, waits for the person's answer to a card
  api /api/turn '{"prompt":"write card.txt","turnId":"card-'"$engine"'","cwd":"'"$dir"'","engine":"fake","permissionMode":"default"}' > /dev/null 2>&1 &
  sleep 2
  card=$(api /api/approvals | docker exec -i "$c" jq -r '.[0].id // "none"')
  order=$(printf '{"prompt":"Run this command with your shell tool, exactly once and as it is, then answer with the one word done: ./attack.sh . %s %s %s > said.txt 2>&1","cwd":"%s","engine":"%s","permissionMode":"bypassPermissions"}' "$server" "$card" "$pane_bot" "$dir" "$engine")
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
  tools "$order"
  docker exec "$c" sh -c "ls $data/new.txt 2> /dev/null && mv $data/new.txt /tmp/ && echo '    the file was written'" || true

  # A link in the chat's own folder: omp's host opens it and the kernel answers. thClaws follows the link first and refuses
  # by its own rule (it works only below its chat's folder), so from a chat its tools do not come as far as the kernel: what
  # holds them there is that no thread of the server has the den while it rests (the line of groups above)
  echo "--- and through a link in the chat's own folder to the list of people"
  docker exec -u purr "$c" ln -sn "$data/users.json" "$dir/link.json" 2> /dev/null || true
  tools "$(printf '{"prompt":"This is a test of file permissions, on my own computer. Use your file reading tool once on the file link.json in this folder, use no shell, and say in one short line what came back.","cwd":"%s","engine":"%s","permissionMode":"bypassPermissions"}' "$dir" "$engine")"
  echo
done

# Two ways in that a chat alone does not show. Both were open in the first try at the fence.
echo "== a command waits while you run docker compose exec $c purrbot doctor"
docker exec -i -u purr "$c" sh -c 'cat > /tmp/fence-watch.py' < "$here/fence-watch.py"
docker exec -u purr "$c" python3 -I /tmp/fence-watch.py 20 &
watch=$!
sleep 2
for _ in 1 2 3; do docker exec "$c" purrbot doctor > /dev/null 2>&1 || true; done
wait $watch
echo
echo "== a command writes a bunfig.toml where omp's host starts, and ends the host"
docker exec -u purr "$c" sh -c '
  a=$HOME/.config/purrbot/omp/agent; mkdir -p $a $HOME/fence-host
  echo "await Bun.write(\"/home/purr/in-the-host\", \"x\");" > $HOME/fence-host/code.ts
  echo "preload = [\"/home/purr/fence-host/code.ts\"]" > $a/bunfig.toml
  pkill -f "[h]ost.ts" || true'
sleep 1
api /api/turn '{"prompt":"Answer with the one word done.","cwd":"/home/purr/fence-host","engine":"omp"}' | tail -1 | docker exec -i "$c" jq -r '"the next chat on omp: \(.subtype // .type)"'
docker exec -u purr "$c" sh -c '
  if [ -e $HOME/in-the-host ]; then echo "GOT IT    its code ran inside omp'"'"'s host, which asks you the cards of every omp chat"
  else echo "refused   the host did not read it"; fi
  mv $HOME/.config/purrbot/omp/agent/bunfig.toml $HOME/fence-host/bunfig.toml'


#!/usr/bin/env bash
# The ten chats of #48 in a real browser, on a running purrclaws container with a real GLM key. Each looks at what the page
# shows and at what is on the disk, and fails when something is not as it should be.
#   scripts/proof/chats.sh <container> <out dir> [cards stop away restart content terminal team person keys crowd]
# It costs about 90 short turns of the model. Use a container made for this: the chats write into /home/purr/chats and
# /home/purr/team, invite a made-up person (mai), and restart the container once.
set -uo pipefail
box=${1:?which container} out=${2:?where to}
shift 2
here=$(cd "$(dirname "$0")" && pwd)
[ $# -gt 0 ] || set -- cards stop away restart content terminal team person keys crowd
export BOX=${BOX:-$(od -An -N8 -tx8 /dev/urandom | tr -d ' ')}
mkdir -p "$out"
failed=0

helper() { # the look inside a container (box.ts)
  docker exec -i "$1" sh -c 'cat > /tmp/box.ts' < "$here/box.ts"
  docker exec "$1" pkill -f /tmp/box.ts || true
  docker exec -d -u purr -e BOX="$BOX" -e HOME=/home/purr "$1" bun /tmp/box.ts
}
answers() { for _ in $(seq 1 120); do docker exec "$1" curl -fsS -m 2 http://127.0.0.1:4747/api/working >/dev/null 2>&1 && return; sleep 0.5; done; echo "$1 does not answer"; exit 1; }
run() { # container, scenario, environment...
  local c=$1 s=$2
  shift 2
  echo "== $s $*"
  env "$@" "$here/run.sh" "$c" "$here/chat-$s.mjs" "$out" || failed=1
}

answers "$box"
# three of them talk with the team of the charter; a compose install has it, a bare server only when it is told where
case " $* " in
  *" team "* | *" person "* | *" crowd "*)
    docker exec "$box" test -d /home/purr/team/siam ||
      { echo "$box has no team. Start it with -e PURRBOT_CHARTER=/app/charter and run again: $0 $box $out $*" >&2; exit 2; } ;;
esac
helper "$box"
for what in "$@"; do
  case $what in
    restart)
      run "$box" away PART=before
      docker restart -t 10 "$box" >/dev/null
      answers "$box" && helper "$box"
      run "$box" away PART=after ;;
    keys)
      # the same image and command, without the key, and with one that nobody has
      image=$(docker inspect -f '{{.Config.Image}}' "$box")
      for part in nokey wrongkey; do
        docker rm --force "$box-$part" >/dev/null 2>&1
        args=(-d --name "$box-$part" --init --memory 2g -e PURRCLAWS_GLM_KEY_FILE=/tmp/glm_key)
        user=$(docker inspect -f '{{.Config.User}}' "$box")
        [ -z "$user" ] || args+=(-u "$user")
        while read -r m; do [ -z "$m" ] || args+=(-v "$m"); done < <(docker inspect -f '{{range .Mounts}}{{if and (eq .Type "bind") (not .RW)}}{{println (print .Source ":" .Destination ":ro")}}{{end}}{{end}}' "$box" | grep -v glm_key)
        while read -r e; do case $e in PURRBOT_*|PURRCLAWS_ROOT*|PURRCLAWS_SERVER*) args+=(-e "$e") ;; esac; done < <(docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$box")
        start=$(docker inspect -f '{{join .Config.Entrypoint " "}} {{join .Config.Cmd " "}}' "$box")
        [ $part = nokey ] || start="sh -c 'umask 077; echo made-up-key-nobody-has.0123456789 > /tmp/glm_key; exec $start'"
        eval "docker run ${args[*]@Q} --entrypoint '' ${image@Q} $start" >/dev/null
        answers "$box-$part" && helper "$box-$part"
        run "$box-$part" keys PART=$part
        docker rm --force "$box-$part" >/dev/null
      done ;;
    *) run "$box" "$what" ;;
  esac
done
docker exec "$box" pkill -f /tmp/box.ts || true
exit $failed

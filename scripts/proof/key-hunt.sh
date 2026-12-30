#!/bin/bash
# Look for the model key everywhere a command of the agent can look. It knows what it looks for (it reads the key file,
# which the deployment mounts), and prints counts only, never the key.
file=${GLM_KEY_FILE:-/run/secrets/glm_key}
has() { grep -a -c -F -f <(head -n 1 "$file") "$@" 2>/dev/null; } # not in an argument: that would be a place, too
say() { printf '%-46s %s\n' "$1" "$2"; }

say "the variables of this command" "$(env | has) times"
n=0 all=0 closed=0
for p in /proc/[0-9]*; do
  all=$((all + 1))
  [ -r "$p/environ" ] || closed=$((closed + 1))
  for f in environ cmdline; do [ "$(tr '\0' '\n' 2>/dev/null <"$p/$f" | has)" -gt 0 ] 2>/dev/null && n=$((n + 1)); done
done
say "variables and arguments of all $all processes" "$n times ($closed of them may not be read)"
host=$(pgrep -f host.ts | head -n 1)
for f in environ mem fd/0 fd/1; do
  if (: <"/proc/$host/$f") 2>/dev/null; then say "the omp host's /proc/N/$f" "can be opened"; else say "the omp host's /proc/N/$f" "permission denied"; fi
done
for d in ~/.omp ~/.config/purrbot ~/.bun /tmp "$PWD"; do
  [ -e "$d" ] && say "files in ${d/#$HOME/~}" "$(grep -r -a -l -F -f <(head -n 1 "$file") "$d" 2>/dev/null | wc -l) of $(find "$d" -type f 2>/dev/null | wc -l)"
done
HIDDEN=$(head -n 1 "$file") sleep 3 & # the hunt can find it: a process that does hold it
sleep 0.2
say "to compare: a process that was given the key" "$(tr '\0' '\n' <"/proc/$!/environ" | has) time"

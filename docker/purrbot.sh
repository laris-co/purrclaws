#!/bin/sh
# purrbot, the command line (/usr/local/bin/purrbot). Who calls it decides what it may do:
#   - root, which is you with `docker compose exec purrclaws purrbot …`: the owner. The server's own program reads the
#     owner's token, becomes purr for good and only then runs the command line, where no command of an agent can look in
#     (crates/server/src/owner.rs)
#   - a command of an agent: what its pass allows, the hub (docs/security.md)
cli=/app/bin/purrbot
[ -f "$cli" ] || cli=/app/bin/purrbot.ts
if [ "$(id -u)" != 0 ]; then
  # a small program of its own: thClaws' sandbox shows its commands neither /app nor /proc, and bun does not start without
  case "${PURRBOT_TOKEN:-}" in pbh_*) exec purrclaws hub "$@" ;; esac
  exec bun "$cli" "$@"
fi
# an image with the old server: there everybody inside is the owner
command -v purrclaws > /dev/null || exec setpriv --reuid=purr --regid=purr --init-groups --no-new-privs env HOME=/home/purr bun "$cli" "$@"
# no .env and no bunfig.toml of the folder this is called in: an agent may have written them. --no-install: a package
# that is not in the bundle would be taken from the cache in the home, which an agent writes
exec purrclaws as-owner /usr/local/bin/bun --no-env-file --config=/dev/null --no-install "$cli" "$@"

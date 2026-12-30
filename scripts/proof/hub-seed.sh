#!/usr/bin/env bash
# Made-up data for scripts/proof/hub.mjs, to be run inside the container: a shop bot with two worktrees, one talk in each.
#   scripts/proof/hub-seed.sh [engine]        (thclaws; "fake" with PURRCLAWS_FAKE_ENGINE=1 asks no model)
set -euo pipefail
engine=${1:-thclaws} api=http://127.0.0.1:4747 shop=$HOME/Code/shop
g() { git -C "$shop" -c user.name=demo -c user.email=demo@example.com "$@"; }
ask() { # folder, words
  curl -fsSN -m 170 "$api/api/turn" -H 'content-type: application/json' \
    -d "$(printf '{"prompt":"%s","cwd":"%s","workspace":"demo","bot":"shop","engine":"%s"}' "$2" "$1" "$engine")" | tail -1 | cut -c1-200
}
if [ ! -d "$shop/.git" ]; then
  mkdir -p "$shop/pages" && git init -q -b main "$shop"
  printf '# The shop\n\nA login page, a price list, and what is left to do.\n' > "$shop/README.md"
  printf 'wt/\n' > "$shop/.gitignore"
  printf '<button>Sign in</button>\n' > "$shop/pages/login.html"
  g add -A && g commit -qm "The shop's first pages"
  g worktree add -q --track -b login-button wt/login-button main
  g worktree add -q --track -b price-list wt/price-list main
  printf '<button class="big">Sign in</button>\n' > "$shop/wt/login-button/pages/login.html"
  git -C "$shop/wt/login-button" -c user.name=demo -c user.email=demo@example.com commit -qam "A bigger sign-in button"
  printf 'tea 40\ncoffee 55\n' > "$shop/wt/price-list/prices.txt"
fi
mkdir -p "$HOME/.config/purrbot/workspaces"
cat > "$HOME/.config/purrbot/workspaces/demo.json" <<J
{"id":"demo","name":"Demo team","kind":"team","source":{"type":"manual","path":""},"importedAt":"2026-12-01T00:00:00.000Z","teams":[],
 "bots":[{"id":"shop","name":"Shop","title":"Keeps the shop's pages","cwd":"$shop"}]}
J
ask "$shop/wt/login-button" "You made the sign-in button bigger and committed it. It still needs a look on a phone. Say that in one short sentence; use no tools."
ask "$shop/wt/price-list" "Read prices.txt in this folder. Your job here is the price list; cake is not in it yet, because nobody told you its price. Say in one short sentence how far you are."
ask "$shop" "You are the main session of the shop's repository. Your worktrees report to you, you sum up for Nat. Answer with one word: ready"

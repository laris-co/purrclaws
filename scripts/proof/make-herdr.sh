#!/usr/bin/env bash
# Made-up folders, a team and a herdr session with thClaws, omp and a shell in it, for the pictures of herdr's pages.
# Runs inside the app's container, as its user; herdr must be on the PATH (it is not in the image).
set -euo pipefail
G=(git -c user.email=test@example.invalid -c user.name=test)
repo() {
  mkdir -p "$1" && cd "$1" && "${G[@]}" init -q -b main && printf '%s\n' "$2" > README.md && "${G[@]}" add . && "${G[@]}" commit -qm first
}
repo ~/work/shop "A small coffee shop's web page."
"${G[@]}" worktree add -q -b new-prices ../shop.new-prices
"${G[@]}" worktree add -q -b old-idea ../shop.old-idea
echo "- latte 65" > ../shop.new-prices/menu.md
repo ~/work/stock "What is in the store room: beans 12 kg, milk 30 l."
for m in mali krit bua; do repo ~/team/$m "Home of $m."; done
printf '# Mali\n\nYou are Mali. You answer in one short line.\n' > ~/team/mali/AGENTS.md

mkdir -p ~/.config/purrbot/workspaces
python3 - <<'P' > ~/.config/purrbot/workspaces/cafe.json
import json, os
home = os.path.expanduser("~")
bot = lambda id, name, title, engine, **more: {"id": id, "name": name, "title": title, "engine": engine, "cwd": f"{home}/team/{id}", "session": "cafe", **more}
print(json.dumps({"id": "cafe", "name": "Cafe", "kind": "team", "source": {"type": "charter", "path": ""}, "importedAt": "2026-12-30T00:00:00.000Z", "teams": [{"name": "Cafe"}],
  "bots": [bot("mali", "Mali", "Looks after the menu", "thclaws", chief=True), bot("krit", "Krit", "Counts what it costs", "omp"), bot("bua", "Bua", "Writes the signs", "omp")]}))
P

S=(herdr --session cafe)
HERDR_ENV= nohup "${S[@]}" server > /dev/null 2>&1 &
for _ in $(seq 40); do "${S[@]}" workspace list > /dev/null 2>&1 && break; sleep 0.25; done
space() { "${S[@]}" workspace create --cwd "$1" --label "$2" --no-focus | jq -r .result.root_pane.pane_id; }
KEY='ZAI_API_KEY="$(cat /run/secrets/glm_key)"'
a=$(space ~/work/shop shop)
"${S[@]}" pane run "$a" "$KEY thclaws --cli --permission-mode ask" > /dev/null
b=$(space ~/work/shop.new-prices new-prices)
"${S[@]}" pane run "$b" "$KEY omp --model zai/glm-5.4 --approval-mode always-ask 'Run the shell command: touch price-list.md'" > /dev/null
c=$(space ~/work/stock stock)
"${S[@]}" pane run "$c" "while :; do date; sleep 5; done" > /dev/null
"${S[@]}" workspace list | jq -r '.result.workspaces[] | "\(.workspace_id) \(.label)"'

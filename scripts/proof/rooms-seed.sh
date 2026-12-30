# The team "cafe" for scripts/proof/rooms.mjs: two bots, a folder each with a file to read. Run it inside the container.
set -e
mkdir -p "$HOME/cafe/mali" "$HOME/cafe/krit" "$HOME/.config/purrbot/workspaces"
printf 'menu\ntea 40\ncoffee 55\ncake 65\n' > "$HOME/cafe/mali/menu.md"
printf 'what one costs us\ntea 8\ncoffee 20\ncake 70\n' > "$HOME/cafe/krit/costs.md"
cat > "$HOME/.config/purrbot/workspaces/cafe.json" <<JSON
{"id":"cafe","name":"Cafe","kind":"team","source":{"type":"manual","path":""},"importedAt":"2026-12-01T00:00:00.000Z","teams":[],
 "bots":[{"id":"mali","name":"Mali","title":"Sells","cwd":"$HOME/cafe/mali"},{"id":"krit","name":"Krit","title":"Counts the costs","cwd":"$HOME/cafe/krit"}]}
JSON

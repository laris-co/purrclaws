#!/usr/bin/env bash
# A picture of a real run's output, for a pull request with no page to show.
#   scripts/proof/text.sh "<title>" <output.txt> <picture.png> ["<line under the title>"]
# The text is shown as it is (ANSI colours kept, simple ones), in a terminal frame. Lines that start with "# " are notes.
set -euo pipefail
title=${1:?title} text=${2:?text file} out=${3:?picture.png} sub=${4:-}
PW=${PLAYWRIGHT_VERSION:-1.66.1}
cache=${PROOF_CACHE:-$HOME/.cache/purrclaws-proof}
mkdir -p "$cache" "$(dirname "$out")"
[ -d "$cache/node_modules/playwright" ] || docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -v "$cache:/w" -w /w "mcr.microsoft.com/playwright:v$PW-noble" \
  npm install --silent --no-audit --no-fund "playwright@$PW"
work=$(mktemp -d "$cache/text.XXXXXX")
cp "$text" "$work/in.txt"
printf '%s' "$title" > "$work/title"
printf '%s' "$sub" > "$work/sub"
cat > "$work/go.mjs" <<'JS'
import { readFileSync } from "node:fs";
import { chromium } from "playwright";
const esc = (s) => s.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
const C = { 30: "#6b7280", 31: "#f87171", 32: "#4ade80", 33: "#fbbf24", 34: "#60a5fa", 35: "#c084fc", 36: "#22d3ee", 37: "#e5e7eb", 90: "#9ca3af" };
const line = (l) => {
  if (l.startsWith("# ")) return `<i>${esc(l.slice(2))}</i>`;
  let open = "", out = "";
  for (const part of l.split(/(\x1b\[[0-9;]*m)/)) {
    const m = /^\x1b\[([0-9;]*)m$/.exec(part);
    if (!m) { out += open ? `<span style="${open}">${esc(part)}</span>` : esc(part); continue; }
    open = m[1].split(";").map(Number).reduce((s, n) => (n === 0 ? "" : n === 1 ? s + "font-weight:700;" : C[n] ? s + `color:${C[n]};` : s), open);
  }
  return out || "&nbsp;";
};
const text = readFileSync("/w/in.txt", "utf8").replace(/\s+$/, "");
const html = `<!doctype html><meta charset=utf-8><style>
body{margin:0;background:#0b0f19;font:14px/1.55 "DejaVu Sans Mono","Noto Sans Mono",monospace;color:#d1d5db;width:1180px}
#c{padding:26px 30px 30px}h1{font:600 21px system-ui;color:#f9fafb;margin:0 0 4px}p{font:15px system-ui;color:#9ca3af;margin:0 0 16px}
pre{margin:0;padding:18px 20px;background:#111827;border:1px solid #1f2937;border-radius:12px;white-space:pre-wrap;word-break:break-word}i{color:#93c5fd;font-style:normal}</style>
<div id=c><h1>${esc(readFileSync("/w/title", "utf8"))}</h1><p>${esc(readFileSync("/w/sub", "utf8"))}</p><pre>${text.split("\n").map(line).join("\n")}</pre></div>`;
const b = await chromium.launch();
const p = await b.newPage({ viewport: { width: 1180, height: 400 }, deviceScaleFactor: 2 });
await p.setContent(html);
await p.locator("#c").screenshot({ path: "/w/out.png" });
await b.close();
JS
docker run --rm --init --ipc=host -u "$(id -u):$(id -g)" -e HOME=/tmp --network none -v "$cache/node_modules:/w/node_modules:ro" -v "$work:/w" -w /w \
  "mcr.microsoft.com/playwright:v$PW-noble" node go.mjs
cp "$work/out.png" "$out"
echo "$out"

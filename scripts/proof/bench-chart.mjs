// #33: docs/bench.json as bars, one small chart for each number, each on its own scale.
//   cp docs/bench.json scripts/proof/bench.json && scripts/proof/run.sh <container> scripts/proof/bench-chart.mjs <out>
import { readFileSync } from "node:fs";

const RUST = "#257de0", BUN = "#f47230"; // slots 1 and 2 of a palette that stays apart for colour-blind eyes

export default async ({ page }) => {
  const d = JSON.parse(readFileSync(new URL("./bench.json", import.meta.url), "utf8"));
  const route = (s, name) => s.routes.rows.find((r) => r.name === name).by["200"].p95;
  const charts = [
    ["Start: the first answer", "ms", (s) => s.start.first],
    ["Memory at rest", "MB", (s) => s.memory.rest.all],
    ["Memory in an hour of use, pressed into minutes", "MB", (s) => s.memory.busy.all],
    ["Memory after the 12 routes at 1, 20, 200 at once", "MB", (s) => s.routes.after.all],
    ["Sessions table (1000 rows), 200 at once, p95", "ms", (s) => route(s, "sessions table, 1000 rows")],
    ["A team's rooms, 200 at once, p95", "ms", (s) => route(s, "a team's rooms")],
    ["30 turns at once, all done *", "ms", (s) => s.turns30.ms],
    ["50 terminals: all open", "ms", (s) => s.terminals.ms],
    ["50 terminals: a typed line comes back, p95", "ms", (s) => s.terminals.echoed.p95],
  ];
  const n = (x) => (x >= 100 ? Math.round(x).toLocaleString("en-US") : x >= 10 ? x.toFixed(0) : x.toFixed(1));
  const bar = (who, value, most, colour) =>
    `<div class=row><span class=who>${who}</span><span class=track><i style="width:${Math.max(0.5, (value / most) * 100)}%;background:${colour}"></i></span><b>${n(value)}</b></div>`;
  const panel = ([title, unit, of]) => {
    const r = of(d.rust), b = of(d.bun), most = Math.max(r, b);
    return `<section><h2>${title} <small>${unit}</small></h2>${bar("Rust", r, most, RUST)}${bar("Bun", b, most, BUN)}</section>`;
  };
  await page.setContent(`<!doctype html><meta charset=utf-8><style>
body{margin:0;background:#fff;color:#191919;font:14px/1.45 system-ui,sans-serif;width:1200px}
#c{padding:28px 30px 24px}h1{font-size:22px;margin:0 0 4px}p{margin:0 0 14px;color:#666}
.key{display:flex;gap:20px;margin:0 0 18px;font-weight:600}.key span::before{content:"";display:inline-block;width:12px;height:12px;border-radius:3px;margin-right:7px;background:var(--c)}
.grid{display:grid;grid-template-columns:repeat(3,1fr);gap:26px 34px}
h2{font-size:14px;margin:0 0 8px;min-height:40px}small{color:#666;font-weight:400}
.row{display:grid;grid-template-columns:36px 1fr 58px;align-items:center;gap:8px;margin-bottom:2px}
.who{color:#666;font-size:13px}.track{height:18px;border-left:1px solid #bbb}i{display:block;height:100%;border-radius:0 4px 4px 0}
b{font-variant-numeric:tabular-nums;text-align:right}footer{margin-top:20px;color:#666;font-size:12.5px}
</style><div id=c><h1>The Rust server and the Bun one, same data, same machine (shorter is better)</h1>
<p>2,000 sessions, one talk of 300 MB, 5 teams, 20 rooms; the server on 4 cores of an i5-12600K; scripted engines, no model.</p>
<div class=key><span style="--c:${RUST}">Rust</span><span style="--c:${BUN}">Bun</span></div>
<div class=grid>${charts.map(panel).join("")}</div>
<footer>* Not like for like: the Bun server starts a program for each turn (here a stand-in shell script), the Rust one has its engine inside. Measured ${d.when}; all numbers are in docs/bench.md.</footer></div>`);
  await page.locator("#c").screenshot({ path: "/out/rust-and-bun.png" });
};

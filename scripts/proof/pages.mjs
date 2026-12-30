// Every page of the app in a real browser, on one server: what fails, what reads wrong, and one sheet with all of them.
//   LOOK=classic|purple|claude|oracle  SCHEME=light|dark  SIZE=1360x860|390x844   scripts/proof/run.sh <container> scripts/proof/pages.mjs <out>
// It opens each page, waits until it is quiet, and writes down: errors in the page, requests that failed (4xx that the
// page did not expect, every 5xx), words that should not be on a page (undefined, [object Object], NaN, "not ported"), text
// that is cut off, and names of things this app does not run any more.
import { readFileSync, writeFileSync } from "node:fs";

const PAGES = [
  ["home", "/"], ["new chat", "/new"], ["chats", "/chats"], ["sessions", "/sessions"], ["bots", "/bots"], ["workspaces", "/workspaces"],
  ["team", "/team"], ["live", "/herdr"], ["office", "/office?demo=12"], ["rooms", "/rooms"], ["tasks", "/tasks"], ["data", "/data"],
  ["settings", "/settings"], ["people", "/settings?s=people"], ["plugins", "/plugins"], ["proof", "/proof"], ["pair", "/pair"], ["new bot", "/newbot"],
];
const BAD = [/\bundefined\b/, /\[object Object\]/, /\bNaN\b/, /not ported/i, /Could not \w+/i, /Unexpected token/i, /\bHTTP 5\d\d\b/];
const OLD = [/Claude Code/i, /\bclaude -p\b/, /Agent SDK/i];

export default async ({ page, context, open, api, outDir, base }) => {
  const rows = [];
  let now = null;
  page.on("pageerror", (e) => now?.errors.push(e.message.slice(0, 200)));
  page.on("console", (m) => m.type() === "error" && !/Failed to load resource/.test(m.text()) && now?.errors.push(`console: ${m.text().slice(0, 200)}`));
  page.on("response", (r) => {
    const u = new URL(r.url());
    if (r.status() >= 400 && now) now.requests.push(`${r.status()} ${r.request().method()} ${u.pathname}`);
  });
  // a team and a session of this server, when it has them
  const list = [...PAGES];
  const ws = await api("/api/workspaces");
  const team = Array.isArray(ws) ? (ws.find((w) => w.kind === "team") ?? ws[0]) : null; // the first one is always "This computer"
  if (team) {
    await page.addInitScript((id) => localStorage.setItem("purrbot-workspace", id), team.id);
    const w = team.kind === "team" ? await api(`/api/workspaces/${team.id}`) : null;
    if (w?.bots?.[0]) list.push(["a bot", `/wbot/${w.bots[0].id}`]);
  }
  const s = await api("/api/sessions?limit=1");
  if (Array.isArray(s) && s[0]) list.push(["a session", `/s/${s[0].sessionId}`]);

  for (const [name, hash] of list) {
    now = { name, hash, errors: [], requests: [], words: [], old: [] };
    await open(hash, 400);
    await page.waitForLoadState("networkidle", { timeout: 4000 }).catch(() => {});
    await page.waitForTimeout(500);
    const text = await page.evaluate(() => document.body.innerText);
    now.words = BAD.flatMap((r) => text.match(r)?.[0] ?? []);
    now.old = OLD.flatMap((r) => text.match(r)?.[0] ?? []);
    now.empty = text.trim().length < 40;
    // sideways scrolling of the whole page is a layout fault at any width
    now.wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth > 2);
    now.requests = [...new Set(now.requests)];
    now.errors = [...new Set(now.errors)];
    const file = `${name.replace(/\W+/g, "-")}.png`;
    await page.screenshot({ path: `${outDir}/${file}` });
    now.file = file;
    rows.push(now);
    const bad = [...now.errors, ...now.requests, ...now.words.map((w) => `says "${w}"`), ...(now.empty ? ["the page is empty"] : []), ...(now.wide ? ["scrolls sideways"] : [])];
    console.log(`${bad.length ? "✗" : "✓"} ${name.padEnd(11)} ${bad.join(" · ")}${now.old.length ? `  (old name: ${[...new Set(now.old)].join(", ")})` : ""}`);
  }
  now = null;
  const ok = rows.filter((r) => !r.errors.length && !r.requests.length && !r.words.length && !r.empty && !r.wide).length;
  console.log(`${ok} of ${rows.length} pages are clean`);
  writeFileSync(`${outDir}/pages.json`, JSON.stringify({ base, look: process.env.LOOK || "classic", size: process.env.SIZE, ok, of: rows.length, rows }, null, 1));
  // the sheet: every page small, with its verdict
  const cell = (r) => {
    const bad = r.errors.length || r.requests.length || r.words.length || r.empty || r.wide;
    return `<figure><img src="data:image/png;base64,${readFileSync(`${outDir}/${r.file}`).toString("base64")}"><figcaption class="${bad ? "bad" : "good"}">${bad ? "✗" : "✓"} ${r.name}</figcaption></figure>`;
  };
  const sheet = await context.newPage();
  await sheet.setViewportSize({ width: 1500, height: 900 });
  await sheet.setContent(`<!doctype html><meta charset=utf-8><style>body{margin:0;padding:22px;background:#0f172a;font:15px system-ui;color:#e2e8f0}h1{font-size:20px;margin:0 0 14px}
  .g{display:grid;grid-template-columns:repeat(5,1fr);gap:14px}figure{margin:0;background:#1e293b;border-radius:10px;overflow:hidden}img{width:100%;display:block}figcaption{padding:7px 10px;font-weight:600}.good{color:#4ade80}.bad{color:#f87171}</style>
  <h1>${ok} of ${rows.length} pages clean · ${process.env.LOOK || "classic"} · ${process.env.SCHEME || "light"} · ${process.env.SIZE || ""}</h1><div class=g>${rows.map(cell).join("")}</div>`);
  await sheet.waitForTimeout(400);
  await sheet.screenshot({ path: `${outDir}/sheet.png`, fullPage: true });
  await sheet.close();
};

// Every page of the app in a real browser, on one server: what fails, what reads wrong, and one sheet with all of them.
//   LOOK=classic|purple|claude|oracle  SCHEME=light|dark  SIZE=1360x860|390x844  LANGUAGE=en|th   scripts/proof/run.sh <container> scripts/proof/pages.mjs <out>
// Fill the server first (scripts/proof/fill.ts): an empty page hides its faults. ONLY=rooms,team opens those pages only.
//
// It opens each page, waits until it is quiet, and writes down: errors in the page, requests that failed (4xx that the page did
// not expect, every 5xx), words that should not be on a page (undefined, [object Object], NaN, "not ported"), and names of
// things this app does not run any more. Then it makes the window as tall as the page, so that nothing hides below the edge,
// and looks at every element: text cut off without "…", things past the right edge, a button that lies under something else,
// a button without a name, text too pale to read. The tall picture is <page>-all.png.
import { readFileSync, writeFileSync } from "node:fs";

const look = process.env.LOOK || "classic", scheme = process.env.SCHEME || "light", lang = process.env.LANGUAGE || "en";
const [width, height] = (process.env.SIZE || "1360x860").split("x").map(Number);
const only = process.env.ONLY?.split(",");

const PAGES = [
  ["home", "/"], ["new chat", "/new"], ["new with nobody", "/new?bot="], ["chats", "/chats"], ["sessions", "/sessions"], ["bots", "/bots"], ["workspaces", "/workspaces"],
  ["team", "/team"], ["live", "/herdr"], ["office", "/office"], ["office full", "/office?demo=12"], ["rooms", "/rooms"], ["tasks", "/tasks"], ["data", "/data"],
  ["plugins", "/plugins"], ["proof", "/proof"], ["pair", "/pair"], ["new bot", "/newbot"], ["awakening", "/awaken?name=Mali"],
  ...["engines", "people", "account", "import", "browser", "kept", "hidden"].map((s) => [`settings ${s}`, `/settings?s=${s}`]),
];
const BAD = [/\bundefined\b/, /\[object Object\]/, /\bNaN\b/, /not ported/i, /Could not \w+/i, /Unexpected token/i, /\bHTTP [45]\d\d\b/, /Invalid Date/, /(^|\s)@[a-z]+ (session|bot|repo)/m];
const OLD = [/Claude Code/i, /\bclaude -p\b/, /Agent SDK/i, /purrbot/i];
// files, folders and variables keep the old name on purpose, and so does the command. The first line of a room's brief
// keeps it too: it is how the server and the native apps know a room's session (workspaces/rooms.rs)
const FINE = /\.purrbot(-bots|-users)?\b|(config|cache|share|lib)\/purrbot|\bpurrbot (pair|plugins|command)|คำสั่ง purrbot|PURRBOT_\w+|in the purrbot room "/g;

// runs in the page
function look_at() {
  const out = { cut: [], past: [], under: [], unnamed: [], pale: [] };
  const faded = (e) => {
    let o = 1;
    for (let p = e; p; p = p.parentElement) o *= +getComputedStyle(p).opacity;
    return o;
  };
  const seen = (e) => {
    const r = e.getBoundingClientRect(), s = getComputedStyle(e);
    return e.checkVisibility({ contentVisibilityAuto: true, visibilityProperty: true }) && r.width > 1 && r.height > 1 && s.visibility !== "hidden" && faded(e) > 0.1 && r.bottom > 0 && r.top < innerHeight;
  };
  const name = (e) => (e.innerText || e.getAttribute("aria-label") || e.title || e.placeholder || e.tagName).trim().replace(/\s+/g, " ").slice(0, 50);
  const scrolls = (e) => {
    for (let p = e.parentElement; p; p = p.parentElement) if (/(auto|scroll)/.test(getComputedStyle(p).overflowX) && p.scrollWidth > p.clientWidth + 1) return true;
    return false;
  };
  const own = (e) => [...e.childNodes].filter((n) => n.nodeType === 3 && n.data.trim());
  const canvas = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  const rgba = (c) => {
    canvas.clearRect(0, 0, 1, 1);
    canvas.fillStyle = "#000";
    canvas.fillStyle = c;
    canvas.fillRect(0, 0, 1, 1);
    const d = canvas.getImageData(0, 0, 1, 1).data;
    return [d[0], d[1], d[2], d[3] / 255];
  };
  const over = (a, b) => [0, 1, 2].map((i) => a[i] * a[3] + b[i] * (1 - a[3])).concat(1);
  const ground = (e) => {
    const layers = [];
    for (let p = e; p; p = p.parentElement) {
      const s = getComputedStyle(p);
      if (s.backgroundImage !== "none") return null; // a picture or a gradient: not to be told from here
      const c = rgba(s.backgroundColor);
      if (c[3]) layers.push(c);
      if (c[3] === 1) break;
    }
    return layers.reverse().reduce((under, c) => over(c, under), [255, 255, 255, 1]);
  };
  const lum = (c) => c.slice(0, 3).map((v) => ((v /= 255), v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((n, v, i) => n + v * [0.2126, 0.7152, 0.0722][i], 0);
  // a scene or a dialog over the whole window: what lies under it is not to be reached, and need not be
  const over_all = [...document.querySelectorAll("body *")].findLast((e) => {
    const r = e.getBoundingClientRect();
    return getComputedStyle(e).position === "fixed" && r.width >= innerWidth - 1 && r.height >= innerHeight - 1 && getComputedStyle(e).pointerEvents !== "none" && seen(e);
  });
  for (const e of (over_all ?? document.body).querySelectorAll("*")) {
    if (e.closest("svg,canvas,[aria-hidden=true],.xterm") || !seen(e)) continue;
    const s = getComputedStyle(e), r = e.getBoundingClientRect();
    const texts = own(e);
    if (texts.length) {
      // text that runs out of a box which hides it, and no "…" says so
      const range = document.createRange();
      range.selectNodeContents(e);
      const t = range.getBoundingClientRect();
      let dots = false;
      for (let p = e; p && p !== document.body; p = p.parentElement) {
        const ps = getComputedStyle(p), b = p.getBoundingClientRect();
        if ((dots = ps.textOverflow === "ellipsis" || ps.webkitLineClamp !== "none")) break;
        if (/(auto|scroll)/.test(ps.overflowX + ps.overflowY)) break;
        const x = ps.overflowX === "hidden" && (t.right > b.right + 1.5 || t.left < b.left - 1.5), y = ps.overflowY === "hidden" && t.bottom > b.bottom + 3;
        if (x || y) {
          if (b.width > 2 && b.height > 2) out.cut.push(name(e));
          break;
        }
      }
      if (t.right > innerWidth + 1 && !dots && !scrolls(e)) out.past.push(name(e));
      const g = ground(e);
      // what is on its way in or out, or switched off, may be faint
      if (g && faded(e) > 0.55 && !e.closest(":disabled,[aria-disabled=true]")) {
        const c = rgba(s.color);
        c[3] *= faded(e);
        const [a, b] = [lum(over(c, g)), lum(g)].sort((x, y) => y - x);
        const ratio = (a + 0.05) / (b + 0.05);
        if (ratio < 3) out.pale.push(`${name(e)} (${ratio.toFixed(1)})`);
      }
    }
    if (e.matches("button,a[href],input,select,textarea,[role=button]")) {
      if (!name(e) || name(e) === e.tagName) if (!e.labels?.length && e.type !== "file") out.unnamed.push(e.outerHTML.slice(0, 90));
      if (r.right > innerWidth + 1 && !scrolls(e)) out.past.push(name(e));
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      if (x > 0 && x < innerWidth && y > 0 && y < innerHeight && s.pointerEvents !== "none") {
        const top = document.elementFromPoint(x, y);
        // inside a list that scrolls, what is out of sight is no fault
        const clip = (() => {
          for (let p = e.parentElement; p; p = p.parentElement) {
            const b = p.getBoundingClientRect();
            if (getComputedStyle(p).overflow !== "visible" && (x < b.left || x > b.right || y < b.top || y > b.bottom)) return true;
          }
        })();
        if (top && !clip && !top.closest("[data-toasts]") && !e.contains(top) && !top.contains(e) && !e.labels?.[0]?.contains(top)) out.under.push(`${name(e)} (under ${name(top) || top.tagName})`);
      }
    }
  }
  for (const k in out) out[k] = [...new Set(out[k])].slice(0, 8);
  return out;
}
const SAYS = { cut: "cut off", past: "past the right edge", under: "lies under something", unnamed: "a control without a name", pale: "too pale" };

export default async ({ page, context, open, api, outDir, base }) => {
  const rows = [];
  let now = null;
  page.on("pageerror", (e) => now?.errors.push(e.message.slice(0, 200)));
  page.on("console", (m) => m.type() === "error" && !/Failed to load resource/.test(m.text()) && now?.errors.push(`console: ${m.text().slice(0, 200)}`));
  page.on("response", (r) => {
    const u = new URL(r.url());
    if (r.status() >= 400 && now) now.requests.push(`${r.status()} ${r.request().method()} ${u.pathname}`);
  });
  // a team, its bots and the sessions of this server, when it has them
  let list = [...PAGES];
  const ws = await api("/api/workspaces");
  const team = Array.isArray(ws) ? (ws.find((w) => w.kind === "team") ?? ws[0]) : null; // the first one is always "This computer"
  if (team) {
    const w = team.kind === "team" ? await api(`/api/workspaces/${team.id}`) : null;
    if (w?.bots?.[0]) list.push(["a bot", `/wbot/${w.bots[0].id}`], ["a bot's settings", `/wbot/${w.bots[0].id}?settings=1`]);
    const rooms = await api(`/api/rooms?workspace=${team.id}`);
    const room = Array.isArray(rooms) ? (rooms.find((r) => r.count) ?? rooms[0]) : null;
    if (room) list.push(["a room", `/rooms/${room.id}`]);
  }
  const ss = await api("/api/sessions?limit=200");
  const awake = new Set([].concat(await api("/api/session-states")).map((s) => s.session));
  if (Array.isArray(ss) && ss[0]) {
    list.push(["a session", `/s/${ss[0].sessionId}`]);
    // one that nobody writes: opening its terminal starts its engine there
    const free = ss.find((s) => s.engine === "thclaws" && s.tag && !awake.has(s.sessionId));
    if (free) list.push(["its terminal", `/s/${free.sessionId}?view=terminal`]);
    const other = ss.find((s) => s.engine !== ss[0].engine);
    if (other) list.push([`a session of ${other.engine}`, `/s/${other.sessionId}`]);
    const loose = ss.find((s) => !s.tag && s.cwd);
    if (loose) list.push(["a folder's bot", `/bot/${encodeURIComponent(loose.cwd)}`]);
  }
  if (only) list = list.filter(([n]) => only.some((o) => n.includes(o)));
  await page.addInitScript(
    ([id, scheme, lang]) => {
      if (!location.host) return; // about:blank
      if (id) localStorage.setItem("purrbot-workspace", id);
      localStorage.setItem("purrbot-theme", scheme);
      localStorage.setItem("purrbot-lang", lang);
    },
    [team?.id, scheme, lang],
  );

  await open("/", 300); // a look that is chosen for the first time puts the theme back to its own: once, before the pictures
  for (const [name, hash] of list) {
    now = { name, hash, errors: [], requests: [], words: [], old: [] };
    await page.setViewportSize({ width, height });
    await page.goto("about:blank"); // each page as somebody finds it who opens its address
    await open(hash, 400);
    await page.waitForLoadState("networkidle", { timeout: 4000 }).catch(() => {});
    await page.waitForTimeout(500);
    const text = await page.evaluate(() => [document.title, document.body.innerText, ...[...document.querySelectorAll("[title],[aria-label],[placeholder]")].flatMap((e) => ["title", "aria-label", "placeholder"].map((a) => e.getAttribute(a) ?? ""))].join("\n"));
    const main = await page.evaluate(() => (document.querySelector("main") ?? document.body).innerText);
    const talk = await page.evaluate(() => [...document.querySelectorAll(".md, [data-said]")].map((e) => e.innerText).join("\n")); // what was said in a chat is nobody's label
    now.words = BAD.flatMap((r) => text.match(r)?.[0].trim() ?? []);
    const said = new Set(talk.split("\n"));
    const ours = text.split("\n").filter((l) => !said.has(l)).join("\n").replace(FINE, "");
    now.old = OLD.flatMap((r) => ours.match(r)?.[0] ?? []);
    now.empty = main.trim().length < 40 && !(await page.locator("canvas").count());
    // sideways scrolling of the whole page is a layout fault at any width
    now.wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth > 2);
    const file = `${name.replace(/\W+/g, "-")}.png`;
    await page.screenshot({ path: `${outDir}/${file}` });
    // the whole of it: the window as tall as its longest list, at most four screens
    const more = await page.evaluate(() => Math.max(0, ...[...document.querySelectorAll("main *")].filter((e) => /(auto|scroll)/.test(getComputedStyle(e).overflowY)).map((e) => e.scrollHeight - e.clientHeight)));
    if (more > 2) {
      await page.setViewportSize({ width, height: Math.min(height * 4, height + more) });
      await page.waitForTimeout(350);
      await page.screenshot({ path: `${outDir}/${file.replace(".png", "-all.png")}` });
    }
    now.layout = await page.evaluate(look_at);
    now.requests = [...new Set(now.requests)];
    now.errors = [...new Set(now.errors)];
    now.file = file;
    now.bad = [
      ...now.errors, ...now.requests, ...now.words.map((w) => `says "${w}"`), ...(now.empty ? ["the page is empty"] : []), ...(now.wide ? ["scrolls sideways"] : []),
      ...[...new Set(now.old)].map((w) => `old name: ${w}`),
      ...Object.entries(now.layout).flatMap(([k, v]) => (v.length ? [`${SAYS[k]}: ${v.join(" | ")}`] : [])),
    ];
    rows.push(now);
    console.log(`${now.bad.length ? "✗" : "✓"} ${name.padEnd(16)} ${now.bad.join(" · ")}`);
  }
  now = null;
  await page.setViewportSize({ width, height });
  const ok = rows.filter((r) => !r.bad.length).length;
  const what = `${look} · ${scheme} · ${width}x${height}${lang === "en" ? "" : ` · ${lang}`}`;
  console.log(`${ok} of ${rows.length} pages are clean · ${what}`);
  writeFileSync(`${outDir}/pages.json`, JSON.stringify({ base, look, scheme, size: `${width}x${height}`, lang, ok, of: rows.length, rows }, null, 1));
  // the sheet: every page small, with its verdict
  const phone = width < 640;
  const cell = (r) =>
    `<figure><img src="data:image/png;base64,${readFileSync(`${outDir}/${r.file}`).toString("base64")}"><figcaption class="${r.bad.length ? "bad" : "good"}">${r.bad.length ? "✗" : "✓"} ${r.name}</figcaption></figure>`;
  const sheet = await context.newPage();
  await sheet.setViewportSize({ width: 1500, height: 900 });
  await sheet.setContent(`<!doctype html><meta charset=utf-8><style>body{margin:0;padding:22px;background:#0f172a;font:15px system-ui;color:#e2e8f0}h1{font-size:20px;margin:0 0 14px}
  .g{display:grid;grid-template-columns:repeat(${phone ? 11 : 6},1fr);gap:14px}figure{margin:0;background:#1e293b;border-radius:10px;overflow:hidden}img{width:100%;display:block}figcaption{padding:7px 10px;font-weight:600;font-size:${phone ? 11 : 14}px}.good{color:#4ade80}.bad{color:#f87171}</style>
  <h1>${ok} of ${rows.length} pages clean · ${what}</h1><div class=g>${rows.map(cell).join("")}</div>`);
  await sheet.waitForTimeout(400);
  await sheet.screenshot({ path: `${outDir}/sheet.png`, fullPage: true, scale: "css" });
  await sheet.close();
  if (ok < rows.length && process.env.STRICT) throw new Error(`${rows.length - ok} pages are not clean`);
};

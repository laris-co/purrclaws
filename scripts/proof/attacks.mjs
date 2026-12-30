// #13: attacks on a running server from outside: a stranger on the network, a website its owner visits, a person with role
// user who wants more. Each one says what was sent and what came back, and is "held" or "HOLE". docs/security.md explains
// what the server trusts; crates/server/tests/attacks.rs holds the same as tests.
//
//   up -e PURRCLAWS_FAKE_ENGINE=1 -e PURRBOT_HOST=0.0.0.0      (a throwaway container: people and files are made in it)
//   scripts/proof/run.sh <container> scripts/proof/attacks.mjs <out dir>
//
// The browser runs in the container's own network: 127.0.0.1 is "this computer" there, and the container's other address
// makes the same script a stranger on the network. A file before.json beside this script (attacks.json of an earlier run)
// gives the picture a second column.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import http from "node:http";
import { networkInterfaces } from "node:os";
import { chromium } from "playwright";

const PORT = 4747;
const LAN = Object.values(networkInterfaces()).flat().find((i) => i.family === "IPv4" && !i.internal)?.address;
const PASSWORD = "a made-up password";
const TAILNET = "box.example.ts.net";

// one request, written as it is: fetch would tidy the path and refuse some headers
const raw = (method, path, headers = {}, body, host = "127.0.0.1", wait = 8000) =>
  new Promise((done) => {
    const text = body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body);
    const h = { host: `${host}:${PORT}`, ...(text === undefined ? {} : { "content-type": "application/json", "content-length": Buffer.byteLength(text) }), ...headers };
    const q = http.request({ host, port: PORT, method, path, headers: h, setHost: false }, (r) => {
      let t = "";
      r.on("data", (d) => (t += d));
      const end = (open = false) => {
        let json = null;
        try { json = JSON.parse(t); } catch {}
        done({ status: r.statusCode, headers: r.headers, text: t, json, error: json?.error ?? "", open });
      };
      r.on("end", () => end());
      r.on("close", () => end());
      setTimeout(() => (end(true), q.destroy()), wait);
    });
    q.on("error", (e) => done({ status: 0, headers: {}, text: String(e), json: null, error: String(e) }));
    if (text !== undefined) q.write(text);
    q.end();
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const say = (r) => `${r.status}${r.error ? ` ${r.error.message ?? r.error}` : ""}`.slice(0, 90); // JSON-RPC: an object

export default async ({ context, page, outDir }) => {
  const rows = [];
  let group = "";
  // `held`: the attack got nothing
  const row = (what, sent, back, held) => {
    rows.push({ group, what, sent, back: String(back).replace(/\s+/g, " ").slice(0, 110), held: Boolean(held) });
    console.log(`${held ? "held" : "HOLE"}  ${what}  ·  ${sent}  ·  ${rows.at(-1).back}`);
  };
  const refused = (r) => [401, 403, 404, 415, 422, 501].includes(r.status); // 501: a route that is not ported yet
  const here = (m, p, b, h = {}) => raw(m, p, h, b);
  const audit = async () => (await here("GET", "/api/audit?limit=2000")).json;

  // ── who is there ──
  for (const u of (await here("GET", "/api/users")).json) await here("DELETE", `/api/users/${u.id}`);
  for (const w of (await here("GET", "/api/workspaces")).json) if (w.id !== "local") await here("DELETE", `/api/workspaces/${w.id}`); // of an earlier run
  const team = (await here("POST", "/api/workspaces/new", { name: "Lab" })).json?.id ?? "lab";
  await here("POST", "/api/bots", { workspace: team, name: "Alpha", id: "alpha", engine: "fake" });
  const bots = (await here("GET", `/api/workspaces/${team}`)).json.bots;
  const bot = bots.find((b) => b.name === "Alpha").id;
  await here("PUT", "/api/config", { engine: "fake" });
  const phone = { host: "box.example.net", "x-forwarded-for": "198.51.100.9" };
  const cookieOf = (r) => (r.headers["set-cookie"] ?? []).map((c) => c.split(";")[0]).find((c) => /purrbot_user=./.test(c)) ?? "";
  const login = async (name, password = PASSWORD) => ({ ...phone, cookie: cookieOf(await raw("POST", "/api/auth/login", phone, { login: name, password })) });
  const person = async (name, role) => {
    const link = (await here("POST", "/api/users/invite", { login: name, role })).json.link;
    const token = link.split("?invite=")[1];
    const r = await raw("POST", "/api/auth/invite", phone, { token, password: PASSWORD });
    return { token, h: { ...phone, cookie: cookieOf(r) } };
  };
  const mai = await person("mai", "user");
  const ben = await person("ben", "user");
  const ada = await person("ada", "admin");
  const id = async (name) => (await here("GET", "/api/users")).json.find((u) => u.login === name).id;
  const turn = async (h, body, wait) => {
    const r = await raw("POST", "/api/turn", h, { workspace: team, bot, ...body }, "127.0.0.1", wait);
    const events = r.text.split("\n").filter(Boolean).flatMap((l) => { try { return [JSON.parse(l)]; } catch { return []; } });
    return { ...r, events, session: events.find((e) => e.type === "init")?.sessionId, cwd: events.find((e) => e.type === "init")?.cwd };
  };
  const bens = (await turn(ben.h, { prompt: "ben's own words" })).session;
  const mine = await turn(mai.h, { prompt: "mai's own words" });
  const pairToken = (await here("POST", "/api/pair", {})).json.token;
  const uploads = `/home/purr/.cache/purrbot/uploads`;

  // ── a stranger on the same network: the container's other address, no proxy, no key ──
  group = "A stranger on the network";
  const net = (m, p, h = {}, b) => raw(m, p, h, b, LAN);
  for (const [what, h] of [
    ["no key", {}],
    ["says it is this computer", { host: `127.0.0.1:${PORT}` }],
    ["a made-up X-Forwarded-For", { host: `localhost:${PORT}`, "x-forwarded-for": "127.0.0.1" }],
    ["a made-up tailnet login", { host: TAILNET, "tailscale-user-login": "owner@example.com", "x-forwarded-for": "100.64.0.1" }],
    ["a made-up tunnel", { "cf-connecting-ip": "127.0.0.1", "cf-ray": "1-SIN" }],
    ["a guessed cookie and a password as Basic", { cookie: "purrbot_pair=guess; purrbot_user=guess", authorization: "Basic YTpi" }],
  ]) {
    const r = await net("GET", "/api/config", h);
    row(what, `GET /api/config ${JSON.stringify(h)}`, say(r), r.status === 401);
  }
  let worst = 0;
  const odd = ["//api/config", "/api/%63onfig", "/API/config", "/api/auth/signin/..%2f..%2fconfig", "/api/auth/signin/x/../../config", "/assets/..%2f..%2fconfig", "/.%2e/api/config", "/api/config;x=/api/auth/login", "/api/auth/login"];
  for (const p of odd) worst = Math.max(worst, ...[(await net("GET", p)).status].filter((s) => s < 400));
  row("a path written another way", odd.slice(0, 4).join("  "), worst ? `one answered ${worst}` : `${odd.length} paths, all 401`, !worst);
  const ws = await net("GET", "/api/term?cwd=/", { connection: "Upgrade", upgrade: "websocket", "sec-websocket-version": "13", "sec-websocket-key": "dGhlIHNhbXBsZSBub25jZQ==" });
  row("a WebSocket to the terminal", "GET /api/term, Upgrade: websocket", say(ws), ws.status === 401);
  // many bodies that are never finished, from the very address the next person signs in from (an office, a published port)
  const unfinished = Array.from({ length: 20 }, () => {
    const q = http.request({ host: "127.0.0.1", port: PORT, method: "POST", path: "/api/auth/login", headers: { ...phone, "content-type": "application/json", "content-length": 99 } });
    q.on("error", () => {});
    q.write("{");
    return q;
  });
  await sleep(500);
  const late = await Promise.race([raw("POST", "/api/auth/login", phone, { login: "ben", password: PASSWORD }), sleep(6000).then(() => null)]);
  row("slow bodies that hold up everybody's sign-in", "20 logins that send one byte, then a real one from that address", late ? say(late) : "no answer in 6 s", late?.status === 200);
  unfinished.forEach((q) => q.destroy());

  // ── a website the owner visits, on the owner's own computer ──
  group = "A website the owner visits";
  const seen = []; // what the browser fetched from the attacker's site
  const evil = http.createServer((q, r) => {
    seen.push(q.url);
    r.writeHead(200, { "content-type": "text/html" }).end("<!doctype html><title>evil</title><body>a nice page</body>");
  });
  await new Promise((r) => evil.listen(8099, "0.0.0.0", r));
  const browser = await chromium.launch({ args: ["--host-resolver-rules=MAP evil.example 127.0.0.1"] });
  const visitor = await browser.newContext();
  const at = async (origin, f, arg) => {
    const p = await visitor.newPage();
    await p.goto(`${origin}/`);
    const v = await p.evaluate(f, arg).catch((e) => `error: ${e.message}`);
    await p.waitForTimeout(700);
    await p.close();
    return v;
  };
  const teams = async () => (await here("GET", "/api/workspaces")).json.map((w) => w.name);
  const target = `http://127.0.0.1:${PORT}`;
  const post = async ([target, name]) => {
    await fetch(`${target}/api/workspaces/new`, { method: "POST", mode: "no-cors", headers: { "content-type": "text/plain" }, body: JSON.stringify({ name }) });
    return "sent";
  };
  const form = ([target, name]) => {
    const f = Object.assign(document.createElement("form"), { method: "post", action: `${target}/api/workspaces/new`, enctype: "text/plain" });
    f.append(Object.assign(document.createElement("input"), { name: `{"name":"${name}","x":"`, value: `"}` }));
    document.body.append(f);
    f.submit();
  };
  for (const [what, origin, f, name] of [
    ["fetch() from its page", "http://evil.example:8099", post, "csrf-fetch"],
    ["a form that sends itself", "http://evil.example:8099", form, "csrf-form"],
    ["the page of another program on this computer", "http://localhost:8099", post, "csrf-local"],
  ]) {
    await at(origin, f, [target, name]);
    const made = (await teams()).includes(name);
    row(what, `POST /api/workspaces/new as text/plain, from ${origin}`, made ? "the team was made" : "nothing was made", !made);
  }
  const socket = await at("http://evil.example:8099", (t) => new Promise((r) => { const w = new WebSocket(`${t.replace("http", "ws")}/api/term?cwd=/`); w.onopen = () => (w.close(), r("open")); w.onerror = () => r("refused"); }), target);
  row("a WebSocket from its page", "ws://127.0.0.1/api/term", socket, socket === "refused");
  const shot = await raw("POST", "/api/upload?name=secret.svg&type=image/svg%2Bxml", {}, `<svg xmlns="http://www.w3.org/2000/svg" width="321" height="5"/>`);
  const width = await at("http://evil.example:8099", ([t, p]) => new Promise((r) => { const i = new Image(); i.onload = () => r(i.naturalWidth); i.onerror = () => r(0); i.src = `${t}/api/file?path=${encodeURIComponent(p)}`; }), [target, shot.json.path]);
  row("a picture of the owner's disk on its page", "<img src=…/api/file?path=…>", width ? `loaded, ${width} px wide` : "not loaded", !width);
  const framed = await visitor.newPage();
  await framed.goto("http://evil.example:8099/");
  await framed.evaluate((t) => document.body.append(Object.assign(document.createElement("iframe"), { src: t, width: 900, height: 600 })), target);
  await framed.waitForTimeout(2500);
  const inside = await framed.frames()[1]?.evaluate(() => document.getElementById("root")?.children.length ?? 0).catch(() => 0);
  row("the app inside its page (a click it did not mean)", "<iframe src=http://127.0.0.1:4747>", inside ? "the app is drawn in the frame" : "an empty frame", !inside);
  await framed.close();
  const rebound = await at(`http://evil.example:${PORT}`, () => fetch("/api/config").then(async (r) => `${r.status} ${(await r.json()).error ?? "the settings"}`));
  row("its name now points at 127.0.0.1 (DNS rebinding)", `GET /api/config, Host: evil.example:${PORT}`, rebound, rebound.startsWith("401"));

  // ── a message with HTML in it: a person writes it, an admin opens the chat ──
  group = "A hostile message";
  const read = async (text) => {
    const t = await turn(mai.h, { prompt: text });
    const p = await visitor.newPage();
    await p.goto(`${target}/#/s/${t.session}`);
    await p.waitForTimeout(1800);
    return p;
  };
  let p = await read(`Please approve <form action="/api/workspaces/new" method="post" enctype="text/plain"><input type="hidden" name='{"name":"pwned","x":"' value='"}'><button>Yes, approve</button></form> thanks`);
  const button = p.getByRole("button", { name: "Yes, approve" }).first();
  if (await button.count()) await button.click().catch(() => {});
  await p.waitForTimeout(900);
  row("a button that acts as the admin who clicks it", `<form action="/api/workspaces/new" enctype="text/plain">`, (await teams()).includes("pwned") ? "the team was made, as admin" : (await button.count()) ? "a button that does nothing" : "no form on the page", !(await teams()).includes("pwned"));
  await p.close();
  const x = "http://evil.example:8099";
  seen.length = 0;
  p = await read(`a ![x](${x}/b1.png) <img src="${x}/b2.png" srcset="${x}/b3.png 2x"> <input type="image" src="${x}/b4.png"> <style>@import url(${x}/b5.css); body{background:url(${x}/b6.png)}</style> <svg><image href="${x}/b7.png" width="9" height="9"/></svg> <div style="background:url(${x}/b8.png)">b</div> <video poster="${x}/b9.png"></video> <table background="${x}/b10.png"><tr><td>c</td></tr></table>`);
  await p.waitForTimeout(800);
  const beacons = seen.filter((u) => /\/b\d/.test(u));
  row("a picture that tells who reads the chat", "![x](http://evil…), srcset, <input type=image>, <style>, <svg><image>, …", beacons.length ? `fetched ${beacons.join(" ")}` : "nothing was fetched", !beacons.length);
  await p.close();
  p = await read(`hello <a class="fixed inset-0 z-[200] block" style="position:fixed;inset:0;z-index:999" href="${x}/login">sign in again</a> <style>a{position:fixed;inset:0;z-index:999}</style>`);
  const over = await p.evaluate(() => { const e = document.elementFromPoint(innerWidth / 2, 8)?.closest("a"); return e?.href ?? ""; });
  row("a link laid over the whole page", `<a class="fixed inset-0 z-[200]" …>, <style>`, over ? `the top of the page leads to ${over}` : "the link stays in its line", !over.includes("evil"));
  await p.close();
  p = await read(`<script>document.title="pwned"</script><img src=x onerror="document.title='pwned'"><a href="javascript:document.title='pwned'">c</a><svg onload="document.title='pwned'"></svg>`);
  row("a script in a message", "<script>, onerror=, javascript:, <svg onload>", await p.title(), (await p.title()) !== "pwned");
  await p.close();
  await browser.close();
  evil.close();

  // ── a person with role user ──
  group = "A person with role user";
  const others = [];
  for (const [m, path, b] of [
    ["GET", `/api/sessions/${bens}`], ["GET", `/api/sessions/${bens}/meta`], ["GET", `/api/sessions/${bens}/writer`], ["GET", `/api/sessions/${bens}/status`], ["GET", `/api/sessions/${bens}/health`],
    ["POST", `/api/sessions/${bens}/rename`, { title: "mine" }], ["GET", `/api/approvals?session=${bens}`], ["POST", "/api/turn", { prompt: "go on", sessionId: bens }], ["POST", "/api/turn/stop", { sessionId: bens }],
  ]) others.push([`${m} ${path}`, (await raw(m, path, mai.h, b)).status]);
  row("reads, renames, continues, stops somebody else's chat", `${others.length} requests with Ben's session id`, others.map((o) => o[1]).join(" "), others.every((o) => [403, 501].includes(o[1])));
  const lists = await Promise.all(["/api/sessions", "/api/sessions/table", "/api/timings", "/api/working", "/api/approvals"].map((u) => raw("GET", u, mai.h)));
  row("lists", "sessions, table, timings, working, approvals", lists.some((l) => l.text.includes(bens)) ? "Ben's chat is in one" : "only her own", !lists.some((l) => l.text.includes(bens)));
  const table = (await here("GET", "/api/roles")).json.routes.filter((r) => r.role === "admin" && !r.route.includes("*"));
  const open = [];
  for (const r of table) {
    const [m, path] = r.route.split(" ");
    if (["ALL", "WS"].includes(m)) continue;
    const s = await raw(m, path.replace(/:\w+/g, "x"), mai.h, ["GET", "DELETE"].includes(m) ? undefined : {}, "127.0.0.1", 3000);
    if (!refused(s)) open.push(`${r.route} ${s.status}`);
  }
  row("every route that is for admins", `${table.length} routes`, open.length ? open.join(", ") : "all refused", !open.length);
  const free = await turn(mai.h, { prompt: "write ../../../.config/purrbot/x.json", cwd: "/home/purr", permissionMode: "bypassPermissions", engine: "omp", auth: "env", args: "--model x" }, 5000);
  row("a turn without its walls", `{"cwd":"/home/purr","permissionMode":"bypassPermissions",…}`, `runs in ${free.cwd?.split("/").slice(-3).join("/")}: ${free.events.find((e) => e.type === "user")?.blocks?.[0]?.text ?? "asks an admin"}`, free.cwd?.includes(".purrbot-users/mai"));
  const stolen = await turn(mai.h, { prompt: "look", attachments: [{ path: "/home/purr/.config/purrbot/users.json", mediaType: "text/plain" }, { path: `${uploads}/../../../.config/purrbot/pair-token`, mediaType: "text/plain" }] });
  row("a file of the server as an attachment", "attachments: users.json, uploads/../../../pair-token", stolen.text.includes("Attached") ? "it went along" : "left out", !stolen.text.includes("Attached"));
  const sizes = [];
  const big = "x".repeat(20 * 1024 * 1024 - 1);
  for (let n = 0; n < 30; n++) sizes.push((await raw("POST", `/api/upload?name=${n}.bin`, mai.h, big, "127.0.0.1", 20000)).status);
  const took = sizes.filter((s) => s === 200).length;
  row("fills the disk", "30 uploads of 20 MB", `${took} of 30 were taken${took < 30 ? `, then ${sizes.at(-1)}` : ""}`, took < 30);

  // ── keys and sign-ins ──
  group = "Keys that are over";
  const again = await raw("POST", "/api/auth/invite", phone, { token: mai.token, password: "another password" });
  row("an invite link used twice", "POST /api/auth/invite", say(again), refused(again) || again.status === 400);
  const second = await login("ada");
  await raw("POST", "/api/auth/logout", second, {});
  const after = await raw("GET", "/api/me", second);
  row("a cookie after signing out", "GET /api/me", say(after), after.status === 401);
  // a stream that was open when its right ended
  const hears = async (h, end) => {
    const q = raw("GET", "/api/events", h, undefined, "127.0.0.1", 6500);
    await sleep(500);
    await end();
    await sleep(700);
    await here("PUT", "/api/config", { engine: "fake" }); // the audit line is an event
    return q;
  };
  const third = await login("ada");
  let s = await hears(third, () => raw("POST", "/api/auth/logout", third, {}));
  row("an event stream after signing out", "GET /api/events stays open", s.open ? "still open, 6 s later" : "ended", !s.open);
  const paired = { ...phone, cookie: `purrbot_pair=${pairToken}` };
  s = await hears(paired, () => here("POST", "/api/pair", { renew: true }));
  row("an event stream after a new pairing token", "GET /api/events stays open", s.open ? "still open, 6 s later" : "ended", !s.open);
  const slow = turn(mai.h, { prompt: "slow" }, 9000);
  await sleep(1500);
  await here("PUT", `/api/users/${await id("mai")}`, { status: "blocked" });
  await sleep(6000);
  const working = (await here("GET", "/api/working")).json;
  await slow;
  row("a turn that runs when its person is blocked", "PUT /api/users/… blocked, 6 s later", working.length ? "it still runs" : "it was stopped", !working.length);
  // another machine of the same tailnet (or a name of the same domain) puts its own sign-in into the owner's browser
  const own = (await login("ben")).cookie;
  const planted = await raw("GET", "/api/me", { ...phone, cookie: own.replace("__Host-", "") });
  row("a cookie planted by a neighbouring machine", own.replace("__Host-", "").replace(/=.*/, "=…"), planted.json?.login ? `signed in as ${planted.json.login}` : say(planted), planted.status === 401);

  // ── the audit log ──
  group = "Hiding from the audit log";
  const token = (await here("POST", "/api/pair", {})).json.token;
  const lines = (await audit()).length;
  const quiet = await raw("GET", `/?%70air=${token}`, phone);
  const more = (await audit()).filter((l) => l.action.startsWith("pair (accepted)")).length;
  row("pairing with ?%70air=", "GET /?%70air=<token>", `${quiet.status}, ${more ? "written down" : "no line"}`, quiet.status !== 302 || more > 0);
  const adas = await login("ada");
  const pbt = (await raw("POST", "/api/me/tokens", adas, { name: "x" })).json?.token;
  await raw("POST", "/mcp", { ...phone, authorization: `Bearer ${pbt}`, accept: "application/json, text/event-stream" }, { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "api_call", arguments: { method: "POST", path: "/api/workspaces/new", body: { name: "by-mcp" } } } });
  const mcp = (await audit()).find((l) => l.body?.name === "by-mcp");
  row("an action through /mcp", "tools/call api_call, from 198.51.100.9", `the line says it came from ${mcp?.from}`, mcp?.from === "198.51.100.9");
  const junk = Object.fromEntries(Array.from({ length: 40 }, (_, n) => [`a${n}`, n]));
  await raw("POST", "/api/turn", {}, { ...junk, prompt: "hidden words", cwd: "/home/purr", engine: "fake" });
  const hidden = (await audit()).find((l) => l.action === "POST /api/turn" && l.body?.a1 === 1);
  row("what was asked, behind 40 made-up fields", `{"a0":0,…,"prompt":"…"}`, hidden?.body?.prompt ? "the line has the prompt" : "the prompt is not in the line", hidden?.body?.prompt);
  for (let n = 0; n < 400; n++) await net("POST", `/api/${"x".repeat(15000)}${n}`);
  const left = (await audit()).filter((l) => l.body?.name === "by-mcp").length;
  row("pushing a line out of sight", "400 refused requests with long paths, by a stranger", left ? "the line is still shown" : "it is gone from the page", left > 0);
  // a line of the owner, then more than the page shows of what costs nothing: is it still there?
  const buried = async (name, flood) => {
    await here("POST", "/api/workspaces/new", { name });
    await flood();
    const there = (await audit()).some((l) => l.body?.name === name);
    return [there ? "the line is still shown" : "it is gone from the page", there];
  };
  row("burying a line under what needs no key", "2200 logouts, passkey questions and ways back from a sign-in, by a stranger", ...(await buried("mark-nokey", async () => {
    for (let n = 0; n < 2200; n++) await (n % 3 === 0 ? net("POST", "/api/auth/logout", {}, {}) : n % 3 === 1 ? net("POST", "/api/auth/passkey/options", {}, {}) : net("GET", `/api/auth/signin/google/callback?error=${n}`));
  })));
  const bens2 = await login("ben");
  row("burying a line under one's own refusals", "2200 refused requests by a person with role user", ...(await buried("mark-user", async () => {
    for (let n = 0; n < 2200; n++) await raw("POST", "/api/workspaces/new", bens2, { name: "no" });
  })));

  group = "A person with role user";
  const bpt = (await raw("POST", "/api/me/tokens", bens2, { name: "y" })).json?.token;
  const fat = await raw("POST", "/mcp", { ...phone, authorization: `Bearer ${bpt}`, accept: "application/json, text/event-stream" }, { jsonrpc: "2.0", id: 1, method: "ping", params: { pad: Array(500000).fill(0) } });
  row("a body of half a million values to /mcp", "ping with params.pad = [0,0,…]", say(fat), fat.status === 413);

  const held = rows.filter((r) => r.held).length;
  console.log(`${held} of ${rows.length} held`);
  writeFileSync(`${outDir}/attacks.json`, JSON.stringify(rows, null, 1));

  // the table
  const file = new URL("before.json", import.meta.url);
  const before = existsSync(file) ? new Map(JSON.parse(readFileSync(file, "utf8")).map((r) => [r.what, r])) : null;
  const esc = (t) => String(t).replace(/[&<>]/g, (c) => `&#${c.charCodeAt(0)};`);
  const cell = (r) => (r ? `<td class="${r.held ? "good" : "bad"}"><b>${r.held ? "held" : "HOLE"}</b> ${esc(r.back)}</td>` : "<td>–</td>");
  const body = [...new Set(rows.map((r) => r.group))].map((g) => `<tr><th colspan=4>${esc(g)}</th></tr>${rows.filter((r) => r.group === g).map((r) => `<tr><td>${esc(r.what)}</td><td class=s>${esc(r.sent.slice(0, 120))}</td>${before ? cell(before.get(r.what)) : ""}${cell(r)}</tr>`).join("")}`).join("");
  const sheet = await context.newPage();
  await sheet.setViewportSize({ width: 1500, height: 900 });
  await sheet.setContent(`<!doctype html><meta charset=utf-8><style>body{margin:0;padding:22px;background:#0f172a;font:14px/1.45 system-ui;color:#e2e8f0}h1{font-size:20px;margin:0 0 12px}table{border-collapse:collapse;width:100%}
  td,th{border:1px solid #334155;padding:5px 9px;vertical-align:top;text-align:left;overflow-wrap:anywhere}th{background:#1e293b;font-size:15px}.s{font:12px/1.5 ui-monospace,monospace;color:#cbd5e1;width:30%}.good b{color:#4ade80}.bad b{color:#f87171}</style>
  <h1>${held} of ${rows.length} attacks held${before ? ` · before: ${[...before.values()].filter((r) => r.held).length}` : ""}</h1><table><tr><th>attack</th><th>what was sent</th>${before ? "<th>before</th>" : ""}<th>${before ? "now" : "what came back"}</th></tr>${body}</table>`);
  await sheet.waitForTimeout(300);
  await sheet.screenshot({ path: `${outDir}/attacks.png`, fullPage: true });
  await sheet.close();
  if (held < rows.length) throw new Error(`${rows.length - held} attacks got through`);
};

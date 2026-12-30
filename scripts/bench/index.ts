// Is it fast, and does it stay well? The Rust server and the Bun one, one after the other, on the same made-up home.
//
//   cargo build --release -p purrclaws && bun install && bun --bun vite build
//   bun scripts/bench target/release/purrclaws            both, about 12 minutes; the numbers go to docs/bench.json and
//                                                         the tables in docs/bench.md
//   bun scripts/bench target/release/purrclaws --only rust --part routes,turns --out /tmp/x.json      a part of it
//   ... --quick                                           a small home and short looks: does the bench itself work?
//
// Linux only (it reads /proc). With 8 cores or more the server gets cores 0-3 and the asking side 4-7.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { availableParallelism, tmpdir, totalmem } from "node:os";
import { join } from "node:path";
import { cpu, drain, memory, pinned, start, type Kind, type Server } from "./server";
import { tables } from "./tables";
import { HUGE, ONE, template, world } from "./world";

const args = process.argv.slice(2);
const flag = (n: string) => (args.includes(n) ? args.splice(args.indexOf(n), 2)[1] : undefined);
const quick = args.includes("--quick") && args.splice(args.indexOf("--quick"), 1).length > 0;
const only = flag("--only"), parts = flag("--part")?.split(","), ROOT = join(import.meta.dir, "../..");
const out = flag("--out") ?? join(ROOT, "docs/bench.json"), dir = flag("--dir") ?? join(tmpdir(), "purrclaws-bench");
const binary = args[0] ?? join(ROOT, "target/release/purrclaws");
if (process.platform !== "linux") throw new Error("the bench reads /proc: run it on Linux");
if (only !== "bun" && !existsSync(binary)) throw new Error(`there is no ${binary}: cargo build --release -p purrclaws`);
if (only !== "rust" && !existsSync(join(ROOT, "node_modules"))) throw new Error("the Bun server needs its packages: bun install");

const N = quick ? { sessions: 50, mb: 5, ms: 300, starts: 2, hour: 0.05, turns: 30, terminals: 10, listeners: 20, flood: 8, idle: 1000 }
  : { sessions: 2000, mb: 300, ms: 2500, starts: 5, hour: 1, turns: 1000, terminals: 50, listeners: 200, flood: 64, idle: 10_000 };

export type Times = { p50: number; p95: number; max: number };
const times = (xs: number[]): Times => {
  const s = [...xs].sort((a, b) => a - b), q = (p: number) => s[Math.min(s.length - 1, Math.floor(p * s.length))] ?? 0;
  return { p50: q(0.5), p95: q(0.95), max: s.at(-1) ?? 0 };
};
const round = (n: number, d = 1) => Math.round(n * 10 ** d) / 10 ** d;

/** what an open page asks most: the start of every page, the lists its events make it read again, a chat */
const ROUTES: [name: string, path: string][] = [
  ["the page itself", "/"],
  ["who works now", "/api/working"],
  ["open questions", "/api/approvals"],
  ["about this server", "/api/info"],
  ["who am I", "/api/me"],
  ["settings of the composer", "/api/prefs"],
  ["sessions, 50 rows", "/api/sessions"],
  ["sessions table, 1000 rows", "/api/sessions/table"],
  ["a chat of 40 messages", `/api/sessions/${ONE}`],
  ["the teams", "/api/workspaces"],
  ["a team's rooms", "/api/rooms?workspace=team-1"],
  ["the tasks", "/api/tasks"],
];

type Asked = { took: number[]; bad: Record<string, number>; bytes: number };
async function ask(s: Server, path: string, many: number, ms: number): Promise<Asked & { ms: number }> {
  // several asking programs for many at once: one alone would be the slow part
  const programs = many >= 20 ? 4 : 1, t = performance.now();
  const all = await Promise.all(Array.from({ length: programs }, async () => {
    const p = Bun.spawn([...pinned("client"), process.execPath, join(import.meta.dir, "ask.ts"), s.base + path, String(many / programs), String(ms)], { stdout: "pipe", stderr: "inherit" });
    return JSON.parse(await new Response(p.stdout).text()) as Asked;
  }));
  const bad: Record<string, number> = {};
  for (const a of all) for (const [k, n] of Object.entries(a.bad)) bad[k] = (bad[k] ?? 0) + n;
  return { took: all.flatMap((a) => a.took), bad, bytes: all.reduce((n, a) => n + a.bytes, 0), ms: performance.now() - t };
}

type Turn = { first: number; ms: number; ok: boolean; session: string | null; why?: string };
/** one chat turn, read to its end; `first`: until its first words */
async function turn(s: Server, kind: Kind, prompt: string, session?: string, signal?: AbortSignal): Promise<Turn> {
  const t = performance.now(), r: Turn = { first: 0, ms: 0, ok: false, session: null };
  try {
    const res = await fetch(`${s.base}/api/turn`, { method: "POST", signal: signal ?? AbortSignal.timeout(120_000), headers: { "content-type": "application/json" }, body: JSON.stringify({ prompt, cwd: join(s.home, "work"), engine: kind === "rust" ? "fake" : "thclaws", permissionMode: "bypassPermissions", ...(session ? { sessionId: session } : {}) }) });
    if (!res.ok || !res.body) return { ...r, why: `${res.status} ${(await res.text()).slice(0, 200)}` };
    let rest = "";
    const dec = new TextDecoder();
    for await (const c of res.body as unknown as AsyncIterable<Uint8Array>) {
      const lines = (rest + dec.decode(c, { stream: true })).split("\n");
      rest = lines.pop() ?? "";
      for (const l of lines) {
        if (l.startsWith('{"type":"delta"')) r.first ||= performance.now() - t;
        else if (l.includes('"type":"init"')) r.session = (JSON.parse(l) as { sessionId: string }).sessionId;
        else if (l.includes('"type":"result"')) r.ok = !(JSON.parse(l) as { isError: boolean }).isError;
        else if (l.includes('"type":"error"')) r.why = l.slice(0, 200);
      }
    }
  } catch (e) {
    r.why = (e as Error).message;
  }
  r.ms = performance.now() - t;
  return r;
}

const settled = async (s: Server) => (await Bun.sleep(N.idle), memory(s));
const PARTS = {
  /** from the program's start to its first answer, and what the first person to come waits for */
  async start(kind: Kind) {
    const first: number[] = [], list: number[] = [], again: number[] = [], huge: number[] = [];
    for (let i = 0; i < N.starts; i++) {
      const w = world(home, dir, "start");
      for (const into of [first, again]) {
        const s = await start(kind, binary, w, kind);
        into.push(s.startMs);
        const t = performance.now();
        await fetch(`${s.base}/api/sessions`).then(drain);
        if (into === first) {
          list.push(performance.now() - t);
          const h = performance.now();
          await fetch(`${s.base}/api/sessions/${HUGE}`).then(drain);
          huge.push(performance.now() - h);
          await Bun.sleep(500);
        }
        await s.stop();
      }
    }
    return { first: times(first).p50, again: times(again).p50, firstList: times(list).p50, huge: times(huge).p50 };
  },

  /** memory when nobody has asked anything, and after an hour of five people pressed into a minute or two */
  async memory(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "memory"), kind);
    const rest = await settled(s), idle0 = cpu(s), t0 = performance.now();
    await Bun.sleep(N.idle);
    const idleCpu = ((cpu(s) - idle0) / (performance.now() - t0)) * 1e5;
    const streams = Array.from({ length: 5 }, () => listen(s));
    await Promise.all(streams.map((x) => x.hello));
    const c0 = cpu(s);
    // one person in an hour: 60 pages, each asking what a page asks; 30 chats opened; 6 turns; ten times that
    await Promise.all(streams.map(async (_, who) => {
      const get = (p: string) => fetch(s.base + p).then(drain).catch(() => 0);
      for (let i = 0; i < 60 * N.hour * 10; i++) {
        await Promise.all(ROUTES.map(([, p]) => get(p)));
        if (i % 2) await get(`/api/sessions/5e55${((who * 600 + i) % N.sessions).toString(16).padStart(4, "0")}-0002-4000-8000-${((who * 600 + i) % N.sessions).toString(16).padStart(12, "0")}`);
        if (i % 10 === 5) await turn(s, kind, `hello ${i}`);
      }
    }));
    const cpuS = cpu(s) - c0, busy = memory(s), died = !s.alive();
    streams.forEach((x) => x.close());
    const after = await settled(s);
    await s.stop();
    return { rest, busy, after, died, idleCpu: round(idleCpu, 2), cpuS: round(cpuS) };
  },

  /** five people open the talk of 300 MB in the same moment */
  async huge(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "huge"), kind);
    await fetch(`${s.base}/api/sessions`).then(drain);
    const before = memory(s).all;
    let most = 0, on = true;
    const look = (async () => {
      while (on && s.alive()) (most = Math.max(most, memory(s).all)), await Bun.sleep(20);
    })();
    const all = await Promise.all(Array.from({ length: 5 }, async () => {
      const t = performance.now();
      const bytes = await fetch(`${s.base}/api/sessions/${HUGE}`).then(drain).catch(() => -1);
      return { ms: performance.now() - t, bytes };
    }));
    on = false;
    await look;
    const died = !s.alive(), after = died ? 0 : (await settled(s)).all;
    await s.stop();
    return { ms: times(all.map((x) => x.ms)), failed: all.filter((x) => x.bytes <= 0).length, mb: round(Math.max(...all.map((x) => x.bytes)) / 1048576), before: round(before), most: round(most), after: round(after), died };
  },

  async routes(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "routes"), kind);
    await ask(s, "/api/sessions", 1, 300);
    const rows = [];
    for (const [name, path] of ROUTES) {
      const by: Record<string, Times & { perSecond: number; errors: number; bad: Record<string, number> }> = {};
      let kb = 0;
      for (const many of [1, 20, 200]) {
        const a = await ask(s, path, many, N.ms);
        kb = a.bytes / a.took.length / 1024;
        by[many] = { ...times(a.took), perSecond: Math.round((a.took.length / N.ms) * 1000), errors: Object.values(a.bad).reduce((n, x) => n + x, 0), bad: a.bad };
      }
      console.error(`  ${kind} ${name.padEnd(28)} ${[1, 20, 200].map((n) => `${round(by[n]!.p50, 2)}/${round(by[n]!.p95, 2)}`.padStart(16)).join("")}`);
      rows.push({ name, path, kb: round(kb), by });
    }
    const after = memory(s);
    await s.stop();
    return { rows, after };
  },

  /** pages that listen: how long until all of them heard of a new task, and what a listener costs */
  async events(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "events"), kind);
    await Bun.sleep(N.idle / 5);
    const before = memory(s).own, t = performance.now();
    const all = Array.from({ length: N.listeners }, () => listen(s));
    await Promise.all(all.map((x) => x.hello));
    const connected = performance.now() - t, last: number[] = [], each: number[] = [];
    for (let i = 0; i < 20; i++) {
      const heard = all.map((x) => x.next("tasks.changed")), t0 = performance.now();
      const done = Promise.all(heard.map((h) => h.then((at) => each.push(at - t0))));
      const r = await fetch(`${s.base}/api/tasks`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ workspace: "team-1", bot: "bot-1-1", title: `Task ${i}` }) });
      if (!r.ok) throw new Error(`a new task: ${r.status} ${await r.text()}`);
      await Promise.race([done, Bun.sleep(10_000).then(() => { throw new Error("somebody did not hear it"); })]);
      last.push(performance.now() - t0);
    }
    const during = memory(s).own;
    all.forEach((x) => x.close());
    await s.stop();
    return { listeners: N.listeners, connected: round(connected), heard: times(each), last: times(last), kbEach: round(((during - before) * 1024) / N.listeners) };
  },

  async turns30(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "turns30"), kind);
    await turn(s, kind, "warm up");
    const beside: number[] = [];
    let on = true;
    const other = (async () => {
      while (on) {
        const t = performance.now();
        await fetch(`${s.base}/api/sessions`).then(drain);
        beside.push(performance.now() - t);
        await Bun.sleep(5);
      }
    })();
    // five times, and the middle one counts: one batch alone was ten times slower now and then, when the machine was still
    // writing the home it had just copied
    const batches = [];
    for (let k = 0; k < 5; k++) {
      const t = performance.now();
      const all = await Promise.all(Array.from({ length: 30 }, (_, i) => turn(s, kind, `hello number ${k * 30 + i}`)));
      batches.push({ ms: performance.now() - t, all });
    }
    const most = memory(s);
    on = false;
    await other;
    await s.stop();
    const every = batches.flatMap((b) => b.all);
    const { ms, all } = [...batches].sort((a, b) => a.ms - b.ms)[2]!;
    return { ms: round(ms), slowest: round(Math.max(...batches.map((b) => b.ms))), first: times(all.map((x) => x.first)), each: times(all.map((x) => x.ms)), errors: every.filter((x) => !x.ok).length, why: every.find((x) => !x.ok)?.why, beside: times(beside), memory: most };
  },

  /** one after another: does the memory grow with them? */
  async turns(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "turns"), kind);
    for (let i = 0; i < 20; i++) await turn(s, kind, `warm up ${i}`);
    const before = await settled(s), took: number[] = [], own: number[] = [];
    let errors = 0, why: string | undefined;
    for (let i = 0; i < N.turns; i++) {
      const r = await turn(s, kind, `hello number ${i}`);
      took.push(r.ms);
      if (!r.ok) errors++, why ??= r.why;
      if (i % (N.turns / 10) === N.turns / 10 - 1) own.push(round(memory(s).own));
    }
    const after = await settled(s);
    await s.stop();
    return { turns: N.turns, each: times(took), errors, why, before, after, own };
  },

  /** an answer of 64 MB, read at 1 MB a second for a while: what heaps up in the server, and do the others notice? */
  async slow(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "slow"), kind);
    await turn(s, kind, "warm up");
    const quick0 = performance.now();
    const fast = await turn(s, kind, `flood ${N.flood}`);
    const fastMs = performance.now() - quick0, before = await settled(s);
    const res = await fetch(`${s.base}/api/turn`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ prompt: `flood ${N.flood}`, cwd: join(s.home, "work"), engine: kind === "rust" ? "fake" : "thclaws", permissionMode: "bypassPermissions" }) });
    const reader = res.body!.getReader();
    const beside: number[] = [];
    let most = 0, got = 0;
    for (const t = performance.now(); performance.now() - t < 8000; ) {
      got += (await reader.read()).value?.byteLength ?? 0;
      const t1 = performance.now();
      await fetch(`${s.base}/api/working`).then(drain);
      beside.push(performance.now() - t1);
      most = Math.max(most, memory(s).all);
      await Bun.sleep(60);
    }
    await reader.cancel();
    const after = await settled(s);
    await s.stop();
    return { mb: N.flood, fastMs: round(fastMs), fastOk: fast.ok, why: fast.why, before: round(before.all), most: round(most), after: round(after.all), read: round(got / 1048576), beside: times(beside) };
  },

  /** open, type a line in each, wait for it to come back */
  async terminals(kind: Kind) {
    const s = await start(kind, binary, world(home, dir, "terminals"), kind);
    await Bun.sleep(N.idle / 5);
    const before = memory(s), opened: number[] = [], echoed: number[] = [], dec = new TextDecoder();
    let errors = 0, why: string | undefined;
    const open = async (i: number) => {
      const cwd = join(s.home, "work", String(i));
      mkdirSync(cwd, { recursive: true });
      const t = performance.now(), ws = new WebSocket(`${s.base.replace("http", "ws")}/api/term?cwd=${encodeURIComponent(cwd)}&cols=100&rows=30`);
      ws.binaryType = "arraybuffer";
      let seen = "", wake = () => {};
      ws.onmessage = (m) => ((seen += typeof m.data === "string" ? "" : dec.decode(m.data as ArrayBuffer)), wake());
      const until = (what: string) => new Promise<boolean>((res) => {
        const look = () => seen.includes(what) && res(true);
        wake = look;
        ws.onclose = (e) => ((why ??= `closed ${e.code} ${e.reason}`), res(false));
        setTimeout(() => res(false), 15_000);
        look();
      });
      if (await until("ready")) opened.push(performance.now() - t);
      else errors++, why ??= `no first words: ${seen.slice(0, 200)}`;
      return { ws, until };
    };
    const t = performance.now(), all = await Promise.all(Array.from({ length: N.terminals }, (_, i) => open(i))), ms = performance.now() - t;
    for (let round = 0; round < 5; round++)
      await Promise.all(all.map(async ({ ws, until }, i) => {
        const word = `line-${round}-${i};`, t0 = performance.now();
        if (ws.readyState !== WebSocket.OPEN) return;
        ws.send(new TextEncoder().encode(`${word}\r`));
        if (await until(word)) echoed.push(performance.now() - t0);
        else errors++;
      }));
    const during = memory(s);
    for (const { ws } of all) ws.send(JSON.stringify({ type: "end" })), ws.close();
    await Bun.sleep(4000);
    const after = memory(s);
    await s.stop();
    return { terminals: N.terminals, ms: round(ms), opened: times(opened), echoed: times(echoed), errors, why, before, during, after };
  },
};

type Listener = { hello: Promise<void>; next: (type: string) => Promise<number>; close: () => void };
function listen(s: Server): Listener {
  const stop = new AbortController(), waiting = new Map<string, (at: number) => void>();
  const hello = Promise.withResolvers<void>();
  void (async () => {
    const r = await fetch(`${s.base}/api/events`, { signal: stop.signal });
    const dec = new TextDecoder();
    for await (const c of r.body as unknown as AsyncIterable<Uint8Array>)
      for (const m of dec.decode(c).matchAll(/"type":"([a-z.]+)"/g)) {
        if (m[1] === "hello") hello.resolve();
        waiting.get(m[1]!)?.(performance.now());
      }
  })().catch(() => {});
  return { hello: hello.promise, close: () => stop.abort(), next: (type) => new Promise((res) => waiting.set(type, res)) };
}

mkdirSync(dir, { recursive: true });
const home = template(dir, N.sessions, N.mb);
type Results = { machine: object; when: string } & Partial<Record<Kind, Record<string, unknown>>>;
const all: Results = existsSync(out) ? JSON.parse(readFileSync(out, "utf8")) : { machine: {}, when: "" };
const model = /model name\s*: (.*)/.exec(readFileSync("/proc/cpuinfo", "utf8"))?.[1] ?? "?";
Object.assign(all, { when: new Date().toISOString().slice(0, 10), machine: { cpu: model, cores: availableParallelism(), serverCores: pinned("server").length ? 4 : availableParallelism(), gb: Math.round(totalmem() / 2 ** 30), bun: Bun.version, home: N } });
for (const kind of ["rust", "bun"] as Kind[]) {
  if (only && only !== kind) continue;
  const mine = (all[kind] ??= {});
  for (const [name, run] of Object.entries(PARTS)) {
    if (parts && !parts.includes(name)) continue;
    const t = performance.now();
    try {
      mine[name] = await run(kind);
    } catch (e) {
      mine[name] = { failed: (e as Error).message.slice(0, 500) };
    }
    console.error(`${kind} ${name}: ${((performance.now() - t) / 1000).toFixed(0)} s ${name === "routes" ? "" : JSON.stringify(mine[name]).slice(0, 600)}`);
    writeFileSync(out, `${JSON.stringify(all, null, 1)}\n`);
  }
}
const doc = join(ROOT, "docs/bench.md");
if (all.bun && all.rust) {
  const t = tables(all as never);
  if (out.endsWith("docs/bench.json") && existsSync(doc)) writeFileSync(doc, readFileSync(doc, "utf8").replace(/(<!-- numbers -->\n)[\s\S]*(<!-- \/numbers -->)/, (_, a, b) => a + t + b));
  else console.log(t);
}
process.exit(0);

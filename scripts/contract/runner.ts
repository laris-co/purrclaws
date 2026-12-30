// Cases and how they are asked. A group is a list of cases that runs in order on one server with a fresh home; its first
// case sees the seed, a later one sees what the earlier ones wrote. Groups know nothing of each other.
import { digest, Marks, mask, tidy } from "./marks";
import { SECRETS, WHO, type Who } from "./people";
import type { Running } from "./server";

export type Query = Record<string, string | number | string[]>;
export type Options = {
  as?: Who;
  query?: Query;
  headers?: Record<string, string>;
  /** a body that is sent as it is (no JSON made of it) */
  raw?: string | Uint8Array<ArrayBuffer>;
  /** remember a value of the answer for later cases: { room: "id" } makes {room} in paths and bodies, <room> in answers */
  keep?: Record<string, string>;
  /** blank what a machine or a moment decides: { "[].p50": "ms" } */
  mask?: Record<string, string>;
  /** keep only a part of a body, or what is true of it */
  pick?: (body: any, answer: Answer) => unknown;
  /** one line for whoever reads the recorded file */
  note?: string;
};
export type Answer = { status: number; headers: Headers; type: string; bytes: Uint8Array; text: string; json: unknown };
export type Row = [method: string, path: string, body?: unknown, o?: Pick<Options, "query" | "headers" | "raw" | "as" | "pick">];

export type Case = { name: string; note?: string } & (
  | { kind: "one"; method: string; path: string; body?: unknown; o: Options }
  | { kind: "table"; rows: Row[]; o: Options }
  | { kind: "script"; routes: string[]; run: (x: Ctx) => Promise<unknown> }
);

export class Group {
  readonly cases: Case[] = [];
  /** `layer`: a folder of test/contract/seed that is laid over the home for this group only */
  constructor(readonly name: string, readonly title: string, readonly issues: number[], readonly layer?: string) {}
  private one(method: string, name: string, path: string, body: unknown, o: Options = {}) {
    this.cases.push({ kind: "one", name, method, path, body, o, note: o.note });
    return this;
  }
  get = (name: string, path: string, o?: Options) => this.one("GET", name, path, undefined, o);
  head = (name: string, path: string, o?: Options) => this.one("HEAD", name, path, undefined, o);
  options = (name: string, path: string, o?: Options) => this.one("OPTIONS", name, path, undefined, o);
  del = (name: string, path: string, o?: Options) => this.one("DELETE", name, path, undefined, o);
  post = (name: string, path: string, body?: unknown, o?: Options) => this.one("POST", name, path, body, o);
  put = (name: string, path: string, body?: unknown, o?: Options) => this.one("PUT", name, path, body, o);
  /** many short questions in one file: each row is checked, and counted, by itself */
  table = (name: string, rows: Row[], o: Options = {}) => (this.cases.push({ kind: "table", name, rows, o, note: o.note }), this);
  /** several requests that belong together: a stream and what is asked while it runs. `routes`: what it is about */
  script = (name: string, routes: string[], run: (x: Ctx) => Promise<unknown>, note?: string) => (this.cases.push({ kind: "script", name, routes, run, note }), this);
}

const PATIENCE = 20_000;

/** what a case may use: the server, the test home's paths, requests in the name of its people */
export class Ctx {
  readonly marks: Marks;
  private readonly kept = new Map<string, string>();
  /** keys and password hashes seen in an answer: always a fault, whatever was recorded */
  leaks: string[] = [];

  constructor(readonly server: Pick<Running, "base" | "port" | "home" | "dir">) {
    this.marks = new Marks(server);
    this.kept.set("home", server.home);
    this.kept.set("dir", server.dir);
    this.kept.set("port", String(server.port));
    this.kept.set("base", server.base);
  }
  get home() {
    return this.server.home;
  }
  get base() {
    return this.server.base;
  }

  keep(name: string, value: string) {
    this.kept.set(name, value);
    this.marks.name(value, name);
  }
  value(name: string): string {
    const v = this.kept.get(name);
    if (v === undefined) throw new Error(`no value {${name}}: an earlier case should have kept it`);
    return v;
  }
  /** {home} and every kept {name}, filled in */
  fill<T>(v: T): T {
    if (typeof v === "string") return v.replace(/\{([a-z][\w-]*)\}/g, (all, k) => this.kept.get(k) ?? all) as T;
    if (Array.isArray(v)) return v.map((x) => this.fill(x)) as T;
    if (v && typeof v === "object" && Object.getPrototypeOf(v) === Object.prototype) return Object.fromEntries(Object.entries(v).map(([k, x]) => [this.fill(k), this.fill(x)])) as T;
    return v;
  }

  url(path: string, query?: Query): string {
    const q = new URLSearchParams();
    for (const [k, v] of Object.entries(this.fill(query ?? {}))) for (const x of Array.isArray(v) ? v : [v]) q.append(k, String(x));
    return this.fill(path) + (q.size ? `?${q}` : "");
  }

  async fetch(method: string, path: string, body?: unknown, o: Options = {}, signal?: AbortSignal): Promise<Response> {
    const headers: Record<string, string> = { ...WHO[o.as ?? "local"].headers, ...this.fill(o.headers ?? {}) };
    const init: RequestInit = { method, headers, redirect: "manual", signal: signal ?? AbortSignal.timeout(PATIENCE) };
    if (o.raw !== undefined) init.body = typeof o.raw === "string" ? this.fill(o.raw) : o.raw;
    else if (body !== undefined) (init.body = JSON.stringify(this.fill(body))), (headers["content-type"] ??= "application/json");
    return await fetch(this.base + this.url(path, o.query), init);
  }
  async call(method: string, path: string, body?: unknown, o: Options = {}): Promise<Answer> {
    const r = await this.fetch(method, path, body, o);
    const bytes = new Uint8Array(await r.arrayBuffer());
    const text = new TextDecoder().decode(bytes);
    const type = (r.headers.get("content-type") ?? "").toLowerCase();
    this.watch(text, `${method} ${path}`);
    let json: unknown;
    if (type.includes("json") && !type.includes("ndjson"))
      try {
        json = JSON.parse(text);
      } catch {}
    return { status: r.status, headers: r.headers, type, bytes, text, json };
  }
  get = (path: string, o?: Options) => this.call("GET", path, undefined, o);
  post = (path: string, body?: unknown, o?: Options) => this.call("POST", path, body, o);
  put = (path: string, body?: unknown, o?: Options) => this.call("PUT", path, body, o);
  del = (path: string, o?: Options) => this.call("DELETE", path, undefined, o);

  watch(text: string, where: string) {
    for (const s of SECRETS) if (text.includes(s)) this.leaks.push(`${where} shows ${s}…`);
  }

  /** an answer as it is recorded; `short` leaves the headers out */
  record(a: Answer, o: Options = {}, short = false): Record<string, unknown> {
    const out: Record<string, unknown> = { status: a.status, ...(short ? {} : { headers: this.marks.headers(a.headers) }) };
    if (o.pick) return { ...out, body: mask(this.marks.json(o.pick(a.json ?? a.text, a)), o.mask) };
    if (!a.bytes.length) return out;
    // the web page is a build: its file names change with every build, and which page it is does not
    if (a.type.startsWith("text/html") && /<div id="?root/.test(a.text)) return { ...out, page: "the web page" };
    if (a.json !== undefined) out.body = mask(this.marks.json(a.json), o.mask);
    else if (a.type.includes("ndjson")) out.events = mask(this.marks.json(tidy(a.text.split("\n").filter(Boolean).map((l) => JSON.parse(l)))), o.mask);
    else if (a.type.startsWith("text/") || a.type.includes("svg") || a.type.includes("json")) {
      const lines = this.marks.text(a.text).split("\n");
      out.text = lines.length > 2 ? lines : this.marks.text(a.text);
    } else out.file = digest(a.bytes);
    return out;
  }
  /** { status, body } of an answer, for a script */
  brief = (a: Answer, o?: Options) => this.record(a, o, true);

  /** open an answer that keeps coming (NDJSON lines or Server-Sent Events) */
  async stream(method: string, path: string, body?: unknown, o: Options = {}): Promise<Stream> {
    const stop = new AbortController();
    const timer = setTimeout(() => stop.abort(), PATIENCE);
    const r = await this.fetch(method, path, body, o, stop.signal);
    return new Stream(this, r, () => (clearTimeout(timer), stop.abort()));
  }
}

type Event = Record<string, any> & { type?: string };
/** an answer that keeps coming, read event by event */
export class Stream {
  readonly events: Event[] = [];
  private wake: (() => void) | null = null;
  over = false;
  constructor(private readonly x: Ctx, readonly response: Response, private readonly end: () => void) {
    void this.read();
  }
  private async read() {
    const sse = (this.response.headers.get("content-type") ?? "").includes("event-stream");
    const dec = new TextDecoder();
    let buf = "";
    try {
      for await (const chunk of this.response.body as unknown as AsyncIterable<Uint8Array>) {
        buf += dec.decode(chunk, { stream: true });
        const parts = buf.split(sse ? "\n\n" : "\n");
        buf = parts.pop() ?? "";
        for (const p of parts.filter(Boolean)) {
          this.x.watch(p, this.response.url.replace(this.x.base, ""));
          this.events.push(sse ? sseEvent(p) : (JSON.parse(p) as Event));
        }
        this.wake?.();
      }
    } catch {}
    this.over = true;
    this.wake?.();
  }
  /** wait for the first event that fits (or the end of the stream: null) */
  async until(fits: (e: Event) => boolean, from = 0): Promise<Event | null> {
    const late = Date.now() + PATIENCE;
    for (let i = from; ; i++) {
      while (i >= this.events.length) {
        if (this.over) return null;
        if (Date.now() > late) throw new Error(`waited ${PATIENCE / 1000} s for an event; got ${JSON.stringify(this.events).slice(0, 400)}`);
        await new Promise<void>((res) => {
          const t = setTimeout(res, 500);
          this.wake = () => (clearTimeout(t), res());
        });
      }
      if (fits(this.events[i])) return this.events[i];
    }
  }
  /** everything to the end, as it is recorded */
  async rest(): Promise<unknown[]> {
    await this.until(() => false);
    this.end();
    return this.recorded();
  }
  recorded = (): unknown[] => this.x.marks.json(tidy(this.events)) as unknown[];
  /** go away, as a closed tab does */
  close() {
    this.end();
  }
}
// the fields of one event; a comment line is { comment }
function sseEvent(block: string): Event {
  const out: Event = {};
  for (const l of block.split("\n")) {
    const at = l.indexOf(":");
    const [k, v] = [l.slice(0, at), l.slice(at + 1).trim()];
    if (!k) out.comment = v;
    else if (k === "data")
      try {
        out.data = JSON.parse(v);
      } catch {
        out.data = v;
      }
    else out[k] = v;
  }
  return out;
}

// ── running a group ──
export type Recorded = { case: string; note?: string; route?: string; routes?: string[]; as?: string; request?: unknown; answer: unknown };
export type Ran = { case: Case; route: string[]; recorded: Recorded; ms: number; leaks: string[]; failed?: string };
type RouteOf = (method: string, path: string) => string;

const said = (who: Who | undefined) => (who && who !== "local" ? { as: WHO[who].say } : {});
/** a request as the recorded file shows it: with marks, and query values as a person writes them */
const shown = (method: string, path: string, body: unknown, o: Options) => ({
  method,
  path: path + (o.query ? `?${Object.entries(o.query).flatMap(([k, v]) => (Array.isArray(v) ? v : [v]).map((x) => `${k}=${x}`)).join("&")}` : ""),
  ...(o.headers ? { headers: o.headers } : {}),
  ...(o.raw !== undefined ? { raw: typeof o.raw === "string" ? o.raw : `<${o.raw.length} bytes>` } : body !== undefined ? { body } : {}),
});

/** the group's cases one after another; `each` hears of each one as it is done */
export async function runGroup(g: Group, server: Pick<Running, "base" | "port" | "home" | "dir">, routeOf: RouteOf, each: (r: Ran) => void, until?: (c: Case) => boolean) {
  const x = new Ctx(server);
  for (const c of g.cases) {
    const t0 = performance.now();
    x.leaks = [];
    x.marks.begin(c.name);
    const base = { case: `${g.name}/${c.name}`, ...(c.note ? { note: c.note } : {}) };
    let recorded: Recorded, failed: string | undefined, route: string[] = [];
    try {
      if (c.kind === "one") {
        route = [routeOf(c.method, c.path)];
        recorded = { ...base, route: route[0], ...said(c.o.as), request: shown(c.method, c.path, c.body, c.o), answer: null };
        const a = await x.call(c.method, c.path, c.body, c.o);
        for (const [name, path] of Object.entries(c.o.keep ?? {})) {
          const v = path.split(".").reduce<any>((o, k) => o?.[k], a.json);
          if (typeof v === "string") x.keep(name, v);
        }
        recorded.answer = x.record(a, c.o);
      } else if (c.kind === "table") {
        const rows: Record<string, unknown> = {};
        recorded = { ...base, ...said(c.o.as), answer: rows };
        const called = ([method, path, , o]: Row) => `${o?.as && o.as !== c.o.as ? `[${o.as}] ` : ""}${method} ${shown(method, path, undefined, { ...c.o, ...o }).path}`;
        for (const row of c.rows) {
          const [method, path, body, o] = row, all = { ...c.o, ...o };
          // one request asked with several bodies: each row shows its own
          const name = called(row) + (c.rows.filter((r) => called(r) === called(row)).length > 1 ? ` ${JSON.stringify(body)}` : "");
          route.push(routeOf(method, path));
          rows[name] = await x.call(method, path, body, all).then((a) => x.record(a, all, !c.o.mask?.headers), (e) => ({ error: `no answer: ${(e as Error).message}` }));
        }
      } else {
        route = c.routes;
        recorded = { ...base, routes: c.routes, answer: null };
        recorded.answer = await c.run(x);
      }
    } catch (e) {
      failed = (e as Error).message;
      recorded = { ...base, ...(route.length ? { routes: route } : {}), answer: { failed } };
    }
    // as a file would hold it: no undefined, no key without a value
    recorded = JSON.parse(JSON.stringify(recorded)) as Recorded;
    each({ case: c, route, recorded, ms: performance.now() - t0, leaks: x.leaks, failed });
    if (until?.(c)) return;
  }
}

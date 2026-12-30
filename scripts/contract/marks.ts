// What differs from run to run is written as a mark, so two answers can be compared word by word: <home>, <now>, <port>,
// <id new-room.1>. An id gets its mark where it is first seen (here: the 1st unknown id in the answer of case "new-room")
// and keeps it in every later answer of the run, so the reads after a write show whether it is the same thing.
// What the seed fixes is no mark: its ids, its times and every number of it are compared as they are.
import { createHash } from "node:crypto";
import { ROOT } from "./paths";

/** the seed's own ids: compared as they are */
const SEEDED = /^((a1|b2|c3|d4|e5)000000-|0a0b0c|0d0e0f|0000000|0000[abc]00|u_(ada|mai|kit|noi|fay|old|gus)0|t_(ada|mai|kit)0)/;
const MIN = 60_000, DAY = 864e5;
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
const NOW = "<now>";
const isNow = (v: unknown) => typeof v === "string" && v.startsWith("<now");
/** numbers beside a fresh time that say how long something took */
const DURATION = /^(ms|.*Ms|.*Sec|seconds)$/;

/** `app`: this repo, as a server names it. `model`: host and port of the scripted model (model.ts), which stands where Z.ai is */
export type Where = { home: string; dir: string; port: number; app?: string; model?: string };

export class Marks {
  private readonly names = new Map<string, string>();
  private readonly paths: [RegExp, string][];
  private case = "";
  private seen = 0;
  /** the recorded answer has no version (etag) and this one may have: it gets a mark without a number, so the ids after it keep theirs */
  etagIsNew = false;

  constructor(private readonly at: Where) {
    const p = at.home;
    // a whole path, not the beginning of a longer name (/app is not in /approvals)
    const whole = (s: string, before = "") => new RegExp(`${before}${s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?!\\w|\\.\\w)`, "g");
    this.paths = [
      [whole(encodeURIComponent(p)), "<home%>"], [whole(p), "<home>"],
      [whole(p.replace(/[^A-Za-z0-9]/g, "-")), "<home->"], [whole(p.replace(/^\//, "").replaceAll("/", "-")), "<home.>"],
      // a checkout may live at /src, as in a container: that is not the end of <home>/Code/beta-app/src
      [whole(at.dir), "<world>"], [whole(at.app ?? ROOT, "(?<![\\w.~>}])"), "<app>"],
    ];
  }
  /** a new case: unknown ids are counted from 1 again */
  begin(name: string) {
    this.case = name;
    this.seen = 0;
  }
  /** give a value a name of its own: <name> wherever it stands from now on */
  name(value: string, name: string) {
    if (value.length > 3) this.names.set(value, `<${name}>`);
  }
  private id(kind: string, value: string): string {
    if (SEEDED.test(value)) return value;
    let m = this.names.get(value);
    if (!m) this.names.set(value, (m = `<${kind} ${this.case}.${++this.seen}>`));
    return m;
  }

  private time(t: number): string | null {
    const off = t - Date.now();
    if (Math.abs(off) < 3 * MIN) return NOW;
    const days = Math.round(off / DAY);
    return days > 0 && days < 400 && Math.abs(off - days * DAY) < 3 * MIN ? `<now + ${days} days>` : null;
  }

  text(s: string): string {
    if (!s) return s;
    for (const [value, mark] of this.names) if (s.includes(value)) s = s.replaceAll(value, mark);
    for (const [path, mark] of this.paths) s = s.replace(path, mark);
    if (this.at.model) s = s.replaceAll(this.at.model, "api.z.ai");
    const today = [new Date().toISOString().slice(0, 10), new Date(Date.now() + 7 * 36e5).toISOString().slice(0, 10)];
    return s
      .replace(new RegExp(`(127\\.0\\.0\\.1|localhost):${this.at.port}\\b`, "g"), "$1:<port>")
      .replace(/\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:?\d\d)/g, (x) => (this.time(Date.parse(x)) ? "<now, ISO>" : x))
      .replace(/(\d{4}-\d\d-\d\dT\d\d)-(\d\d)-(\d\d)-(\d{3}Z)/g, (x, h, m, sec, ms) => (this.time(Date.parse(`${h}:${m}:${sec}.${ms}`)) ? "<now, in a file name>" : x))
      .replace(/\b(20\d\d)(\d\d)(\d\d)(\d\d)(\d\d)(\d\d)\b/g, (x, y, mo, d, h, m, sec) => (this.time(Date.parse(`${y}-${mo}-${d}T${h}:${m}:${sec}Z`)) ? "<now, 14 digits>" : x))
      .replace(/\b1[6-9]\d{11}\b/g, (x) => this.time(Number(x)) ?? x)
      .replace(/\b20\d\d-\d\d-\d\d\b/g, (x) => (today.includes(x) ? "<today>" : x))
      .replace(/<today> \d\d:\d\d\b/g, "<today, now>")
      .replace(UUID, (x) => this.id("uuid", x))
      .replace(/\bpbt_[\w-]{40,}/g, (x) => this.id("api token", x))
      .replace(/\bpbi_[\w-]{30,}/g, (x) => this.id("invite", x))
      .replace(/\bcall_[0-9a-f]{32}\b/g, (x) => this.id("call", x))
      .replace(/\b(u_[\w-]{12}|t_[\w-]{8})(?![\w-])/g, (x) => this.id(x[0] === "u" ? "user" : "token", x))
      .replace(/\((\d+ (?:second|minute|hour|day|week|month|year)s?(?:, \d+ months?)?) ago\)/g, "(<ago>)")
      .replace(/\b\d+[mhd] ago\b/g, "<ago>")
      // the system's words for a file that is not there, as Bun and as Rust pass them on
      .replace(/^(ENOENT: no such file or directory, \w+ '[^']*'|.*No such file or directory \(os error 2\).*)$/, "<no such file>")
      // the words of a parser are its own: Bun's, serde's, a YAML library's
      .replace(/\b(YAML|JSON) does not parse: [^\n]*/g, "$1 does not parse: <what the parser says>")
      .replace(/^(JSON Parse error: .*|Unexpected end of JSON input|[^{]*\bat line \d+ column \d+)$/s, "<what the JSON parser says>");
  }

  json(v: unknown, key = ""): unknown {
    // the release a server is from
    if (key === "version" && typeof v === "string" && /^\d\d\.\d{1,2}\.\d{1,2}(-[\w.]+)?$/.test(v)) return "<version>";
    if (typeof v === "string") return /^(id|uuid|room)$/.test(key) && /^[0-9a-f]{8}$/.test(v) ? this.id("id", v) : this.text(v);
    if (typeof v === "number") {
      if (/port$/i.test(key) && v === this.at.port) return "<port>";
      if (key === "pid") return "<pid>";
      return v > 1.6e12 && v < 1e13 ? (this.time(v) ?? v) : v;
    }
    if (Array.isArray(v)) return v.map((x) => this.json(x, key));
    if (!v || typeof v !== "object") return v;
    const out: Record<string, unknown> = {};
    for (const [k, x] of Object.entries(v)) out[this.text(k)] = this.json(x, k);
    // how long something of this run took, or a stream's result line
    const fresh = Object.entries(out).some(([k, x]) => isNow(x) && !/^(queued|created)/.test(k)) || (out.type === "result" && "subtype" in out);
    if (fresh) for (const [k, x] of Object.entries(out)) if (typeof x === "number" && DURATION.test(k)) out[k] = "<ms>";
    // how an engine calls itself in a turn of this run is its own business
    if (fresh || out.type === "init") for (const k of ["claudeCode", "engineName"]) if (typeof out[k] === "string") out[k] = "<the engine, in its own words>";
    return out;
  }

  /** the headers a client reads, each written one way */
  headers(h: Headers): Record<string, string | string[]> {
    const out: Record<string, string | string[]> = {};
    const type = h.get("content-type");
    if (type) out["content-type"] = contentType(type);
    for (const k of ["cache-control", "location", "content-disposition", "retry-after", "x-accel-buffering"]) if (h.has(k)) out[k] = this.text(h.get(k)!);
    if (h.has("etag")) out.etag = this.etagIsNew ? "<etag>" : this.id("etag", h.get("etag")!);
    for (const [k, v] of h) if (k.startsWith("access-control-")) out[k] = v;
    if (h.has("access-control-allow-origin") && h.has("vary")) out.vary = h.get("vary")!;
    const cookies = h.getSetCookie();
    if (cookies.length) out["set-cookie"] = cookies.map((c) => this.cookie(c));
    return out;
  }
  // the name, whether it holds something, and its attributes in one order
  private cookie(c: string): string {
    const [pair, ...attrs] = c.split(";").map((x) => x.trim());
    const [name, ...value] = pair.split("=");
    const v = value.join("=");
    return [`${name}=${v ? `<${name}>` : ""}`, ...attrs.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()))].join("; ");
  }
}

/** "application/json;charset=utf-8" and "application/json" are one type; other types keep their charset, one spelling */
export function contentType(v: string): string {
  const [type, ...params] = v.toLowerCase().split(";").map((x) => x.trim());
  if (type === "application/json" || type === "application/x-ndjson") return type;
  return [type, ...params.map((p) => p.replace("charset=utf8", "charset=utf-8"))].join("; ");
}

/** bytes that are no text: how many, and which */
export const digest = (b: Uint8Array) => ({ bytes: b.length, sha256: createHash("sha256").update(b).digest("hex") });

/** replace what a path names: "rows[].buildMs", "*.pids", "[].p50". What it was stays: a number that became a text is a difference */
export function mask(v: unknown, masks: Record<string, string> | undefined): unknown {
  for (const [path, word] of Object.entries(masks ?? {})) v = put(v, path.replaceAll("[]", ".[]").split(".").filter(Boolean), word);
  return v;
}
function put(v: unknown, path: string[], word: string): unknown {
  if (!path.length) return v === null || v === undefined ? v : typeof v === "string" ? `<${word}>` : `<${word}: a ${Array.isArray(v) ? "list" : typeof v}>`;
  const [head, ...rest] = path;
  if (head === "[]") return Array.isArray(v) ? v.map((x) => put(x, rest, word)) : v;
  if (!v || typeof v !== "object" || Array.isArray(v)) return v;
  return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, head === "*" || head === k ? put(x, rest, word) : x]));
}

type Event = { type?: string; text?: string; hits?: unknown[]; toolUseId?: string; blocks?: { type?: string; id?: string }[] };
/** A stream's lines as they are compared. How an answer is cut into pieces is no part of the contract: pieces of one kind
 *  in a row are one. Nor is it whether a card overtakes the call it is about (it goes out beside the engine's own lines):
 *  it stands behind its call. A folder's memory that was asked and had nothing to say is left out: the recorded server had
 *  no maw, so it never asked. */
export function tidy(events: unknown[]): unknown[] {
  const out: Event[] = [];
  for (const e of events as Event[]) {
    if (e.type === "recall" && !e.hits?.length) continue;
    const last = out.at(-1);
    if (last && (e.type === "delta" || e.type === "thinking_delta") && last.type === e.type) last.text += e.text ?? "";
    else out.push({ ...e });
  }
  for (const card of out.filter((e) => e.type === "approval")) {
    const call = out.findIndex((e) => e.type === "assistant" && e.blocks?.some((b) => b.type === "tool_use" && b.id === card.toolUseId)), at = out.indexOf(card);
    if (call > at) out.splice(call, 0, ...out.splice(at, 1));
  }
  return out;
}

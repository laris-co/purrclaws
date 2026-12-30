// The recorded answers (test/contract/golden/<group>/<case>.json), the differences somebody wants (allowed.json), and
// what a new answer is against both.
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { compare, type Difference } from "./diff";
import { ALLOWED, GOLDEN } from "./paths";
import type { Ran, Recorded } from "./runner";

export type State = "ok" | "allowed" | "differs" | "missing" | "new";
/** one question's result: a case, or one row of a table (id "group/case#GET /api/x") */
export type Result = { id: string; route: string; also: string[]; state: State; differences: Difference[]; why?: string; leaks: string[]; ms: number };

const fileOf = (id: string) => join(GOLDEN, `${id}.json`);
export const recordedCase = (id: string): Recorded | null => (existsSync(fileOf(id)) ? (JSON.parse(readFileSync(fileOf(id), "utf8")) as Recorded) : null);
export function writeCase(r: Recorded): "new" | "changed" | "same" {
  const f = fileOf(r.case), text = JSON.stringify(r, null, 2) + "\n";
  const had = existsSync(f) ? readFileSync(f, "utf8") : null;
  if (had === text) return "same";
  mkdirSync(dirname(f), { recursive: true });
  writeFileSync(f, text);
  return had === null ? "new" : "changed";
}
/** take away the recorded files of a group whose case is gone */
export function dropOthers(group: string, cases: string[]): string[] {
  const dir = join(GOLDEN, group);
  if (!existsSync(dir)) return [];
  const gone = readdirSync(dir).filter((f) => f.endsWith(".json") && !cases.includes(f.slice(0, -5)));
  for (const f of gone) rmSync(join(dir, f));
  return gone.map((f) => `${group}/${f.slice(0, -5)}`);
}

// ── differences somebody wants ──
export type Allowed = { case: string; at?: string; instead?: unknown; why: string };
let list: Allowed[] | null = null;
export const allowed = (): Allowed[] => (list ??= existsSync(ALLOWED) ? (JSON.parse(readFileSync(ALLOWED, "utf8")) as { allowed: Allowed[] }).allowed : []);
const fits = (pattern: string, id: string) => new RegExp(`^${pattern.split("*").map((x) => x.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*")}(#.*)?$`).test(id);

/** the value at a path ("body.error", "stream[0].model"), replaced */
function put(v: any, at: string, x: unknown): any {
  if (!at) return x;
  const keys = at.replace(/\[(\d+)\]/g, ".$1").split(".").filter(Boolean);
  const out = structuredClone(v);
  let o = out;
  for (const k of keys.slice(0, -1)) o = o?.[k];
  if (o && typeof o === "object") o[keys.at(-1)!] = x;
  return out;
}

const notFound = (a: any) => a?.status === 501 || (a?.status === 404 && (a.body === undefined || a.body?.error === "not found") && !a.events);
/** the route is not there (yet): 501, or the 404 of an unknown path where something else was recorded */
const isMissing = (was: any, now: any): boolean => {
  if (now?.status !== undefined) return notFound(now) && !notFound(was);
  if (!now || typeof now !== "object" || !was || typeof was !== "object") return false;
  return Object.keys(now).some((k) => isMissing(was[k], now[k]));
};

function judge(id: string, was: unknown, now: unknown): Pick<Result, "state" | "differences" | "why"> {
  let differences = compare(was, now);
  if (!differences.length) return { state: "ok", differences };
  const wanted = allowed().filter((a) => fits(a.case, id));
  for (const a of wanted) {
    if ("instead" in a) {
      // the answer that is right now, in place of the recorded one
      const right = put(was, a.at ?? "", a.instead);
      if (!compare(right, now).length) return { state: "allowed", differences, why: a.why };
      differences = compare(right, now);
    } else differences = a.at ? differences.filter((d) => !(d.at === a.at || d.at.startsWith(`${a.at}.`) || d.at.startsWith(`${a.at}[`))) : [];
    if (!differences.length) return { state: "allowed", differences: compare(was, now), why: a.why };
  }
  return { state: isMissing(was, now) ? "missing" : "differs", differences };
}

/** what a case that just ran is, against its recorded answer: one result, or one for each row of a table */
export function results(r: Ran): Result[] {
  const golden = recordedCase(r.recorded.case);
  const base = { leaks: r.leaks, ms: r.ms };
  const [first = "?", ...also] = r.route;
  if (!golden) return [{ id: r.recorded.case, route: first, also, state: "new", differences: [], ...base }];
  if (r.case.kind !== "table") return [{ id: r.recorded.case, route: first, also: also.filter((x) => x !== first), ...judge(r.recorded.case, golden.answer, r.recorded.answer), ...base }];
  const was = golden.answer as Record<string, unknown>, now = r.recorded.answer as Record<string, unknown>;
  const rows = [...new Set([...Object.keys(was), ...Object.keys(now)])];
  const order = Object.keys(now);
  return rows.map((k, i) => {
    const id = `${r.recorded.case}#${k}`, route = r.route[order.indexOf(k)] ?? k;
    const one = k in was && k in now ? judge(id, was[k], now[k]) : { state: (k in now ? "new" : "differs") as State, differences: [k in now ? { at: "", now: now[k] } : { at: "", was: was[k] }] };
    return { id, route, also: [], ...one, leaks: i ? [] : r.leaks, ms: r.ms / rows.length };
  });
}

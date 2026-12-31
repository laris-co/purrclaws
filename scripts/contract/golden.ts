// The recorded answers (test/contract/golden/<group>/<case>.json), the differences somebody wants (allowed.json), and
// what a new answer is against both.
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { compare, type Difference } from "./diff";
import { ALLOWED, GOLDEN, ROOT } from "./paths";
import type { Ran, Recorded } from "./runner";

export type State = "ok" | "allowed" | "differs" | "missing" | "new";
/** one question's result: a case, or one row of a table (id "group/case#GET /api/x") */
export type Result = { id: string; route: string; also: string[]; state: State; differences: Difference[]; why?: string; leaks: string[]; ms: number };

/** these files are edited by hand, and merged: one that is broken is named */
function readJson<T>(file: string): T {
  try {
    return JSON.parse(readFileSync(file, "utf8")) as T;
  } catch (e) {
    throw new Error(`${relative(ROOT, file)} cannot be read: ${(e as Error).message}`);
  }
}
const fileOf = (id: string) => join(GOLDEN, `${id}.json`);
export const recordedCase = (id: string): Recorded | null => (existsSync(fileOf(id)) ? readJson<Recorded>(fileOf(id)) : null);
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
export const allowed = (): Allowed[] => (list ??= existsSync(ALLOWED) ? readJson<{ allowed: Allowed[] }>(ALLOWED).allowed : []);
/** the rows some answer of this run needed */
const needed = new Set<Allowed>();
/** the rows that allowed nothing in a run over everything: the difference is gone, or the row never fitted */
export const idle = (): Allowed[] => allowed().filter((a) => !needed.has(a));
/** the rows this run needed, in the order of the file */
export const used = (): Allowed[] => allowed().filter((a) => needed.has(a));
const wild = (pattern: string) => pattern.split("*").map((x) => x.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*");
export const fits = (pattern: string, id: string) => new RegExp(`^${wild(pattern)}(#.*)?$`).test(id);

/** a path as check prints it, step by step: body.error, body[0].dest, ["the export"], rows[id=x].n */
const stepsOf = (at: string): string[] => [...at.matchAll(/\["((?:[^"\\]|\\.)*)"\]|\[([^\]]+)\]|([^.[\]]+)/g)].map(([, quoted, inside, name]) => (quoted !== undefined ? (JSON.parse(`"${quoted}"`) as string) : (inside ?? name)));
const stepInto = (o: any, k: string): any => {
  const [, key, value] = /^(\w+)=(.*)$/s.exec(k) ?? [];
  return Array.isArray(o) && key ? o.find((r) => r?.[key] === value) : o?.[k];
};
/** the value at a path ("status", "body.error", "body[0].dest"), and the same thing with that value replaced */
export const valueAt = (v: any, at: string): any => stepsOf(at).reduce(stepInto, v);
function put(v: any, at: string, x: unknown): any {
  if (!at) return x;
  const steps = stepsOf(at), out = structuredClone(v);
  const holder = steps.slice(0, -1).reduce(stepInto, out);
  if (holder && typeof holder === "object") holder[steps.at(-1)!] = x;
  return out;
}

const notFound = (a: any) => a?.status === 501 || (a?.status === 404 && (a.body === undefined || a.body?.error === "not found") && !a.events);
/** the route is not there (yet): 501, or the 404 of an unknown path where something else was recorded */
const isMissing = (was: any, now: any): boolean => {
  if (now?.status !== undefined) return now.status === 501 || (notFound(now) && !notFound(was));
  if (!now || typeof now !== "object" || !was || typeof was !== "object") return false;
  return Object.keys(now).some((k) => isMissing(was[k], now[k]));
};

/** where the status is another one, the rest of that answer is too: the status and what came with it say enough */
function shorter(ds: Difference[], was: unknown, now: unknown): Difference[] {
  // (a status inside a body, a row of the audit log say, is a value like any other)
  const isAnswers = (at: string) => { const steps = stepsOf(at); return steps.at(-1) === "status" && !steps.includes("body") && !steps.includes("events"); };
  const other = ds.filter((d) => isAnswers(d.at) && typeof d.was === "number" && typeof d.now === "number").map((d) => d.at.replace(/\.?status$/, ""));
  const inside = (at: string, whole: string) => at !== (whole ? `${whole}.status` : "status") && (!whole || at.startsWith(`${whole}.`));
  return ds.filter((d) => !other.some((o) => inside(d.at, o))).map((d) => {
    const whole = other.find((o) => d.at === (o ? `${o}.status` : "status"));
    if (whole === undefined) return d;
    const { status, headers, ...rest } = (whole ? (valueAt(now, whole) ?? {}) : now) as Record<string, unknown>;
    const how = valueAt(was, d.at) === d.was ? "was recorded" : "is wanted";
    return { at: whole, say: `status ${d.was} ${how}, ${status} came${Object.keys(rest).length ? ` with ${JSON.stringify(Object.values(rest)[0]).slice(0, 160)}` : ""}` };
  });
}

/** what a server's ids look like is its own business: that one is where one was, and the same one again, is what counts */
const anyId = <T>(v: T): T => JSON.parse(JSON.stringify(v ?? null).replace(/<(?:uuid|id) (?=[\w-]+\.\d+>)/g, "<id ")) as T;
function judge(id: string, was: unknown, now: unknown): Pick<Result, "state" | "differences" | "why"> {
  (was = anyId(was)), (now = anyId(now));
  const plain = compare(was, now);
  if (!plain.length) return { state: "ok", differences: [] };
  const rows = allowed().filter((a) => fits(a.case, id)), wanted = anyId(rows);
  const many = wanted.filter((a) => a.at?.includes("*")), free = wanted.filter((a) => !("instead" in a) && !many.includes(a));
  const frees = (a: Allowed, { at, now: came }: Difference) =>
    many.includes(a) ? new RegExp(`^${wild(a.at!)}$`).test(at) && (!("instead" in a) || !compare(a.instead, came).length)
      : free.includes(a) && (!a.at || at === a.at || at.startsWith(`${a.at}.`) || at.startsWith(`${a.at}[`));
  const isFree = (d: Difference) => wanted.some((a) => frees(a, d));
  // where the answer is no longer the old one it has to be what is wanted
  const changed = (a: Allowed) => "instead" in a && !many.includes(a) && compare(valueAt(was, a.at ?? ""), valueAt(now, a.at ?? "")).length > 0;
  // how many rows a list has more is a line over those rows (diff.ts): where each of them is wanted, so is their number
  const isCount = (d: Difference) => /^\d+ in the list, \d+ came$/.test(d.say ?? "");
  const withoutBareCounts = (ds: Difference[]) => ds.filter((d) => !isCount(d) || ds.some((o) => o.at.startsWith(`${d.at}[`)));
  const against = (right: unknown) => withoutBareCounts(compare(right, now).filter((d) => !isFree(d)));
  const old = against(was), left = against(wanted.filter(changed).reduce((r, a) => put(r, a.at ?? "", a.instead), was));
  const used = wanted.filter((a) => changed(a) || plain.some((d) => frees(a, d)));
  for (const a of used) needed.add(rows[wanted.indexOf(a)]);
  if (!left.length) return { state: "allowed", differences: plain, why: [...new Set(used.map((a) => a.why))].join("; ") };
  // an answer that is neither is told against the one it is nearer to
  return { state: isMissing(was, now) ? "missing" : "differs", differences: shorter(left.length <= old.length ? left : old, was, now) };
}
/** an address no route has: its answer is the 404 itself, so a 404 there is never a route that is still to come */
const nowhere = (r: Result): Result => (r.state === "missing" && r.route === "* /api/*" && !r.differences.some((d) => / 501( |$)/.test(d.say ?? "")) ? { ...r, state: "differs" } : r);

/** what a case that just ran is, against its recorded answer: one result, or one for each row of a table */
export const results = (r: Ran): Result[] => each(r).map(nowhere);
function each(r: Ran): Result[] {
  const golden = recordedCase(r.recorded.case);
  const base = { leaks: r.leaks, ms: r.ms };
  const [first = "?", ...also] = r.route;
  // a script that is meant to stop here: allowed.json has it as { "failed": why }
  const meant = golden && r.failed ? judge(r.recorded.case, golden.answer, r.recorded.answer) : null;
  if (meant?.state === "allowed") return [{ id: r.recorded.case, route: first, also, ...meant, ...base }];
  if (golden && r.failed) return [{ id: r.recorded.case, route: first, also, state: r.hole ? "missing" : "differs", differences: [{ at: "", say: `not to its end: ${r.failed}` }], ...base }];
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

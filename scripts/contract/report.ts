// A check's result for a person (text), a program (--json) and a pull request (--report file.md).
import { lines } from "./diff";
import type { Result, State } from "./golden";

export type GroupResult = { name: string; title: string; ms: number; results: Result[]; failed?: string };
export type Print = { brief?: boolean; full?: boolean; all?: boolean };

const colour = process.env.FORCE_COLOR ? process.env.FORCE_COLOR !== "0" : Boolean(process.stdout.isTTY) && !process.env.NO_COLOR;
const c = (n: number) => (s: string) => (colour ? `\x1b[${n}m${s}\x1b[0m` : s);
export const paint = { bold: c(1), dim: c(90), red: c(31), green: c(32), yellow: c(33), blue: c(34), cyan: c(36) };
const PAINT: Record<State, (s: string) => string> = { ok: paint.green, allowed: paint.blue, differs: paint.red, missing: paint.yellow, new: paint.cyan };
const WORST: State[] = ["ok", "allowed", "new", "missing", "differs"];
const worst = (rs: Result[]) => rs.reduce<State>((w, r) => (WORST.indexOf(r.state) > WORST.indexOf(w) ? r.state : w), "ok");
const n = (x: number, one: string, many = `${one}s`) => `${x} ${x === 1 ? one : many}`;
const secs = (ms: number) => `${(ms / 1000).toFixed(ms < 9950 ? 1 : 0)} s`;

/** the results by route, in the order the cases first meet them */
export function byRoute(rs: Result[]): Map<string, Result[]> {
  const out = new Map<string, Result[]>();
  for (const r of rs) out.set(r.route, [...(out.get(r.route) ?? []), r]);
  return out;
}
/** a case nobody recorded was compared with nothing: that is not "the same" either */
export const bad = (r: Result) => r.state === "differs" || r.state === "missing" || r.state === "new" || r.leaks.length > 0;
/** the whole check: something was asked, every group ran, and nothing is bad */
export const same = (groups: GroupResult[]) => groups.some((g) => g.results.length) && !groups.some((g) => g.failed || g.results.some(bad));

const wrap = (items: string[], indent: number, width = 118) => {
  const rows = [""];
  for (const [i, x] of items.entries()) {
    const word = x + (i < items.length - 1 ? ", " : "");
    if (rows.at(-1)!.length + word.trimEnd().length > width - indent) rows.push("");
    rows[rows.length - 1] += word;
  }
  return rows.map((r) => r.trimEnd()).join(`\n${" ".repeat(indent)}`);
};

function details(r: Result, o: Print, indent = "             "): string[] {
  const out = [`${indent}${paint.bold(r.id)}${r.why ? paint.dim(`  ${r.why}`) : ""}`];
  for (const l of r.leaks) out.push(`${indent}  ${paint.red(`a secret in an answer: ${l}`)}`);
  const show = o.full ? r.differences : r.differences.slice(0, 6);
  for (const d of show) out.push(...lines(d, { was: paint.red, now: paint.green, at: paint.cyan }, o.full ? 2000 : 150).map((l, i) => `${indent}  ${i ? "  " : ""}${l}`));
  if (r.differences.length > show.length) out.push(`${indent}  ${paint.dim(`and ${r.differences.length - show.length} more (--full)`)}`);
  return out;
}

export function groupText(g: GroupResult, o: Print): string {
  const routes = byRoute(g.results);
  const fine = g.results.length && !g.failed && !g.results.some(bad);
  if (o.brief && fine) return "";
  const out = [`${paint.bold(g.name)}  ${paint.dim(`${g.title} · ${n(routes.size, "route")}, ${n(g.results.length, "case")}, ${secs(g.ms)}`)}`];
  if (g.failed) out.push(`  ${paint.red(g.failed)}`);
  const good = [...routes].filter(([, rs]) => !rs.some((r) => r.state !== "ok" || r.leaks.length)).map(([r]) => r);
  if (good.length && !o.brief) out.push(`  ${paint.green("ok")}       ${good.length > 40 && !o.all ? `${good.length} routes` : wrap(good, 11)}`);
  for (const [route, rs] of routes) {
    const w = rs.some((r) => r.leaks.length) ? "differs" : worst(rs);
    if (w === "ok" || (o.brief && w === "allowed")) continue;
    const those = rs.filter((r) => r.state !== "ok" || r.leaks.length), gone = those.filter((r) => r.state === "missing" && !r.leaks.length);
    out.push(`  ${PAINT[w](w.padEnd(7))}  ${paint.bold(route)}  ${paint.dim(rs.length === 1 ? "" : `${those.length} of ${rs.length} cases`)}`.trimEnd());
    // a route that is not there needs one line, not one for every question
    if (gone.length && !o.full) out.push(`             ${paint.dim(gone.length === those.length ? "" : `missing in ${wrap(gone.map((r) => r.id), 24)}: `)}${gone[0].differences.map((d) => d.say ?? "").filter(Boolean)[0] ?? "404 or 501"}`);
    for (const r of o.full ? those : those.filter((r) => !gone.includes(r))) {
      if (r.state === "allowed" && !r.leaks.length) out.push(`             ${r.id}  ${paint.dim(r.why ?? "")}`);
      else if (r.state === "new") out.push(`             ${r.id}  ${paint.dim("nothing recorded yet: bun scripts/contract record")}`);
      else out.push(...details(r, o));
    }
  }
  return out.join("\n") + "\n";
}

export type Totals = { routes: number; cases: number } & Record<State, number> & { leaks: number };
export function totals(rs: Result[]): Totals {
  const t: Totals = { routes: byRoute(rs).size, cases: rs.length, ok: 0, allowed: 0, differs: 0, missing: 0, new: 0, leaks: 0 };
  for (const r of rs) t[r.state]++, (t.leaks += r.leaks.length);
  return t;
}
const routesBy = (rs: Result[], s: State) => [...byRoute(rs).values()].filter((x) => worst(x) === s).length;

const COLUMNS: [string, (g: Result[]) => number, (s: string) => string][] = [
  ["routes", (r) => byRoute(r).size, (s) => s], ["cases", (r) => r.length, (s) => s], ["ok", (r) => totals(r).ok, paint.green], ["allowed", (r) => totals(r).allowed, paint.blue],
  ["differ", (r) => totals(r).differs, paint.red], ["missing", (r) => totals(r).missing, paint.yellow], ["new", (r) => totals(r).new, paint.cyan],
];
export function summary(groups: GroupResult[], target: string, ms: number): string {
  const all = groups.flatMap((g) => g.results);
  const cols = COLUMNS.filter(([name, count]) => ["routes", "cases", "ok"].includes(name) || count(all));
  const wide = Math.max(...groups.map((g) => g.name.length), 5);
  const row = (name: string, rs: Result[], bold = false) => {
    const cells = cols.map(([, count, p]) => { const v = count(rs); return v ? p(String(v).padStart(8)) : paint.dim("·".padStart(8)); });
    return `  ${bold ? paint.bold(name.padEnd(wide)) : name.padEnd(wide)}${cells.join("")}`;
  };
  const out = [paint.dim(`  ${"group".padEnd(wide)}${cols.map(([h]) => h.padStart(8)).join("")}`), ...groups.map((g) => row(g.name, g.results) + (g.failed ? `  ${paint.red("did not run")}` : "")), row("total", all, true), ""];
  const t = totals(all), broken = groups.filter((g) => g.failed).length;
  const said = [routesBy(all, "ok") && `${n(routesBy(all, "ok"), "route")} ok`, routesBy(all, "allowed") && `${routesBy(all, "allowed")} differ as wanted`, routesBy(all, "differs") && `${routesBy(all, "differs")} differ`, routesBy(all, "missing") && `${routesBy(all, "missing")} missing`, t.new && `${n(t.new, "case")} with nothing recorded`, t.leaks && `${n(t.leaks, "secret")} in answers`, broken && `${n(broken, "group")} did not run`].filter(Boolean).join(", ");
  out.push(`${same(groups) ? paint.green("the same") : paint.red("not the same")}: ${said || "nothing was asked"} ${paint.dim(`· ${n(t.cases, "case")} in ${secs(ms)} · ${target}`)}`);
  return out.join("\n");
}

export function json(groups: GroupResult[], target: string) {
  const all = groups.flatMap((g) => g.results);
  return {
    target, same: same(groups), total: totals(all),
    groups: groups.map((g) => ({
      name: g.name, ...(g.failed ? { failed: g.failed } : {}), total: totals(g.results),
      routes: [...byRoute(g.results)].map(([route, rs]) => ({ route, state: worst(rs), cases: rs.map((r) => ({ case: r.id, state: r.state, ...(r.state === "ok" ? {} : { why: r.why, differences: r.differences }), ...(r.leaks.length ? { leaks: r.leaks } : {}) })) })),
    })),
  };
}

export function markdown(groups: GroupResult[], target: string): string {
  const strip = (s: string) => s.replace(/\x1b\[\d+m/g, "");
  const cell = (rs: Result[]) => { const t = totals(rs); return `${byRoute(rs).size} | ${t.cases} | ${t.ok} | ${t.allowed} | ${t.differs} | ${t.missing}`; };
  const all = groups.flatMap((g) => g.results);
  const out = ["# Contract check", "", `\`${target}\` against the recorded answers of the Bun backend: **${same(groups) ? "the same" : "not the same"}**.`, "", "| group | routes | cases | ok | differ as wanted | differ | missing |", "|---|--:|--:|--:|--:|--:|--:|", ...groups.map((g) => `| ${g.name}${g.failed ? " (**did not run**)" : ""} | ${cell(g.results)} |`), `| **total** | ${cell(all)} |`, ""];
  const broken = groups.filter((g) => g.failed), leaks = all.filter((r) => r.leaks.length);
  if (broken.length) out.push("## Did not run", "", ...broken.flatMap((g) => [`**${g.name}**`, "", "```", g.failed!, "```", ""]));
  if (leaks.length) out.push("## A secret in an answer", "", ...leaks.map((r) => `- \`${r.route}\` ${r.id}: ${r.leaks.join(", ")}`), "");
  for (const [what, state] of [["Differs", "differs"], ["Missing", "missing"], ["Nothing recorded yet", "new"], ["Differs as wanted", "allowed"]] as const) {
    const rs = all.filter((r) => r.state === state);
    if (!rs.length) continue;
    out.push(`## ${what}`, "");
    for (const r of rs) {
      out.push(`**\`${r.route}\`** ${r.id}${r.why ? `: ${r.why}` : ""}`);
      if (state === "differs") out.push("", "```diff", ...r.differences.slice(0, 12).flatMap((d) => lines(d, { was: (s) => s, now: (s) => s, at: (s) => `@ ${s}` }).map(strip)), ...(r.differences.length > 12 ? [`@ and ${r.differences.length - 12} more`] : []), "```");
      out.push("");
    }
  }
  return out.join("\n");
}

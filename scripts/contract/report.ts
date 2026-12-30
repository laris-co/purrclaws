// A check's result for a person (text), a program (--json) and a pull request (--report file.md).
import { lines } from "./diff";
import { type Allowed, fits, type Result, type State } from "./golden";
import { routeOf } from "./routes";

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
/** why a group has too few results: its server did not start, or was gone in the middle */
const broken = (g: GroupResult) => (g.results.length ? "did not finish" : "did not run");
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

function details(r: Result, o: Print, name = r.id, indent = "             "): string[] {
  const out = [`${indent}${paint.bold(name)}${r.why ? paint.dim(`  ${r.why}`) : ""}`];
  for (const l of r.leaks) out.push(`${indent}  ${paint.red(`a secret in an answer: ${l}`)}`);
  const show = o.full ? r.differences : r.differences.slice(0, 6);
  for (const d of show) out.push(...lines(d, { was: paint.red, now: paint.green, at: paint.cyan }, o.full ? 2000 : 150).map((l, i) => `${indent}  ${i ? "  " : ""}${l}`));
  if (r.differences.length > show.length) out.push(`${indent}  ${paint.dim(`and ${r.differences.length - show.length} more (--full)`)}`);
  return out;
}

/** what a route that is not there said: `501 {"error":...}`; the whole sentence when it was another route that stopped a case */
function came(r: Result): string {
  const say = r.differences.map((d) => d.say ?? "").find(Boolean) ?? "404 or 501";
  const [, method, path, stopped] = /^not to its end: (\S+) (\S+) answered (\d{3} .*)$/s.exec(say) ?? [];
  if (stopped) return routeOf(method, path) === r.route ? stopped : say;
  const [, status, rest] = /(?:recorded|is wanted), (\d{3}) came(?: with)?(.*)$/s.exec(say) ?? [];
  return status ? `${status}${rest}` : say;
}
const row = (id: string) => id.split("#")[0];
/** the routes of a group that are not simply ok. Routes that are so in one and the same way are told once: it is one cause,
 *  most of the time. `gone`: the whole route is not there, and this is what it said */
type Told = { state: State; routes: string[]; of: number; those: Result[]; gone: string[] };
function telling(rs: Result[], o: Print): Told[] {
  const out = new Map<string, Told>();
  for (const [route, all] of byRoute(rs)) {
    const state = all.some((r) => r.leaks.length) ? "differs" : worst(all);
    if (state === "ok" || (o.brief && state === "allowed")) continue;
    const those = all.filter((r) => r.state !== "ok" || r.leaks.length);
    const said = those.length === all.length && those.every((r) => r.state === "missing" && !r.leaks.length) ? [...new Set(those.map(came))] : [];
    // what came of it (a case that needed the one before) is not worth a line
    const gone = said.some((x) => /^\d/.test(x)) ? said.filter((x) => /^\d/.test(x)) : said;
    const key = o.full ? route : JSON.stringify([state, gone.length ? gone : those.map((r) => [row(r.id), r.state, r.differences, r.why, r.leaks])]);
    const had = out.get(key);
    if (had) had.routes.push(route);
    else out.set(key, { state, routes: [route], of: all.length, those, gone });
  }
  return [...out.values()];
}
const few = (routes: string[], o: Print) => (o.all || routes.length <= 12 ? routes : [...routes.slice(0, 8), `and ${routes.length - 8} more (--all)`]);

export function groupText(g: GroupResult, o: Print): string {
  const routes = byRoute(g.results);
  const fine = g.results.length && !g.failed && !g.results.some(bad);
  if (o.brief && fine) return "";
  const out = [`${paint.bold(g.name)}  ${paint.dim(`${g.title} · ${n(routes.size, "route")}, ${n(g.results.length, "case")}, ${secs(g.ms)}`)}`];
  if (g.failed) out.push(...g.failed.split("\n").map((l) => `  ${paint.red(l)}`));
  const good = [...routes].filter(([, rs]) => !rs.some((r) => r.state !== "ok" || r.leaks.length)).map(([r]) => r);
  if (good.length && !o.brief) out.push(`  ${paint.green("ok")}       ${good.length > 40 && !o.all ? `${good.length} routes` : wrap(good, 11)}`);
  for (const t of telling(g.results, o)) {
    const one = t.routes.length === 1, name = (r: Result) => (one ? r.id : row(r.id));
    out.push(`  ${PAINT[t.state](t.state.padEnd(7))}  ${paint.bold(wrap(few(t.routes, o), 11))}  ${paint.dim(one ? (t.of === 1 ? "" : `${t.those.length} of ${t.of} cases`) : n(t.routes.length, "route"))}`.trimEnd());
    if (t.gone.length && !o.full) {
      out.push(...t.gone.map((x) => `             ${x}`));
      continue;
    }
    const gone = o.full ? [] : t.those.filter((r) => r.state === "missing" && !r.leaks.length);
    if (gone.length) out.push(`             ${paint.dim(`missing in ${wrap(gone.map(name), 24)}: `)}${came(gone[0])}`);
    for (const r of t.those.filter((r) => !gone.includes(r))) {
      if (r.state === "allowed" && !r.leaks.length) out.push(`             ${name(r)}  ${paint.dim(r.why ?? "")}`);
      else if (r.state === "new") out.push(`             ${name(r)}  ${paint.dim("nothing recorded yet: bun scripts/contract record")}`);
      else out.push(...details(r, o, name(r)));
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
  const out = [paint.dim(`  ${"group".padEnd(wide)}${cols.map(([h]) => h.padStart(8)).join("")}`), ...groups.map((g) => row(g.name, g.results) + (g.failed ? `  ${paint.red(broken(g))}` : "")), row("total", all, true), ""];
  const t = totals(all), not = ["did not run", "did not finish"].map((how) => [groups.filter((g) => g.failed && broken(g) === how).length, how] as const);
  const said = [routesBy(all, "ok") && `${n(routesBy(all, "ok"), "route")} ok`, routesBy(all, "allowed") && `${routesBy(all, "allowed")} differ as wanted`, routesBy(all, "differs") && `${routesBy(all, "differs")} differ`, routesBy(all, "missing") && `${routesBy(all, "missing")} missing`, t.new && `${n(t.new, "case")} with nothing recorded`, t.leaks && `${n(t.leaks, "secret")} in answers`, ...not.map(([k, how]) => k && `${n(k, "group")} ${how}`)].filter(Boolean).join(", ");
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
  const out = ["# Contract check", "", `\`${target}\` against the recorded answers of the Bun backend: **${same(groups) ? "the same" : "not the same"}**.`, "", "| group | routes | cases | ok | differ as wanted | differ | missing |", "|---|--:|--:|--:|--:|--:|--:|", ...groups.map((g) => `| ${g.name}${g.failed ? ` (**${broken(g)}**)` : ""} | ${cell(g.results)} |`), `| **total** | ${cell(all)} |`, ""];
  const code = (routes: string[]) => few(routes, {}).map((r) => (r.startsWith("and ") ? r.replace(" (--all)", "") : `\`${r}\``)).join(", ");
  for (const g of groups) {
    const told = telling(g.results, {});
    if (!told.length && !g.failed) continue;
    out.push(`## ${g.name}`, "");
    if (g.failed) out.push(`It ${broken(g)}:`, "", "```", g.failed, "```", "");
    for (const t of told) {
      out.push(`**${t.state === "allowed" ? "differs as wanted" : t.state === "new" ? "nothing recorded yet" : t.state}** ${code(t.routes)}${t.gone.length ? `: \`${t.gone.join("`, `")}\`` : ""}`);
      if (!t.gone.length)
        for (const r of t.those.slice(0, 8)) {
          out.push("", `${t.routes.length > 1 ? row(r.id) : r.id}${r.why ? `: ${r.why}` : ""}`);
          for (const l of r.leaks) out.push("", `**a secret in an answer: ${l}**`);
          if (r.state === "differs" || r.state === "missing") out.push("", "```diff", ...r.differences.slice(0, 12).flatMap((d) => lines(d, { was: (s) => s, now: (s) => s, at: (s) => `@ ${s}` }).map(strip)), ...(r.differences.length > 12 ? [`@ and ${r.differences.length - 12} more`] : []), "```");
        }
      if (!t.gone.length && t.those.length > 8) out.push("", `and ${n(t.those.length - 8, "case")} more`);
      out.push("");
    }
  }
  return out.join("\n");
}

/** docs/contract/parity.md: how far the server under test is, and each difference that is wanted, one line each */
export function parity(groups: GroupResult[], used: Allowed[]): string {
  const all = groups.flatMap((g) => g.results), t = totals(all);
  const cell = (s: string) => s.replaceAll("|", "\\|").replaceAll("\n", " ");
  const row = (name: string, x: Totals, broken = "") => `| ${name}${broken} | ${x.routes} | ${x.cases} | ${x.ok} | ${x.allowed} | ${x.differs + x.new} | ${x.missing} |`;
  const shown = (v: unknown) => { const s = typeof v === "string" ? v : JSON.stringify(v); return s.length > 90 ? "" : `, right: \`${s.replaceAll("`", "'")}\``; };
  // a row stands with the group of the first answer it was needed for
  const home = (a: Allowed) => groups.find((g) => g.results.some((r) => r.state === "allowed" && fits(a.case, r.id)))?.name;
  const out = [
    "# The Rust server beside the recorded answers", "",
    "Written by `bun scripts/contract check --parity docs/contract/parity.md ./target/debug/purrclaws`: do not edit it.", "",
    `Of ${t.cases} questions, ${t.ok} are answered as the Bun server answered them, ${t.allowed} differ as wanted, ${t.differs + t.new} differ, ${t.missing} are missing.`,
    "[README.md](README.md) says how the answers were recorded and how they are compared.", "",
    "| group | routes | cases | ok | allowed | differs | missing |", "|---|--:|--:|--:|--:|--:|--:|",
    ...groups.map((g) => row(`\`${g.name}\``, totals(g.results), g.failed ? ` (**${broken(g)}**)` : "")), row("**all**", t), "",
    "## The differences that are wanted", "",
    "One line for each row of [`allowed.json`](../../test/contract/allowed.json), which has the whole answers: the case, the place in",
    "the answer, what is right there when it is short, and why. A `*` stands for anything.", "",
  ];
  for (const g of groups) {
    const rows = used.filter((a) => home(a) === g.name);
    if (rows.length) out.push(`### ${g.name}`, "", ...rows.map((a) => `- \`${cell(a.case)}\`${a.at ? ` at \`${cell(a.at)}\`` : ""}${"instead" in a && a.at ? shown(a.instead) : ""}: ${a.why}`), "");
  }
  const left = groups.filter((g) => g.results.some(bad));
  if (left.length) out.push("## What is left", "", ...left.map((g) => `- \`${g.name}\`: ${[...new Set(g.results.filter(bad).map((r) => r.id))].map((id) => `\`${id.slice(g.name.length + 1)}\``).join(", ")}`), "");
  return out.join("\n");
}

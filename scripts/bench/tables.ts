// The numbers of docs/bench.json as Markdown: what `bun scripts/bench` puts between the marks in docs/bench.md.
import type { Times } from "./index";

type Mem = { own: number; all: number; programs: number; threads: number; files: number };
type By = Times & { perSecond: number; errors: number };
export type One = {
  start: { first: number; again: number; firstList: number; huge: number };
  memory: { rest: Mem; busy: Mem; after: Mem; died: boolean; idleCpu: number; cpuS: number };
  huge: { ms: Times; failed: number; mb: number; before: number; most: number; after: number; died: boolean };
  routes: { rows: { name: string; kb: number; by: Record<string, By> }[]; after: Mem };
  events: { listeners: number; connected: number; heard: Times; last: Times; kbEach: number };
  turns30: { ms: number; slowest: number; first: Times; each: Times; errors: number; beside: Times; memory: Mem };
  turns: { turns: number; each: Times; errors: number; before: Mem; after: Mem; own: number[] };
  slow: { mb: number; fastMs: number; before: number; most: number; after: number; read: number; beside: Times };
  terminals: { terminals: number; ms: number; opened: Times; echoed: Times; errors: number; before: Mem; during: Mem; after: Mem };
};
export type Both = { when: string; machine: { cpu: string; cores: number; serverCores: number; gb: number; bun: string }; rust: One; bun: One };

/** as many digits as say something */
export const n = (x: number) => (x >= 100 ? Math.round(x).toLocaleString("en-US") : x >= 10 ? x.toFixed(0) : x >= 1 ? x.toFixed(1) : x.toFixed(2));
const table = (head: string[], rows: (string | number)[][]) =>
  [`| ${head.join(" | ")} |`, `|${head.map((_, i) => (i ? "---:" : "---")).join("|")}|`, ...rows.map((r) => `| ${r.join(" | ")} |`)].join("\n");

export function tables(all: Both): string {
  const { rust: r, bun: b, machine: m } = all;
  const two = (title: string, rows: [string, (s: One) => number | string][]) =>
    `### ${title}\n\n${table(["", "Rust", "Bun"], rows.map(([name, of]) => [name, ...[r, b].map((s) => { const v = of(s); return typeof v === "number" ? (Number.isInteger(v) && v < 100 ? String(v) : n(v)) : v; })]))}`;
  const routes = table(
    ["route (ms: median / p95)", "KB", "Rust 1", "Bun 1", "Rust 20", "Bun 20", "Rust 200", "Bun 200"],
    r.routes.rows.map((row, i) => {
      const other = b.routes.rows[i]!;
      const cell = (x: By) => `${n(x.p50)} / ${n(x.p95)}${x.errors ? ` (${x.errors} errors)` : ""}`;
      return [row.name, n(row.kb), ...["1", "20", "200"].flatMap((many) => [cell(row.by[many]!), cell(other.by[many]!)])];
    }),
  );
  const errors = (s: One) => s.routes.rows.reduce((t, row) => t + Object.values(row.by).reduce((e, x) => e + x.errors, 0), 0);
  return [
    `Measured on ${all.when}: ${m.cpu}, ${m.cores} threads, ${m.gb} GB, the server on ${m.serverCores} of them; Bun ${m.bun}.\n`,
    two("Start (ms)", [
      ["from start to the first answer, a new home", (s) => s.start.first],
      ["the same, a home it has seen", (s) => s.start.again],
      ["the first list of sessions", (s) => s.start.firstList],
      ["the first look at the talk of 300 MB (see below)", (s) => s.start.huge],
    ]),
    two("Memory (MB; with every program the server runs)", [
      ["at rest", (s) => s.memory.rest.all],
      ["after an hour of use pressed into minutes", (s) => s.memory.busy.all],
      ["ten seconds later", (s) => s.memory.after.all],
      ["programs running then", (s) => s.memory.after.programs],
      ["processor seconds that hour took", (s) => s.memory.cpuS],
      ["after the 12 routes at 1, 20 and 200 at once", (s) => s.routes.after.all],
      ["threads of the server then", (s) => s.routes.after.threads],
    ]),
    `### The 12 busiest routes, at 1, 20 and 200 requests at once\n\n${routes}\n\nErrors: Rust ${errors(r)}, Bun ${errors(b)}.`,
    two(`${r.events.listeners} pages listening to /api/events`, [
      ["all of them connected (ms)", (s) => s.events.connected],
      ["one hears of a new task, median (ms)", (s) => s.events.heard.p50],
      ["one hears of it, p95 (ms)", (s) => s.events.heard.p95],
      ["memory for each listener (KB)", (s) => s.events.kbEach],
    ]),
    two("30 turns at once, scripted engine (five times; the middle one)", [
      ["all 30 done (ms)", (s) => s.turns30.ms],
      ["the slowest of the five (ms)", (s) => s.turns30.slowest],
      ["first words, median (ms)", (s) => s.turns30.first.p50],
      ["first words, p95 (ms)", (s) => s.turns30.first.p95],
      ["the list of sessions meanwhile, p95 (ms)", (s) => s.turns30.beside.p95],
      ["memory with all of them running (MB)", (s) => s.turns30.memory.all],
      ["errors", (s) => `${s.turns30.errors}`],
    ]),
    two(`${r.turns.turns.toLocaleString("en-US")} turns, one after another`, [
      ["a turn, median (ms)", (s) => s.turns.each.p50],
      ["a turn, p95 (ms)", (s) => s.turns.each.p95],
      ["memory before (MB)", (s) => s.turns.before.all],
      ["memory after (MB)", (s) => s.turns.after.all],
      ["the server alone at each tenth (MB)", (s) => s.turns.own.map((x) => Math.round(x)).join(" ")],
      ["errors", (s) => `${s.turns.errors}`],
    ]),
    two(`A slow reader: an answer of ${r.slow.mb} MB, read at about 1 MB a second for 8 seconds`, [
      ["the same answer read at full speed first (ms)", (s) => s.slow.fastMs],
      ["memory before (MB)", (s) => s.slow.before],
      ["the most while it was read (MB)", (s) => s.slow.most],
      ["another request meanwhile, median (ms)", (s) => s.slow.beside.p50],
      ["another request meanwhile, the slowest (ms)", (s) => s.slow.beside.max],
    ]),
    two(`${r.terminals.terminals} terminals`, [
      ["all of them open (ms)", (s) => s.terminals.ms],
      ["a typed line comes back, median (ms)", (s) => s.terminals.echoed.p50],
      ["a typed line comes back, p95 (ms)", (s) => s.terminals.echoed.p95],
      ["memory before (MB)", (s) => s.terminals.before.all],
      ["with them open (MB)", (s) => s.terminals.during.all],
      ["errors", (s) => `${s.terminals.errors}`],
    ]),
    two("Five people open the talk of 300 MB in the same moment (not the same answer: see below)", [
      ["what each gets (MB)", (s) => s.huge.mb],
      ["until the slowest has it (ms)", (s) => s.huge.ms.max],
      ["memory before (MB)", (s) => s.huge.before],
      ["the most while they got it (MB)", (s) => s.huge.most],
      ["ten seconds later (MB)", (s) => s.huge.after],
    ]),
  ].join("\n\n") + "\n";
}

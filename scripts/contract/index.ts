#!/usr/bin/env bun
// The contract: what the Bun backend answers, written down, and a check of another server against it.
// docs/contract/README.md says how to use it; `bun scripts/contract` alone prints the commands.
import { availableParallelism, homedir } from "node:os";
import { existsSync, writeFileSync, writeSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { groups as all } from "./cases/index";
import { writeTables } from "./docs";
import { allowed, dropOthers, idle, recordedCase, results, used, writeCase, type Result } from "./golden";
import { ROOT, ROUTES, WORLDS } from "./paths";
import { groupText, json, markdown, paint, parity, same, summary, type GroupResult } from "./report";
import { fromServer, routeOf, routes } from "./routes";
import { runGroup, type Group, type Ran } from "./runner";
import { INSTALL_OMP, OMP, ompModules } from "./engines";
import { noRoom, sweep } from "./seed";
import { byAddress, serve } from "./serve";
import { BUN, BUN_SERVER, bunBinary, start, stopOnSignals } from "./server";

const HELP = `The contract: what the Bun backend answers, and a check of another server against it.

  bun scripts/contract check <command that starts a server>   ask it every recorded question, compare
  bun scripts/contract serve <command | bun>                  a server on a fresh copy of the test home; prints its address
  bun scripts/contract check <that address>                   the same check for a server that runs already
  bun scripts/contract record                                 write down what the Bun backend answers now
  bun scripts/contract list                                   the groups and their cases

The server gets the test home in HOME, PURRBOT_DATA_DIR ..., and its port in PURRBOT_PORT (scripts/contract/server.ts).
The questions write, delete and reset: a server on any other home is refused, and asked nothing.

  --group rooms,tasks   only these groups          --only rooms/new   only the cases with this in their name
  --brief               only what is not the same  --full             every difference in full
  --all                 name every route           --json             one JSON object
  --report out.md       write the result as Markdown
  --parity out.md       write how far the server is, and each wanted difference in one line (docs/contract/parity.md)
  --env NAME=value      more environment for the server (repeat it for more)
  --jobs 4              servers at once            --keep             leave the homes and logs there
  --                    all that follows is the server's command, also an option named like one of these`;

type Args = { command: string[]; group: string[]; only: string | null; env: Record<string, string>; jobs: number; report: string | null; parity: string | null } & Record<"json" | "brief" | "full" | "all" | "keep", boolean>;
function read(argv: string[]): Args {
  const a: Args = { command: [], group: [], only: null, env: {}, jobs: Math.max(2, Math.floor(availableParallelism() / 2)), report: null, parity: null, json: false, brief: false, full: false, all: false, keep: false };
  const value = (i: number, name: string) => argv[i] ?? fail(`${name} needs a value`);
  // our own options may stand before or after the command, which keeps every other one; after -- all of it is the command's
  for (let i = 0; i < argv.length; i++) {
    const [name, inline] = argv[i].startsWith("--") ? argv[i].split(/=(.*)/s) : [argv[i], undefined];
    const take = () => inline ?? value(++i, name);
    if (argv[i] === "--") { a.command.push(...argv.slice(i + 1)); break; }
    else if (name === "--group") a.group.push(...take().split(","));
    else if (name === "--only") a.only = take();
    else if (name === "--report") a.report = resolve(take());
    else if (name === "--parity") a.parity = resolve(take());
    else if (name === "--jobs") a.jobs = Math.floor(Number(take()));
    else if (name === "--env") { const [k, v = ""] = (inline ?? value(++i, name)).split(/=(.*)/s); a.env[k] = v; }
    else if (/^--(json|brief|full|all|keep)$/.test(name)) a[name.slice(2) as "json"] = true;
    else if (name.startsWith("--") && !a.command.length) fail(`no option ${name}\n${HELP}`);
    else a.command.push(argv[i]);
  }
  if (!(a.jobs >= 1)) fail("--jobs needs a number, 1 or more");
  if (a.report && !existsSync(dirname(a.report))) fail(`no folder for the report:\n  mkdir -p ${dirname(a.report)}`);
  return a;
}
function fail(why: string, code = 2): never {
  console.error(paint.red(why));
  process.exit(code);
}
/** what is printed, which the program waits for before it ends */
let printed: Promise<void> = Promise.resolve();
/** Written piece by piece, because `--json | jq` got broken JSON from bun 1.4.2 on Linux: of what does not fit into a pipe at once
 *  (64 KB), console.log loses the rest when the program ends, and Bun.write writes the beginning twice */
const print = (text: string) =>
  void (printed = printed.then(async () => {
    const bytes = Buffer.from(`${text}\n`);
    for (let at = 0; at < bytes.length; )
      try {
        at += writeSync(1, bytes, at);
      } catch (e) {
        if ((e as { code?: string }).code !== "EAGAIN") return; // the reader has gone away
        await Bun.sleep(5);
      }
  }));
function pick(a: Args): Group[] {
  const inGroup = a.only?.includes("/") ? [a.only.split("/")[0]] : [];
  const want = [...a.group, ...inGroup];
  const named = (g: Group, w: string) => g.name === w || (g.name.startsWith(w) && !all.some((x) => x.name === w));
  // a name that fits nothing is a typing error, and a check that left it out would say "the same"
  const wrong = want.filter((w) => !w || !all.some((g) => named(g, w)));
  if (wrong.length) fail(`no group ${wrong.map((w) => `"${w}"`).join(", ")}. There are: ${all.map((g) => g.name).join(", ")}\n  bun scripts/contract list`);
  const some = all.filter((g) => !want.length || want.some((w) => named(g, w)));
  const name = a.only?.split("/").at(-1);
  if (!name) return some;
  const having = some.filter((g) => g.cases.some((c) => c.name.includes(name)));
  if (!having.length) fail(`no case with "${name}" in its name${want.length ? ` in ${some.map((g) => g.name).join(", ")}` : ""}. The names are in:\n  bun scripts/contract list${want.length ? ` --group ${some.map((g) => g.name).join(",")}` : ""}`);
  return having;
}
const wanted = (a: Args) => (name: string) => !a.only || name.includes(a.only.split("/").at(-1)!);

/** run the groups, each on a server with a fresh home of its own, and hand over what every case answered */
async function ask(a: Args, groups: Group[], each: (g: Group, r: Ran) => void, done: (g: Group, ms: number, failed?: string) => void, recording = false) {
  const url = a.command.length === 1 && /^https?:/.test(a.command[0]) ? a.command[0] : null;
  const want = wanted(a);
  const run = async (g: Group, server: Parameters<typeof runGroup>[1]) => {
    // a single case still needs the ones before it: they are asked, and not shown
    const last = g.cases.filter((c) => want(c.name)).at(-1);
    await runGroup(g, server, routeOf, (r) => want(r.case.name) && each(g, r), (c) => c === last, recording ? undefined : recordedCase);
  };
  if (url) {
    const there = await byAddress(url).catch((e) => fail((e as Error).message));
    if (!there.fresh) console.error(paint.yellow(`this server was not started by "serve": one home for all groups, so a group may see what an earlier one wrote`));
    for (const g of groups) {
      const t0 = performance.now();
      if (g.layer && !there.fresh) { done(g, 0, "needs a home of its own: start the server with \"serve\""); continue; }
      try {
        await run(g, there.fresh ? await there.fresh(g.name, g.layer) : there.place);
        done(g, performance.now() - t0);
      } catch (e) {
        done(g, performance.now() - t0, (e as Error).message);
      }
    }
    return;
  }
  const queue = [...groups];
  let started = 0;
  await Promise.all(Array.from({ length: Math.min(a.jobs, queue.length) }, async () => {
    for (let g = queue.shift(); g; g = queue.shift()) {
      const t0 = performance.now();
      try {
        const s = await start(a.command, { name: g.name, layer: g.layer, env: a.env, keep: a.keep });
        started++;
        try {
          await run(g, s);
        } catch (e) {
          const how = await s.ended();
          throw how ? new Error(`the server ended ${how}: ${(e as Error).message}`) : e;
        } finally {
          await s.stop();
        }
        if (a.keep) console.error(paint.dim(`${g.name}: ${s.dir}`));
        done(g, performance.now() - t0);
      } catch (e) {
        done(g, performance.now() - t0, (e as Error).message);
        // a server that has never started will not do it for the next group either
        if (!started) for (const left of queue.splice(0)) done(left, 0, (e as Error).message);
      }
    }
  }));
}

async function check(a: Args): Promise<number> {
  if (!a.command.length) fail(`what shall I check? A command that starts a server, or its address:\n  bun scripts/contract check ./target/debug/purrclaws\n  bun scripts/contract check bun`);
  try {
    allowed(); // read before anything starts: a merge may have left its marks in it
  } catch (e) {
    fail((e as Error).message);
  }
  // turns on omp run in the real one here: without it they are "omp is missing", whatever the server does
  if (a.command[0] !== BUN_SERVER && !ompModules()) console.error(paint.yellow(`omp ${OMP} is not on this computer, so everything on omp will differ:\n  ${INSTALL_OMP}`));
  const groups = pick(a), t0 = performance.now();
  const got = new Map<string, GroupResult>(groups.map((g) => [g.name, { name: g.name, title: g.title, ms: 0, results: [] as Result[] }]));
  let next = 0;
  const finished = new Set<string>(), whys = new Set<string>();
  // the groups run at the same time and are told in their own order
  const tell = () => {
    for (; next < groups.length && finished.has(groups[next].name); next++) {
      const g = got.get(groups[next].name)!, why = g.failed?.replace(/\d+/g, "").replaceAll(WORLDS, "");
      // the same reason, group after group: once is enough, the table at the end names them all
      const again = why !== undefined && whys.has(why);
      if (why) whys.add(why);
      if (again && !g.results.length) continue;
      const text = a.json ? "" : groupText(g, a);
      if (text) print(text);
    }
  };
  await ask(a, groups, (g, r) => got.get(g.name)!.results.push(...results(r)), (g, ms, failed) => {
    Object.assign(got.get(g.name)!, { ms, failed });
    finished.add(g.name);
    tell();
  });
  // it goes into pull requests: no path of whoever ran it
  const list = [...got.values()], target = a.command.join(" ").replaceAll(`${ROOT}/`, "").replaceAll(homedir(), "~");
  if (a.json) print(JSON.stringify(json(list, target), null, 2));
  else print(summary(list, target, performance.now() - t0));
  // (asked of the Bun server nothing differs, and no row is needed)
  if (groups.length === all.length && !a.only && a.command[0] !== BUN_SERVER)
    for (const r of idle()) console.error(paint.dim(`allowed.json: nothing differs any more at ${r.case}${r.at ? ` ${r.at}` : ""}`));
  if (a.report) writeFileSync(a.report, markdown(list, target));
  if (a.parity) writeFileSync(a.parity, parity(list, used()));
  return same(list) ? 0 : 1;
}

async function record(a: Args): Promise<number> {
  if (!a.command.length) a.command = [BUN_SERVER];
  const ours = a.command[0] === BUN_SERVER;
  if (ours && !bunBinary().includes(BUN) && Bun.version !== BUN) console.error(paint.yellow(`the answers are recorded with bun ${BUN}; this is ${Bun.version} (CONTRACT_BUN names another)`));
  if (ours && !existsSync(join(ROOT, "dist", "index.html"))) fail("the web page is not built, and it is part of the answers:\n  bun --bun vite build");
  if (ours) {
    const s = await start(a.command, { name: "routes" });
    const now = `[\n${(await fromServer(s.base)).map((r) => `  ${JSON.stringify(r)}`).join(",\n")}\n]\n`;
    writeFileSync(ROUTES, now);
    await Bun.write(join(ROOT, "docs", "contract", "openapi.json"), JSON.stringify(await (await fetch(`${s.base}/openapi/json`)).json(), null, 1) + "\n");
    await s.stop();
  }
  const groups = pick(a), count = { new: 0, changed: 0, same: 0 }, wrong: string[] = [];
  await ask(a, groups, (_g, r) => {
    if (r.failed) return void wrong.push(`${r.recorded.case}: ${r.failed}`);
    for (const l of r.leaks) wrong.push(`${r.recorded.case}: a secret in an answer: ${l}`);
    const how = writeCase(r.recorded);
    count[how]++;
    if (how !== "same") print(`${how === "new" ? paint.cyan("new    ") : paint.yellow("changed")}  ${r.recorded.case}`);
  }, (g, _ms, failed) => void (failed && wrong.push(`${g.name}: ${failed}`)), true);
  const gone = a.only ? [] : groups.flatMap((g) => dropOthers(g.name, g.cases.map((c) => c.name)));
  for (const x of gone) print(`${paint.dim("gone   ")}  ${x}`);
  writeTables();
  for (const w of wrong) print(`${paint.red("failed ")}  ${w}`);
  print(`${count.new} new, ${count.changed} changed, ${count.same} as they were${gone.length ? `, ${gone.length} gone` : ""}`);
  return wrong.length ? 1 : 0;
}

function show(a: Args): number {
  for (const g of pick(a)) {
    print(`${paint.bold(g.name)}  ${paint.dim(`${g.title} · issue ${g.issues.map((n) => `#${n}`).join(", ")}`)}`);
    for (const c of g.cases) print(`  ${c.name.padEnd(38)} ${paint.dim(c.kind === "one" ? routeOf(c.method, c.path) : c.kind === "table" ? `${c.rows.length} requests` : c.routes.join(", "))}`);
  }
  const rows = all.reduce((n, g) => n + g.cases.reduce((k, c) => k + (c.kind === "table" ? c.rows.length : 1), 0), 0);
  print(`\n${all.length} groups, ${all.reduce((n, g) => n + g.cases.length, 0)} recorded files, ${rows} cases, ${routes().length} routes`);
  return 0;
}

const [what, ...rest] = process.argv.slice(2);
const args = read(rest);
if (what === "check" || what === "record" || what === "serve") {
  const why = noRoom();
  if (why) fail(why);
  sweep();
}
const commands: Record<string, () => Promise<number> | number> = {
  check: () => check(args), record: () => record(args), list: () => show(args), docs: () => (writeTables(), 0),
  serve: () => serve(args.command.length ? args.command : fail("serve what? bun, or a command:\n  bun scripts/contract serve bun"), { env: args.env, keep: args.keep }),
};
stopOnSignals();
if (!what || !commands[what]) {
  console.log(HELP);
  process.exit(what && what !== "help" && what !== "--help" ? 2 : 0);
}
let code: number;
try {
  code = await commands[what]();
} catch (e) {
  // a server that does not start is no fault of this program: its words are enough
  if (what !== "serve" && what !== "record") throw e;
  fail((e as Error).message, 1);
}
await printed;
process.exit(code);

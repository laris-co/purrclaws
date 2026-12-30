#!/usr/bin/env bun
// Do the tests say the same every time? Runs all of them again and again while the machine is kept busy on purpose, and
// lists what failed, which tests are slow, and what a run leaves behind (programs that still run, folders in the
// temporary folder). Linux only: it looks into /proc.
//
//   bun scripts/steady.ts                    20 runs of the Rust workspace beside 24 busy loops
//   bun scripts/steady.ts --runs 3 --load 0  three runs on the machine as it is
//   bun scripts/steady.ts --bun              the bun tests instead (or: --bun test/web)
//   --json <file>                            the numbers as JSON
//
// The busy loops are nice (15) and end by themselves after 15 minutes, whatever happens to this program.
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, writeFileSync } from "node:fs";
import { availableParallelism, loadavg, tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";

const { values: o, positionals } = parseArgs({
  options: { runs: { type: "string", default: "20" }, load: { type: "string", default: "24" }, bun: { type: "boolean" }, json: { type: "string" } },
  allowPositionals: true,
});
const LOAD_ENDS = 15 * 60;
const load = Math.min(Number(o.load), 24);
const root = mkdtempSync(join(tmpdir(), "steady-"));
const mark = `STEADY_RUN=${root}`;

const loops = Array.from({ length: load }, () => Bun.spawn(["timeout", String(LOAD_ENDS), "nice", "-n", "15", "sh", "-c", "while :; do :; done"]));
const quiet = () => loops.forEach((l) => l.kill());
process.on("exit", quiet);
for (const s of ["SIGINT", "SIGTERM"] as const) process.on(s, () => process.exit(1));

/** Programs of a run that still live: they have its variable, or stand in its temporary folder. One started with neither
 *  (no variables, another folder) is not seen: `ps` before and after shows that one. */
function left(tmp: string): string[] {
  const read = (f: () => string) => {
    try {
      return f();
    } catch {
      return "";
    }
  };
  return readdirSync("/proc")
    .filter((p) => /^\d+$/.test(p) && Number(p) !== process.pid)
    .filter((p) => read(() => readFileSync(`/proc/${p}/environ`, "utf8")).includes(mark) || read(() => readlinkSync(`/proc/${p}/cwd`)).startsWith(tmp))
    .map((p) => read(() => readFileSync(`/proc/${p}/cmdline`, "utf8")).replaceAll("\0", " ").trim())
    .filter(Boolean);
}

type Run = { seconds: number; passed: number; failed: string[]; programs: string[]; folders: string[]; load: number };
const times = new Map<string, number[]>();

async function run(cmd: string[], env: Record<string, string>): Promise<{ code: number; text: string }> {
  const p = Bun.spawn(cmd, { env: { ...process.env, ...env }, stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
  return { code: await p.exited, text: `${err}\n${out}` };
}

/** The tests of a cargo run: `test a::b ... ok <0.012s>`, or `... ok (1.2 s)` from a test program with its own main. */
function read(text: string, file: string) {
  const failed = new Set<string>();
  let passed = 0;
  for (const m of text.matchAll(/^test (\S+) (?:- .*)?\.\.\. (ok|FAILED)(?: [<(]([\d.]+) ?s[>)])?/gm)) {
    const [, name, how, s] = m;
    if (how === "ok") passed++;
    else failed.add(name!);
    if (s) times.set(name!, [...(times.get(name!) ?? []), Number(s)]);
  }
  for (const m of text.matchAll(/^\(fail\) (.*?)(?: \[[\d.]+ms\])?$/gm)) failed.add(m[1]!);
  passed ||= Number(text.match(/^\s*(\d+) pass$/m)?.[1] ?? 0);
  if (failed.size) writeFileSync(file, text);
  return { passed, failed: [...failed] };
}

const host = o.bun ? "" : (await run(["rustc", "-vV"], {})).text.match(/host: (.*)/)![1]!.trim();
const RUNNER = `CARGO_TARGET_${host.toUpperCase().replaceAll("-", "_")}_RUNNER`;
if (!o.bun) {
  const b = await run(["cargo", "test", "--workspace", "--no-run"], {});
  if (b.code) throw new Error(b.text);
}

const runs: Run[] = [];
for (let n = 1; n <= Number(o.runs); n++) {
  const tmp = join(root, String(n));
  mkdirSync(tmp);
  const env = { STEADY_RUN: root, TMPDIR: tmp };
  const t = performance.now();
  let r: { code: number; text: string };
  if (o.bun) r = await run(["bun", "test", ...positionals], env);
  else {
    // the time of each test is an unstable option of the test programs: only they get the variable that allows it
    r = await run(["cargo", "test", "--workspace", "--no-fail-fast", "--lib", "--bins", "--tests", "--", "-Zunstable-options", "--report-time"], { ...env, [RUNNER]: "env RUSTC_BOOTSTRAP=1" });
    const doc = await run(["cargo", "test", "--workspace", "--doc"], env);
    r = { code: r.code || doc.code, text: `${r.text}\n${doc.text}` };
  }
  const seconds = (performance.now() - t) / 1000;
  // what was told to go may need a moment for it
  await Bun.sleep(2000);
  const { passed, failed } = read(r.text, join(root, `${n}.log`));
  if (r.code && !failed.length) {
    failed.push("(no test named)");
    writeFileSync(join(root, `${n}.log`), r.text);
  }
  const one: Run = { seconds, passed, failed, programs: left(tmp), folders: readdirSync(tmp), load: loadavg()[0]! };
  runs.push(one);
  console.log(
    `run ${String(n).padStart(2)}  ${seconds.toFixed(1).padStart(6)} s  ${passed} passed  ${failed.length} failed  left: ${one.programs.length} programs, ${one.folders.length} folders  load ${one.load.toFixed(0)}${failed.map((f) => `\n        FAILED ${f}`).join("")}`,
  );
}
quiet();

const middle = (v: number[]) => v.toSorted((a, b) => a - b)[v.length >> 1]!;
const slow = [...times].map(([name, v]) => ({ name, middle: middle(v), most: Math.max(...v) })).sort((a, b) => b.middle - a.middle);
const count = (all: string[]) => Object.entries(Object.groupBy(all, (x) => x)).map(([k, v]) => `${String(v!.length).padStart(4)} x ${k}`);
console.log(`\n${runs.filter((r) => r.failed.length).length} of ${runs.length} runs failed; a run took ${middle(runs.map((r) => r.seconds)).toFixed(1)} s (${load} busy loops, ${availableParallelism()} threads)`);
const names = count(runs.flatMap((r) => r.failed));
if (names.length) console.log(`failed:\n${names.join("\n")}`);
const stayed = count(runs.flatMap((r) => r.programs).map((p) => p.replaceAll(/\/\S*\//g, "…/").slice(0, 110)));
if (stayed.length) console.log(`programs that outlived a run:\n${stayed.join("\n")}`);
if (slow.length) console.log(`slowest tests (middle, most):\n${slow.slice(0, 12).map((s) => `${s.middle.toFixed(2).padStart(7)} s ${s.most.toFixed(2).padStart(7)} s  ${s.name}`).join("\n")}`);
console.log(`logs of failed runs: ${root}`);
if (o.json) writeFileSync(o.json, JSON.stringify({ runs, slow }, null, 1));
process.exit(runs.some((r) => r.failed.length) ? 1 : 0);

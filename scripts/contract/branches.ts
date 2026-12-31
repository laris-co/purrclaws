#!/usr/bin/env bun
// Which branches of the Bun server's routes does no recorded question run? A copy of the repo gets a counter in every
// function, `if`, `else`, `? :`, `case` and `catch` of server/routes, the Bun server there is asked every question, and
// what never counted is written down.
//
//   bun --bun vite build && bun scripts/contract/branches.ts      writes docs/contract/branches.md
import { cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseSync } from "vite";

const ROOT = join(import.meta.dir, "../..");
type Spot = { file: string; line: number; kind: string; code: string };

/** the source with a counter at the start of every branch; `spots` learns what each number stands for */
export function instrument(file: string, source: string, spots: Spot[], hits: string): string {
  const parsed = parseSync(file, source);
  if (parsed.errors.length) throw new Error(`${file}: ${parsed.errors[0]!.message}`);
  const lines = source.split("\n");
  const edits: { at: number; open: boolean; depth: number; text: string }[] = [];
  const spot = (node: any, kind: string) => {
    const line = source.slice(0, node.start).split("\n").length;
    return spots.push({ file, line, kind, code: lines[line - 1]!.trim() }) - 1;
  };
  const insert = (at: number, open: boolean, depth: number, text: string) => edits.push({ at, open, depth, text });
  /** a statement or an expression that is a branch of its own */
  const count = (node: any, kind: string, depth: number) => {
    const call = `__branch(${spot(node, kind)})`;
    if (node.type === "BlockStatement") return insert(node.start + 1, true, depth, `${call};`);
    const statement = /Statement$|Declaration$/.test(node.type) && node.type !== "ParenthesizedExpression";
    insert(node.start, true, depth, statement ? `{${call};` : `(${call}, `);
    insert(node.end, false, depth, statement ? "}" : ")");
  };
  const walk = (n: any, depth: number) => {
    if (Array.isArray(n)) return n.forEach((c) => walk(c, depth));
    if (!n || typeof n.type !== "string") return;
    if (/^(FunctionDeclaration|FunctionExpression|ArrowFunctionExpression)$/.test(n.type) && n.body) count(n.body, "function", depth);
    if (n.type === "IfStatement") {
      count(n.consequent, "if", depth);
      // an `else if` is counted by its own `if`
      if (n.alternate && n.alternate.type !== "IfStatement") count(n.alternate, "else", depth);
    }
    if (n.type === "ConditionalExpression") count(n.consequent, "? yes", depth), count(n.alternate, ": no", depth);
    if (n.type === "CatchClause") count(n.body, "catch", depth);
    if (n.type === "SwitchCase" && n.consequent.length) insert(n.consequent[0].start, true, depth, `__branch(${spot(n, "case")});`);
    for (const v of Object.values(n)) if (v && typeof v === "object") walk(v, depth + 1);
  };
  walk(parsed.program, 0);
  // at one place: what closes comes first, the inner one before the outer; then what opens, the outer one first
  edits.sort((a, b) => a.at - b.at || Number(a.open) - Number(b.open) || (a.open ? a.depth - b.depth : b.depth - a.depth));
  let out = "", from = 0;
  for (const e of edits) (out += source.slice(from, e.at) + e.text), (from = e.at);
  const head = `import { appendFileSync as __append } from "node:fs";\nvar __seen: Set<number>;\nfunction __branch(i: number) { if (!(__seen ??= new Set()).has(i)) __seen.add(i), __append(${JSON.stringify(hits)}, i + "\\n"); }\n`;
  return head + out + source.slice(from);
}

export function report(spots: Spot[], hit: Set<number>): string {
  const out = [
    "# Branches of the Bun server's routes that no recorded question runs", "",
    "Written by `bun scripts/contract/branches.ts`: do not edit it. Line numbers are those of the day it was written.",
    "Counted: every function, `if`, `else`, both sides of `? :`, `case` and `catch` in `server/routes`. Not counted: an `if`",
    "without `else` that never was false, and `&&`, `||`, `??`. A branch that is listed was never asked for, so nothing",
    "says that the Rust server does the same there.", "",
  ];
  const ran = spots.filter((_, i) => hit.has(i)).length;
  out.push(`**${spots.length - ran} of ${spots.length} branches have no case** (${ran} run).`, "");
  for (const file of [...new Set(spots.map((s) => s.file))].sort()) {
    const all = spots.filter((s) => s.file === file);
    const left = spots.map((s, i) => ({ ...s, i })).filter((s) => s.file === file && !hit.has(s.i)).sort((a, b) => a.line - b.line);
    if (!left.length) continue;
    out.push(`## ${file}: ${left.length} of ${all.length}`, "");
    const code = (c: string) => (c.length > 100 ? `${c.slice(0, 99)}…` : c).replaceAll("`", "'");
    out.push(...left.map((s) => `- ${s.line} (${s.kind}): \`${code(s.code)}\``), "");
  }
  return out.join("\n");
}

if (import.meta.main) {
  const copy = mkdtempSync(join(tmpdir(), "branches-"));
  const git = Bun.spawnSync(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: ROOT });
  for (const f of git.stdout.toString().split("\0").filter(Boolean)) {
    mkdirSync(join(copy, f, ".."), { recursive: true });
    cpSync(join(ROOT, f), join(copy, f), { dereference: false, recursive: true });
  }
  symlinkSync(join(ROOT, "node_modules"), join(copy, "node_modules"));
  cpSync(join(ROOT, "dist"), join(copy, "dist"), { recursive: true });
  const hits = join(copy, "hits");
  writeFileSync(hits, "");
  const spots: Spot[] = [];
  for (const f of readdirSync(join(ROOT, "server/routes")).filter((f) => f.endsWith(".ts")).sort()) {
    const file = `server/routes/${f}`;
    writeFileSync(join(copy, file), instrument(file, readFileSync(join(ROOT, file), "utf8"), spots, hits));
  }
  const check = Bun.spawnSync([process.execPath, "scripts/contract/index.ts", "check", "bun", "--brief"], { cwd: copy, stdout: "inherit", stderr: "inherit" });
  const hit = new Set(readFileSync(hits, "utf8").split("\n").filter(Boolean).map(Number));
  const out = join(ROOT, "docs/contract/branches.md");
  writeFileSync(out, report(spots, hit));
  rmSync(copy, { recursive: true });
  console.log(`${spots.length - hit.size} of ${spots.length} branches have no case: ${out}`);
  if (check.exitCode) console.error("the counted copy did not answer as recorded: the list may be too long; see the lines above");
  process.exit(check.exitCode);
}

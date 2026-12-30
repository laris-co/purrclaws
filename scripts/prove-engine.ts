#!/usr/bin/env bun
// prove-engine.ts [--url http://127.0.0.1:4747] [--cwd <scratch folder>] [--engine <id>]
// Proof of what a turn really runs, from the outside: one tiny turn on every engine that is ready (GET /api/engines), or
// on the one named. For each it prints where its calls went and which credential NAMES it carried (the server's own row in
// GET /api/proof, never a value), the model, and the answer, which must be PONG. The Proof page's "Run the check" runs it.
import { mkdirSync } from "fs";
import { tmpdir } from "os";
import { join } from "path";

const arg = (k: string, d: string) => {
  const i = process.argv.indexOf(k);
  return i > 0 ? process.argv[i + 1] : d;
};
const URL_ = arg("--url", "http://127.0.0.1:4747"), CWD = arg("--cwd", join(tmpdir(), "purrclaws-engine-proof")), ONLY = arg("--engine", "");
mkdirSync(CWD, { recursive: true });

type Engine = { id: string; label: string; ready: boolean; status?: string };
type Ev = { type?: string; text?: string; sessionId?: string; model?: string; message?: string; error?: string };
type Proof = { session: string; dest: string; creds: string[]; model: string | null };

const get = async <T>(path: string) => (await (await fetch(URL_ + path)).json()) as T;
const engines = (await get<Engine[]>("/api/engines")).filter((e) => !ONLY || e.id === ONLY);
let ok = engines.length > 0;
console.log(`engine proof · ${new Date().toISOString()}\n`);
if (!engines.length) console.log(ONLY ? `no engine "${ONLY}" on this server` : "this server has no engine");
for (const e of engines) {
  if (!e.ready) {
    console.log(`${e.label}: not ready (${e.status ?? "off"}), skipped\n`);
    if (ONLY) ok = false;
    continue;
  }
  const since = Date.now();
  const r = await fetch(`${URL_}/api/turn`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ prompt: "Reply with the single word PONG.", cwd: CWD, engine: e.id }),
  });
  const ev = (await r.text()).split("\n").filter(Boolean).map((l): Ev => {
    try {
      return JSON.parse(l) as Ev;
    } catch {
      return {};
    }
  });
  const session = ev.find((x) => x.type === "init")?.sessionId ?? "";
  const answer = ev.filter((x) => x.type === "delta").map((x) => x.text).join("").trim().slice(0, 80);
  const error = ev.find((x) => x.type === "error")?.message ?? (r.ok ? undefined : (ev[0]?.error ?? `HTTP ${r.status}`));
  const row = session ? (await get<Proof[]>("/api/proof?limit=20")).find((p) => p.session === session) : undefined;
  const good = /\bPONG\b/.test(answer) && !error;
  ok &&= good;
  console.log(`${e.label}: ${good ? "ok" : "FAILED"} · ${((Date.now() - since) / 1000).toFixed(1)} s`);
  console.log(`  answer  : ${error ?? `"${answer}"`}`);
  if (row) console.log(`  model   : ${row.model ?? "?"}\n  goes to : ${row.dest}\n  key     : ${row.creds.join(", ") || "-"} (the name, never the value)`);
  console.log("");
}
process.exit(ok ? 0 : 1);

#!/usr/bin/env bun
// A stand-in for omp in tests: `omp acp` as far as server/engines/acp.ts uses it, and the session file omp keeps (so a
// session of it is known as omp's). It answers with the first line of the AGENTS.md in its folder, the way the real one
// has read it, then the prompt. FAKE_OMP_LOG: one JSON line per prompt ({ cwd, model, prompt }).
import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

if (process.argv[2] !== "acp") {
  console.log("omp 0.0.0-fake");
  process.exit(0);
}
const sessions = new Map<string, { cwd: string; model?: string }>();
const send = (o: object) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...o })}\n`);
const fileOf = (id: string, cwd: string) => join(homedir(), ".omp", "agent", "sessions", `--${cwd.replace(/^\//, "").replace(/\//g, "-")}--`, `2026_${id}.jsonl`);

function handle(m: { id?: number; method?: string; params?: any }) {
  const p = m.params ?? {};
  const ok = (result: unknown) => send({ id: m.id, result });
  if (m.method === "initialize") return ok({ protocolVersion: 1, agentCapabilities: {} });
  if (m.method === "session/new" || m.method === "session/resume") {
    const id = p.sessionId ?? crypto.randomUUID();
    sessions.set(id, { cwd: p.cwd });
    return ok({ sessionId: id });
  }
  const s = sessions.get(p.sessionId);
  if (m.method === "session/set_config_option") return s && p.configId === "model" && (s.model = p.value), ok({});
  if (m.method !== "session/prompt" || !s) return m.id === undefined ? undefined : ok({});
  const prompt = p.prompt[0].text as string;
  const file = fileOf(p.sessionId, s.cwd);
  if (!existsSync(file)) {
    mkdirSync(join(file, ".."), { recursive: true });
    writeFileSync(file, `${JSON.stringify({ type: "session", id: p.sessionId, cwd: s.cwd, timestamp: new Date().toISOString() })}\n`);
  }
  appendFileSync(file, `${JSON.stringify({ type: "message", id: "1", message: { role: "user", content: prompt } })}\n`);
  if (process.env.FAKE_OMP_LOG) appendFileSync(process.env.FAKE_OMP_LOG, `${JSON.stringify({ cwd: s.cwd, model: s.model ?? null, prompt })}\n`);
  const soul = existsSync(join(s.cwd, "AGENTS.md")) ? readFileSync(join(s.cwd, "AGENTS.md"), "utf8").split("\n")[0] : "no soul";
  send({ method: "session/update", params: { sessionId: p.sessionId, update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `omp: ${soul}` } } } });
  ok({ stopReason: "end_turn" });
}

let rest = "";
for await (const c of Bun.stdin.stream()) {
  rest += new TextDecoder().decode(c);
  const lines = rest.split("\n");
  rest = lines.pop() ?? "";
  for (const l of lines) if (l.trim()) handle(JSON.parse(l));
}

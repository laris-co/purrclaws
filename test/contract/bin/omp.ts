#!/usr/bin/env bun
// A stand-in for omp (oh-my-pi 19.9), with no model behind it: `omp acp` speaks ACP on stdio and does what the prompt says,
// `omp --resume <id>` is a terminal that says one line back, `omp models ls` and `omp config get` list two made-up models.
// It keeps its sessions where omp keeps them, in omp's own format.
//
//   the prompt has   what it does
//   write <name>     asks to edit, writes the file when allowed, says what happened
//   run <word>       asks to run a command, never runs one
//   think            thinks before it answers
//   fail             the prompt ends with an error
//   slow             says a number every 40 ms until it is stopped
//   anything else    You said: <prompt>
import { appendFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const args = process.argv.slice(2);
const say = (o: unknown) => process.stdout.write(`${JSON.stringify(o)}\n`);
const MODEL = "zai/glm-5.4";
const runtime = { version: "19.9.0" };
const ROOT = join(homedir(), ".omp", "agent", "sessions");
const iso = () => new Date().toISOString();

if (args[0] === "--version") (console.log("omp/19.9.0-fake"), process.exit(0));
if (args[0] === "config") (say({ key: "modelRoles", value: { default: `${MODEL}:high`, smol: "zai/glm-5.4-air" } }), process.exit(0));
if (args[0] === "models") {
  say({ models: [
    { selector: "other/demo-1", name: "Demo 1", provider: "other", kind: "chat", contextWindow: 32000 },
    { selector: MODEL, name: "GLM-5.4", provider: "zai", kind: "chat", contextWindow: 200000, reasoning: true },
    { selector: "zai/glm-5.4-air", name: "GLM-5.4 Air", provider: "zai", contextWindow: 128000 },
    { selector: "zai/pictures", name: "Pictures", provider: "zai", kind: "image" },
  ] });
  process.exit(0);
}
if (args[0] === "--resume") {
  // the terminal: one line in, one line out, the end
  process.stdout.write(`omp stand-in: session ${args[1]}\n`);
  for await (const c of Bun.stdin.stream()) {
    process.stdout.write(`you typed: ${new TextDecoder().decode(c).trim()}\n`);
    process.exit(0);
  }
}
if (args[0] !== "acp") (console.error(`omp stand-in: no such command: ${args.join(" ")}`), process.exit(2));

type Msg = { id?: number; method?: string; params?: Record<string, any>; result?: any };
const files = new Map<string, string>();
const stopped = new Set<string>();
const models = new Map<string, string>();
const waiting = new Map<number, (m: Msg) => void>();
let seq = 1000;

const fileOf = (id: string) => {
  const had = files.get(id);
  if (had) return had;
  for (const d of readdirSync(ROOT, { withFileTypes: true }))
    if (d.isDirectory()) for (const f of readdirSync(join(ROOT, d.name))) if (f.endsWith(`_${id}.jsonl`)) return files.set(id, join(ROOT, d.name, f)), join(ROOT, d.name, f);
  return null;
};
const row = (id: string, o: Record<string, unknown>) => appendFileSync(fileOf(id)!, `${JSON.stringify(o)}\n`);
/** the entry a new one follows: omp's files are a tree, and a talk is the way from its last entry back to the first */
const last = (id: string): string | null => readFileSync(fileOf(id)!, "utf8").trim().split("\n").map((l) => JSON.parse(l) as { type: string; id?: string }).reverse().find((e) => e.type !== "title" && e.type !== "session")?.id ?? null;
const keep = (id: string, message: Record<string, unknown>) => row(id, { type: "message", id: crypto.randomUUID().slice(0, 8), parentId: last(id), timestamp: iso(), runtime, message });
const tell = (sessionId: string, update: Record<string, unknown>) => say({ jsonrpc: "2.0", method: "session/update", params: { sessionId, update } });

function open(cwd: string): string {
  const id = crypto.randomUUID();
  // omp names a folder by its path under the home
  const dir = join(ROOT, `-${(cwd.startsWith(`${homedir()}/`) ? cwd.slice(homedir().length) : cwd).replace(/^\//, "").replaceAll("/", "-")}`);
  mkdirSync(dir, { recursive: true });
  const at = iso(), file = join(dir, `${at.replace(/[:.]/g, "-")}_${id}.jsonl`);
  writeFileSync(file, [{ type: "title", v: 1, title: "", updatedAt: at }, { type: "session", version: 3, id, timestamp: at, cwd }].map((x) => `${JSON.stringify(x)}\n`).join(""));
  files.set(id, file);
  return id;
}

async function ask(sessionId: string, toolCallId: string, kind: string, title: string, rawInput: unknown): Promise<string> {
  const id = ++seq;
  const answer = new Promise<Msg>((res) => waiting.set(id, res));
  say({ jsonrpc: "2.0", id, method: "session/request_permission", params: { sessionId, toolCall: { toolCallId, title, kind, status: "pending", rawInput }, options: [
    { optionId: "allow_once", name: "Allow once", kind: "allow_once" }, { optionId: "allow_always", name: "Always allow", kind: "allow_always" },
    { optionId: "reject_once", name: "Reject", kind: "reject_once" }, { optionId: "reject_always", name: "Always reject", kind: "reject_always" },
  ] } });
  const m = await answer;
  return m.result?.outcome?.optionId ?? "cancelled";
}

async function prompt(id: string, text: string) {
  stopped.delete(id);
  const said: string[] = [];
  const words = (s: string) => (said.push(s), tell(id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: s } }));
  const content: unknown[] = [];
  const model = (models.get(id) ?? MODEL).split("/").pop();
  const usage = { input: 100, output: 7, cacheRead: 0, cacheWrite: 0, totalTokens: 107, cost: { total: 0 } };
  keep(id, { role: "user", content: [{ type: "text", text }], timestamp: Date.now() });
  const end = (stopReason: string) => {
    if (said.length) content.push({ type: "text", text: said.join("") });
    keep(id, { role: "assistant", content, provider: "zai", model, usage, stopReason: "stop" });
    return { stopReason, usage: { inputTokens: 100, outputTokens: 7, totalTokens: 107 } };
  };
  if (text.includes("think")) {
    for (const t of ["Let me think. ", "Done."]) tell(id, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: t } });
    content.push({ type: "thinking", thinking: "Let me think. Done." });
  }
  if (text.includes("fail")) throw new Error("the stand-in was told to fail");
  if (text.includes("slow")) {
    for (let n = 1; n <= 1500 && !stopped.has(id); n++) (words(`${n} `), await Bun.sleep(40));
    return end(stopped.has(id) ? "cancelled" : "end_turn");
  }
  const tool = /\b(write|run) (\S+)/.exec(text);
  if (tool) {
    const [, what, name] = tool;
    const call = `call_${crypto.randomUUID().replaceAll("-", "")}`;
    const input = what === "write" ? { path: name, content: "made by the stand-in\n" } : { command: name };
    tell(id, { sessionUpdate: "tool_call", toolCallId: call, title: what === "write" ? `Write ${name}` : name, name: what === "write" ? "write" : "bash", kind: what === "write" ? "edit" : "execute", status: "pending", rawInput: input });
    const answer = await ask(id, call, what === "write" ? "edit" : "execute", `${what} ${name}`, input);
    const ok = answer.startsWith("allow");
    if (ok && what === "write" && /^[\w.-]+$/.test(name)) writeFileSync(join(cwds.get(id) ?? process.cwd(), name), "made by the stand-in\n");
    const out = ok ? (what === "write" ? `wrote ${name}` : `(would run ${name})`) : "the person said no";
    tell(id, { sessionUpdate: "tool_call_update", toolCallId: call, status: ok ? "completed" : "failed", content: [{ type: "content", content: { type: "text", text: out } }] });
    keep(id, { role: "assistant", content: [{ type: "toolCall", id: call, name: what === "write" ? "write" : "bash", arguments: input }], provider: "zai", model, usage });
    keep(id, { role: "toolResult", toolCallId: call, toolName: what === "write" ? "write" : "bash", content: [{ type: "text", text: out }], isError: !ok });
    if (stopped.has(id)) return end("cancelled");
    words(ok ? `Done: ${out}.` : `I did not: ${out}.`);
    return end("end_turn");
  }
  for (const w of `You said: ${text}`.split(/(?<= )/)) words(w);
  return end("end_turn");
}

const cwds = new Map<string, string>();
const methods: Record<string, (p: Record<string, any>) => unknown> = {
  initialize: () => ({ protocolVersion: 1, agentInfo: { name: "omp", title: "omp", version: "19.9.0" }, authMethods: [], agentCapabilities: { loadSession: true, promptCapabilities: { image: true, embeddedContext: true }, sessionCapabilities: { list: {}, fork: {}, resume: {}, close: {} } } }),
  "session/new": (p) => {
    const id = open(p.cwd);
    cwds.set(id, p.cwd);
    return { sessionId: id, modes: { currentModeId: "default", availableModes: [{ id: "default", name: "Default" }, { id: "plan", name: "Plan" }] }, configOptions: [] };
  },
  "session/resume": (p) => {
    if (!fileOf(p.sessionId)) throw new Error(`no session ${p.sessionId}`);
    cwds.set(p.sessionId, p.cwd);
    return { modes: { currentModeId: "default", availableModes: [{ id: "default", name: "Default" }, { id: "plan", name: "Plan" }] }, configOptions: [] };
  },
  "session/set_config_option": (p) => (p.configId === "model" && models.set(p.sessionId, p.value), { configOptions: [] }),
  "session/set_mode": () => ({}),
  "session/prompt": (p) => prompt(p.sessionId, (p.prompt as { text?: string }[]).map((b) => b.text ?? "").join("")),
};

let buf = "";
const dec = new TextDecoder();
for await (const c of Bun.stdin.stream()) {
  buf += dec.decode(c, { stream: true });
  for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    if (!line.trim()) continue;
    const m = JSON.parse(line) as Msg;
    if (m.method === "session/cancel") {
      // whoever waits for an answer gets one: a stopped turn asks nothing any more
      stopped.add(m.params!.sessionId);
      for (const [id, done] of waiting) (done({ result: { outcome: { outcome: "cancelled" } } }), waiting.delete(id));
    } else if (!m.method) (waiting.get(m.id!)?.(m), waiting.delete(m.id!));
    else if (m.id !== undefined)
      void (async () => {
        const f = methods[m.method!];
        if (!f) return say({ jsonrpc: "2.0", id: m.id, error: { code: -32601, message: `no method ${m.method}` } });
        try {
          say({ jsonrpc: "2.0", id: m.id, result: await f(m.params ?? {}) });
        } catch (e) {
          say({ jsonrpc: "2.0", id: m.id, error: { code: -32000, message: (e as Error).message } });
        }
      })();
  }
}
process.exit(0);

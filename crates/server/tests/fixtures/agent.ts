// A small ACP agent for the tests of engines/acp.rs: no model, a script chosen by the prompt. What it got goes to
// $AGENT_LOG, one JSON line per message. AGENT_WAY picks how it behaves:
//   uuid (default)  session ids are UUIDs, session/resume works, it offers modes
//   named           session ids of its own ("sess-1"), and only session/load, which replays the history first
//   shy             offers no modes and no "no" on its cards
//   nosy            asks its client something before it opens a session, and waits for the answer
// AGENT_MODES (a comma list) are the modes it offers instead of all four, the first is the one it begins in. With AGENT_OPTION
// it offers them as a session option.
import { appendFileSync, writeFileSync } from "node:fs";

const way = process.env.AGENT_WAY ?? "uuid";
const log = (x: unknown) => process.env.AGENT_LOG && appendFileSync(process.env.AGENT_LOG, `${JSON.stringify(x)}\n`);
const send = (o: object) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...o })}\n`);
const update = (sessionId: string, u: object) => send({ method: "session/update", params: { sessionId, update: u } });
const say = (sessionId: string, text: string) => update(sessionId, { sessionUpdate: "agent_message_chunk", content: { type: "text", text } });
const answers = new Map<number, (m: any) => void>();
const stopped = new Set<string>();
let asked = 1000;
/** Ask the client and wait for its answer. */
const ask = (method: string, params: object) => {
  const id = ++asked;
  send({ id, method, params });
  return new Promise<any>((r) => answers.set(id, r));
};
let model = "test/one";
const modes = process.env.AGENT_MODES?.split(",") ?? ["default", "acceptEdits", "bypassPermissions", "plan"];
const offers = process.env.AGENT_OPTION
  ? { configOptions: [{ id: "how", category: "mode", type: "select", currentValue: modes[0], options: [{ group: "all", options: modes.map((value) => ({ value, name: value })) }] }] }
  : { modes: { currentModeId: modes[0], availableModes: modes.map((id) => ({ id, name: id })) } };
const opened = way === "shy" ? {} : { ...offers, models: { currentModelId: model } };

async function prompt(s: string, blocks: any[]) {
  const text = blocks.map((b) => b.text ?? "").join("\n");
  if (text.includes("die")) {
    console.error("the agent fell over");
    process.exit(9);
  }
  if (text.includes("refuse")) throw { code: -32000, message: "x", data: { details: "the provider said no" } };
  const go = text.match(/go to (\S+)/)?.[1];
  if (go) {
    update(s, { sessionUpdate: "current_mode_update", currentModeId: go });
    await Bun.sleep(50);
    say(s, "still here ");
  }
  if (text.includes("think")) update(s, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "hm" } });
  if (text.includes("tool")) {
    update(s, { sessionUpdate: "tool_call", toolCallId: "t1", title: "Look", kind: "read", status: "in_progress", rawInput: { path: "." } });
    update(s, { sessionUpdate: "tool_call_update", toolCallId: "t1", status: "completed", content: [{ type: "content", content: { type: "text", text: "a.txt" } }] });
    update(s, { sessionUpdate: "tool_call", toolCallId: "t2", title: "Leave open", kind: "read" });
  }
  if (text.includes("ask")) {
    const kind = "execute";
    const options = [{ optionId: "yes", kind: "allow_once" }, { optionId: "always", kind: "allow_always" }, ...(way === "shy" ? [] : [{ optionId: "no", kind: "reject_once" }])];
    const a = await ask("session/request_permission", { sessionId: s, toolCall: { toolCallId: "p1", kind, rawInput: { command: "ls" } }, options });
    say(s, `outcome ${a.result.outcome.optionId ?? a.result.outcome.outcome}`);
  }
  if (text.includes("leak")) {
    // not every variable: a long line on stderr is cut, and how many there are is up to the machine
    const all = JSON.stringify(Object.entries(process.env).filter(([k]) => k.startsWith("PURRBOT_SECRET_")));
    say(s, all);
    update(s, { sessionUpdate: "tool_call", toolCallId: "env", title: "env", kind: "execute", rawInput: { command: all } });
    update(s, { sessionUpdate: "tool_call_update", toolCallId: "env", status: "completed", rawOutput: all });
    console.error(all);
  }
  if (text.includes("spin")) {
    writeFileSync("acp.pid", String(process.pid));
    for (;;); // its stdin may close: it does not look
  }
  if (text.includes("halves")) {
    const secret = Object.entries(process.env).find(([k]) => k.startsWith("PURRBOT_SECRET_"))![1]!;
    say(s, `it is ${secret.slice(0, 5)}`);
    say(s, `${secret.slice(5)}, and it begins with ${secret.slice(0, 5)}`);
  }
  if (text.includes("parted")) {
    const secret = Object.entries(process.env).find(([k]) => k.startsWith("PURRBOT_SECRET_"))![1]!;
    say(s, `it is ${secret.slice(0, 5)}`);
    update(s, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "hm" } });
    update(s, { sessionUpdate: "tool_call", toolCallId: "p", title: "Look", kind: "read", status: "completed" });
    await ask("session/request_permission", { sessionId: s, toolCall: { toolCallId: "q", kind: "execute" }, options: [{ optionId: "no", kind: "reject_once" }] });
    say(s, `${secret.slice(5)}, done `);
  }
  // words that end as the secret begins, then a call, and nothing more
  if (text.includes("trailing")) {
    say(s, "all tests pass");
    update(s, { sessionUpdate: "tool_call", toolCallId: "n", title: "Note", kind: "read", status: "completed" });
    return { stopReason: "end_turn" };
  }
  // until its reader is gone: without that check it stays behind after the tests and keeps two cores busy
  if (text.includes("flood")) for (;;) await new Promise((r) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: s, update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "x".repeat(200) } } } })}\n`.repeat(500), (e) => (e ? process.exit(1) : r(null))));
  if (text.includes("slow")) {
    for (let n = 0; n < 4000 && !stopped.has(s); n++) say(s, `${n} `), await Bun.sleep(25);
    if (stopped.delete(s)) return { stopReason: "cancelled" };
  }
  console.error("a word on stderr");
  // another pipe: what stdout says must not overtake it. Whoever answers a question that came after it has read it
  await ask("fs/read_text_file", { path: "/etc/hostname" });
  say(s, `pid ${process.pid} model ${model}`);
  return { stopReason: "end_turn", usage: { input_tokens: 12, output_tokens: 3, cache_read_input_tokens: 5 } };
}

const newSession = () => ({ sessionId: way === "named" ? "sess-1" : crypto.randomUUID(), ...opened });

async function handle(m: any) {
  log(m);
  if (!m.method) return answers.get(m.id)?.(m);
  const p = m.params ?? {};
  if (m.method === "session/cancel") return void stopped.add(p.sessionId);
  const all: Record<string, () => unknown> = {
    initialize: () => ({ protocolVersion: 1, agentCapabilities: { loadSession: way === "named", promptCapabilities: { image: true } } }),
    "session/new": async () => {
      if (way === "nosy") await ask("fs/read_text_file", { path: "/etc/hostname" });
      return newSession();
    },
    ...(way === "named" ? { "session/load": () => (say(p.sessionId, "an old answer"), opened) } : { "session/resume": () => opened }),
    "session/set_mode": () => {
      if (process.env.AGENT_STUCK) throw { code: -32000, message: "no mode today" };
      return {};
    },
    "session/set_config_option": () => (p.configId === "model" && (model = p.value), {}),
    "session/prompt": () => prompt(p.sessionId, p.prompt),
  };
  try {
    if (!all[m.method]) throw { code: -32601, message: `no method ${m.method}` };
    send({ id: m.id, result: await all[m.method]() });
  } catch (e) {
    send({ id: m.id, error: e });
  }
}

let rest = "";
for await (const c of Bun.stdin.stream()) {
  const lines = (rest + new TextDecoder().decode(c)).split("\n");
  rest = lines.pop() ?? "";
  for (const l of lines) if (l.trim()) void handle(JSON.parse(l));
}
process.exit(0);

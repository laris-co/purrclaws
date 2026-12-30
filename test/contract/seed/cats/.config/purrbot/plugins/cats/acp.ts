// An ACP agent (JSON-RPC lines on stdin and stdout) with no model behind it. "ask" in a prompt asks before a command, "slow"
// counts until it is stopped, "fail" fails; anything else is said back.
const send = (o: object) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...o })}\n`);
const update = (sessionId: string, u: object) => send({ method: "session/update", params: { sessionId, update: u } });
const say = (s: string, text: string) => update(s, { sessionUpdate: "agent_message_chunk", content: { type: "text", text } });
const modes = { modes: { currentModeId: "default", availableModes: ["default", "acceptEdits", "bypassPermissions", "plan"].map((id) => ({ id, name: id })) } };
const waiting = new Map<number, (m: any) => void>(), stopped = new Set<string>(), models = new Map<string, string>();
let asked = 0;

async function prompt(s: string, blocks: { text?: string }[]) {
  const text = blocks.map((b) => b.text ?? "").join("");
  if (text.includes("fail")) throw new Error("the cat did not want to");
  if (text.includes("ask")) {
    update(s, { sessionUpdate: "tool_call", toolCallId: "call-1", title: "Knock it over", kind: "execute", status: "pending", rawInput: { command: "push glass" } });
    const id = ++asked;
    send({ id, method: "session/request_permission", params: { sessionId: s, toolCall: { toolCallId: "call-1", title: "Knock it over", kind: "execute", rawInput: { command: "push glass" } }, options: [{ optionId: "yes", name: "Allow", kind: "allow_once" }, { optionId: "no", name: "Reject", kind: "reject_once" }] } });
    const a = await new Promise<any>((done) => waiting.set(id, done));
    const ok = a.result?.outcome?.optionId === "yes";
    update(s, { sessionUpdate: "tool_call_update", toolCallId: "call-1", status: ok ? "completed" : "failed", content: [{ type: "content", content: { type: "text", text: ok ? "it fell" : "not allowed" } }] });
  }
  for (let n = 1; text.includes("slow") && n <= 1500 && !stopped.has(s); n++) (say(s, `${n} `), await Bun.sleep(40));
  if (stopped.delete(s)) return { stopReason: "cancelled" };
  say(s, `Meow: ${text}${models.has(s) ? ` (${models.get(s)})` : ""}`);
  return { stopReason: "end_turn", usage: { inputTokens: 12, outputTokens: 3, totalTokens: 15 } };
}
const methods: Record<string, (p: any) => unknown> = {
  initialize: () => ({ protocolVersion: 1, agentInfo: { name: "cats", version: "0.1.0" }, authMethods: [], agentCapabilities: { loadSession: true, sessionCapabilities: { resume: {} } } }),
  "session/new": () => ({ sessionId: crypto.randomUUID(), ...modes }),
  "session/resume": () => modes,
  "session/set_mode": () => ({}),
  "session/set_model": (p) => (models.set(p.sessionId, p.modelId), {}),
  "session/set_config_option": (p) => (p.configId === "model" && models.set(p.sessionId, p.value), { configOptions: [] }),
  "session/prompt": (p) => prompt(p.sessionId, p.prompt),
};
let buf = "";
for await (const c of Bun.stdin.stream()) {
  buf += new TextDecoder().decode(c);
  for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
    const m = JSON.parse(buf.slice(0, i));
    buf = buf.slice(i + 1);
    if (m.method === "session/cancel") {
      stopped.add(m.params.sessionId);
      for (const [id, done] of waiting) (done({}), waiting.delete(id));
    } else if (!m.method) (waiting.get(m.id)?.(m), waiting.delete(m.id));
    else if (m.id !== undefined)
      void (async () => {
        try {
          const f = methods[m.method];
          if (!f) return send({ id: m.id, error: { code: -32601, message: `no method ${m.method}` } });
          send({ id: m.id, result: (await f(m.params ?? {})) ?? {} });
        } catch (e) {
          send({ id: m.id, error: { code: -32000, message: (e as Error).message } });
        }
      })();
  }
}
process.exit(0);

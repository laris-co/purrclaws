// A model that follows a script, behind the two chat APIs of Z.ai that the engines speak: OpenAI's (`/chat/completions`, thClaws)
// and Anthropic's (`/v1/messages`, omp). With it a server that has its engines inside answers a turn in the words of the
// stand-in programs the turns were recorded with (test/fixtures/fake-thclaws.ts, test/contract/bin/omp.ts). It holds no
// state: what it says follows from the request alone, so every server of a check asks the same one.
//
//   who asks   the prompt has   what it says
//   thClaws    FAIL             refuses the key (401)
//              SLOW             a number every 40 ms until the asker goes away
//              anything else    calls Ls on the folder, then สวัสดี first: <prompt>, or again: in a session that went on
//   omp        write <name>     calls write, then Done / I did not
//              run <word>       calls bash, then the same
//              think            thinks before it answers
//              fail             an error of the service
//              slow             as SLOW
//              anything else    You said: <prompt>
export const LS_TOKENS = { in: 1200, cached: 1000, out: 40 }, OMP_TOKENS = { in: 100, cached: 0, out: 7 };

type Block = { type: string; text?: string; [k: string]: unknown };
type Message = { role: string; content: string | Block[] | null; tool_calls?: unknown[] };
type Body = { messages: Message[]; system?: string | Block[]; tools?: { name?: string; function?: { name: string } }[]; stream?: boolean };
type Usage = { in: number; cached: number; out: number };
/** one answer of the model, as either API can say it */
type Say = { think?: string[]; text?: string[]; count?: boolean; call?: { id: string; name: string; input: unknown }; usage: Usage };
type Refusal = { status: number; message: string };

const words = (c: Message["content"] | Body["system"]): string => (typeof c === "string" ? c : (c ?? []).filter((b) => b.type === "text").map((b) => b.text ?? "").join("\n"));
/** a user's message that is a person's, and not a tool's answer (Anthropic puts those in user messages) */
const fromPerson = (m: Message) => m.role === "user" && (typeof m.content === "string" || (m.content ?? []).some((b) => b.type === "text")) && !(Array.isArray(m.content) && m.content.some((b) => b.type === "tool_result"));

const half = (u: Usage): Usage => ({ in: u.in / 2, cached: u.cached / 2, out: Math.floor(u.out / 2) });
const rest = (u: Usage): Usage => { const h = half(u); return { in: u.in - h.in, cached: u.cached - h.cached, out: u.out - h.out }; };

function thclaws(b: Body, prompt: string, step: number, before: Message[]): Say | Refusal {
  if (prompt.includes("FAIL")) return { status: 401, message: "the scripted model was told to fail" };
  if (prompt.includes("SLOW")) return { count: true, usage: LS_TOKENS };
  const system = words(b.system ?? b.messages.find((m) => m.role === "system")?.content ?? "");
  const cwd = /^# Working directory\n(.+)$/m.exec(system)?.[1] ?? ".";
  if (!step) return { call: { id: "tc-1", name: "Ls", input: { path: cwd } }, usage: half(LS_TOKENS) };
  const again = before.some((m) => m.role === "assistant");
  return { text: ["สวัสดี ", `${again ? "again" : "first"}: ${prompt.trim()}\n`], usage: rest(LS_TOKENS) };
}

function omp(b: Body, prompt: string, step: number): Say | Refusal {
  const usage = OMP_TOKENS, think = prompt.includes("think") ? ["Let me think. ", "Done."] : undefined;
  if (prompt.includes("fail")) return { status: 400, message: "the stand-in was told to fail" };
  if (prompt.includes("slow")) return { count: true, usage };
  const [, what, name] = /\b(write|run) (\S+)/.exec(prompt) ?? [];
  if (!what) return { think, text: `You said: ${prompt}`.split(/(?<= )/), usage };
  const input = what === "write" ? { path: name, content: "made by the stand-in\n" } : { command: name };
  if (!step) return { think, call: { id: `call_${crypto.randomUUID().replaceAll("-", "")}`, name: what === "write" ? "write" : "bash", input }, usage: half(usage) };
  const last = b.messages.at(-1)!;
  const failed = Array.isArray(last.content) && last.content.some((c) => c.type === "tool_result" && c.is_error);
  const said = failed ? "I did not: the person said no." : `Done: ${what === "write" ? `wrote ${name}` : `(would run ${name})`}.`;
  return { text: [said], usage: rest(usage) };
}

function answer(b: Body): Say | Refusal {
  const at = b.messages.map(fromPerson).lastIndexOf(true);
  if (at < 0) return { status: 400, message: "the script got no prompt" };
  const step = b.messages.slice(at + 1).filter((m) => m.role === "assistant").length;
  const asker = b.tools?.some((t) => (t.name ?? t.function?.name) === "Ls") ? thclaws : omp;
  // (omp tells the day and the folder in front of the person's words)
  return asker(b, words(b.messages[at].content).replace(/<system-reminder>.*?<\/system-reminder>\s*/gs, ""), step, b.messages.slice(0, at));
}

type Send = (data: unknown, event?: string) => void;
/** the numbers until somebody stops it, or a minute is over */
async function* pieces(a: Say, gone: AbortSignal): AsyncGenerator<string> {
  if (a.count) for (let n = 1; n <= 1500 && !gone.aborted; n++) (yield `${n} `, await Bun.sleep(40));
  for (const t of a.text ?? []) (yield t, await Bun.sleep(20));
}

async function openai(a: Say, model: string, send: Send, gone: AbortSignal) {
  const chunk = (delta: unknown, finish: string | null = null, usage?: unknown) => send({ id: "scripted", object: "chat.completion.chunk", model, choices: [{ index: 0, delta, finish_reason: finish }], ...(usage ? { usage } : {}) });
  for (const t of a.think ?? []) chunk({ reasoning_content: t });
  for await (const t of pieces(a, gone)) chunk({ content: t });
  if (a.call) chunk({ tool_calls: [{ index: 0, id: a.call.id, type: "function", function: { name: a.call.name, arguments: JSON.stringify(a.call.input) } }] });
  const u = a.usage;
  // (here the prompt's tokens include the cached ones)
  chunk({}, a.call ? "tool_calls" : "stop", { prompt_tokens: u.in + u.cached, completion_tokens: u.out, total_tokens: u.in + u.cached + u.out, prompt_tokens_details: { cached_tokens: u.cached } });
  send("[DONE]");
}

async function anthropic(a: Say, model: string, send: Send, gone: AbortSignal) {
  const say = (type: string, more: object) => send({ type, ...more }, type);
  const u = a.usage;
  say("message_start", { message: { id: "scripted", type: "message", role: "assistant", model, content: [], stop_reason: null, usage: { input_tokens: u.in, cache_read_input_tokens: u.cached, cache_creation_input_tokens: 0, output_tokens: 0 } } });
  let index = 0;
  const block = async (start: object, deltas: AsyncIterable<object> | object[]) => {
    say("content_block_start", { index, content_block: start });
    for await (const delta of deltas) say("content_block_delta", { index, delta });
    say("content_block_stop", { index: index++ });
  };
  if (a.think) await block({ type: "thinking", thinking: "", signature: "" }, [...a.think.map((thinking) => ({ type: "thinking_delta", thinking })), { type: "signature_delta", signature: "scripted" }]);
  if (a.text || a.count) await block({ type: "text", text: "" }, (async function* () { for await (const text of pieces(a, gone)) yield { type: "text_delta", text }; })());
  if (a.call) await block({ type: "tool_use", id: a.call.id, name: a.call.name, input: {} }, [{ type: "input_json_delta", partial_json: JSON.stringify(a.call.input) }]);
  say("message_delta", { delta: { stop_reason: a.call ? "tool_use" : "end_turn", stop_sequence: null }, usage: { output_tokens: u.out } });
  say("message_stop", {});
}

/** The model on a free port of this computer. `CONTRACT_MODEL_LOG=<file>` writes down every request. */
export function startModel(): { base: string; port: number; stop: () => void } {
  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0, idleTimeout: 0,
    async fetch(req) {
      const path = new URL(req.url).pathname;
      const speak = path.endsWith("/chat/completions") ? openai : path.endsWith("/v1/messages") ? anthropic : null;
      if (req.method !== "POST" || !speak) return Response.json({ error: { message: `the scripted model has no ${req.method} ${path}` } }, { status: 404 });
      const body = (await req.json()) as Body & { model: string };
      if (process.env.CONTRACT_MODEL_LOG) await Bun.write(Bun.file(process.env.CONTRACT_MODEL_LOG), `${await Bun.file(process.env.CONTRACT_MODEL_LOG).text().catch(() => "")}${JSON.stringify({ path, body })}\n`);
      const a = answer(body);
      if ("status" in a) return Response.json({ type: "error", error: { type: "invalid_request_error", code: String(a.status), message: a.message } }, { status: a.status });
      const gone = new AbortController();
      const stream = new ReadableStream<Uint8Array>({
        async start(c) {
          const send: Send = (data, event) => {
            if (gone.signal.aborted) return;
            try {
              c.enqueue(new TextEncoder().encode(`${event ? `event: ${event}\n` : ""}data: ${typeof data === "string" ? data : JSON.stringify(data)}\n\n`));
            } catch {
              gone.abort(); // the asker went away
            }
          };
          await speak(a, body.model, send, gone.signal);
          if (!gone.signal.aborted) c.close();
        },
        cancel: () => gone.abort(),
      });
      return new Response(stream, { headers: { "content-type": "text/event-stream", "cache-control": "no-store" } });
    },
  });
  return { base: `http://127.0.0.1:${server.port}`, port: server.port!, stop: () => void server.stop(true) };
}

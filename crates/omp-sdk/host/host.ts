// The omp host: one bun process that runs every omp session of a purrclaws server through omp's own SDK.
//
// It speaks JSON lines with the program that started it (crates/omp-sdk/src/wire.rs has the same shapes): orders come on
// stdin, what happens goes to stdout. Nobody else can read or write that channel, so what opens the model comes on it too:
// it lives in this process' memory and in omp's in-memory auth, never in a variable, a file or a log. In a purrclaws server
// that is no key but a pass: Z.ai is asked through the server ("door"), which has the key and puts it on. When stdin
// closes, the server is gone, and so is this host.
//
// A turn opens its session from omp's file, runs, and closes it again. Nothing is kept between turns but the loaded SDK
// (that is what takes a second), so a terminal `omp --resume <id>` and this host can take turns on one session.
import { mkdirSync } from "node:fs";
import { readFile, realpath, rm, stat } from "node:fs/promises";
import path from "node:path";
import { type Answer, type Ask, gate, inside, ownMentions, TOOLS, withoutMentions } from "./gate";
import { bash, endsInTime, fenced, killGroup, refusal, running, textOf } from "./tools";

// what the server gave this process, before omp's modules load the person's own .env files (~/.env, ~/.omp/.env) into it
const GIVEN = { ...process.env } as Record<string, string>;

type Run = {
  turn: number;
  session: string;
  resume: boolean;
  cwd: string;
  prompt: string;
  before?: { role: "user" | "assistant"; text: string }[]; // what was said so far, in a session omp has no file of
  attachments: { path: string; mediaType: string }[];
  model: string; // provider/id[:thinking]
  plan: boolean;
  append?: string;
  fence?: string;
  env: Record<string, string>;
  key?: string; // this turn's own Z.ai key, or its pass
};
type Order =
  | { t: "init"; sessions: string; keys: Record<string, string>; door?: string; closed?: string[] }
  | { t: "keys"; keys: Record<string, string> }
  | ({ t: "run" } & Run)
  | { t: "answer"; ask: number; ok: boolean; why?: string }
  | { t: "cancel"; turn: number }
  | { t: "models" | "ping"; id: number }
  | { t: "fork"; id: number; session: string; to: string };

// ── the channel ───────────────────────────────────────────────────────────────────────────────────────────────────
const wire = Bun.file(1).writer();
const send = (m: object) => {
  wire.write(`${JSON.stringify(m)}\n`);
  void wire.flush();
};
// whatever else prints (omp, a library) goes to stderr: one stray word on stdout would break a line of the channel
const aside = (...a: unknown[]) => void process.stderr.write(`${a.map((x) => (typeof x === "string" ? x : Bun.inspect(x))).join(" ")}\n`);
Object.assign(console, { log: aside, info: aside, debug: aside, warn: aside, error: aside });
process.stdout.write = ((s: string | Uint8Array) => process.stderr.write(s)) as typeof process.stdout.write;

// one session's stray error must not take the others down
process.on("unhandledRejection", (e) => aside("unhandled:", (e as Error)?.stack ?? e));
process.on("uncaughtException", (e) => aside("uncaught:", e?.stack ?? e));

/** Other processes of this user (a command the agent runs) may not look into this one: no /proc/<pid>/mem, fd or environ. */
async function closeTheDoor() {
  if (process.platform !== "linux") return;
  try {
    const { dlopen, FFIType } = await import("bun:ffi");
    const u = FFIType.u64;
    const names = ["libc.so.6", `libc.musl-${process.arch === "arm64" ? "aarch64" : "x86_64"}.so.1`];
    for (const name of names) {
      try {
        const c = dlopen(name, { prctl: { args: [FFIType.i32, u, u, u, u], returns: FFIType.i32 } });
        if (c.symbols.prctl(4 /* PR_SET_DUMPABLE */, 0, 0, 0, 0) === 0) return;
      } catch {}
    }
  } catch {}
  aside("note: could not close /proc for this process");
}

// ── omp ───────────────────────────────────────────────────────────────────────────────────────────────────────────
const pkg = process.argv[2]!; // the folder of @oh-my-pi/pi-coding-agent
const agentDir = process.env.PI_CODING_AGENT_DIR!; // our own; omp's settings, caches and logs stay out of the person's ~/.omp
let sdk: any, wireUp: any, imports: any, prompts: { load: any; ids: string[] }, natives: any, auth: any, registry: any, settings: any;
let sessionsRoot = ""; // omp's own sessions folder: shared with `omp` in a terminal, on purpose
let keys: Record<string, string> = {};
let door: string | undefined; // who is asked in Z.ai's place
/** where the server's keys are: no file tool opens them */
let keyPlaces: string[] = [];
const own = new Map<number, string>(); // the keys of turns that brought one

// a Z.ai key by its shape: with a door this host does not know the key, and a command may still print one that it found
const KEY = /(?<![0-9a-zA-Z])[0-9a-f]{32}\.[A-Za-z0-9]{16}(?![A-Za-z0-9])/g;
const clean = (s: string) => {
  let out = s;
  for (const k of [...Object.values(keys), ...own.values()]) if (k.length >= 8) out = out.replaceAll(k, "<key>");
  return out.replace(KEY, "<key>");
};
const words = (e: unknown) => clean((e as Error)?.message || String(e)).trim();

const registryFor = (a: unknown) => {
  const r = new sdk.ModelRegistry(a, path.join(agentDir, "models.yml"), { settings, cacheDbPath: path.join(agentDir, "models.db") });
  // one address for both ways omp talks to Z.ai: the end of the path says which
  if (door) r.registerProvider("zai", { baseUrl: door });
  return r;
};

/** The key store of a turn: the host's, or one with that turn's key alone. */
async function storeOf(m: Run) {
  if (m.key === undefined) return { auth, registry, close: () => {} };
  own.set(m.turn, m.key);
  const a = await sdk.AuthStorage.create(":memory:");
  if (m.key) a.keys.setRuntime("zai", m.key);
  const r = registryFor(a);
  return {
    auth: a,
    registry: r,
    close: () => {
      own.delete(m.turn);
      r.dispose();
      a.close();
    },
  };
}

function setKeys(next: Record<string, string>) {
  for (const p of Object.keys(keys)) if (!(p in next)) auth.keys.removeRuntime(p);
  for (const [p, k] of Object.entries(next)) auth.keys.setRuntime(p, k);
  keys = next;
}

async function init(m: Extract<Order, { t: "init" }>) {
  const started = performance.now();
  await closeTheDoor();
  mkdirSync(agentDir, { recursive: true, mode: 0o700 });
  sdk = await import(path.join(pkg, "src/index.ts"));
  wireUp = (await import(path.join(pkg, "src/modes/runtime-init.ts"))).initializeExtensions; // the SDK's index leaves it out
  imports = await import(path.join(pkg, "src/discovery/at-imports.ts"));
  // A value of models.yml that starts with `!` is a command, and omp runs it in this process, beside the gate and the
  // tickets. The file is one that a command of an agent can write, so it would run at every later turn with no card.
  (await import(path.join(pkg, "src/config/resolve-config-value.ts"))).setCommandConfigValuesEnabled(false);
  const of = (f: string) => import(path.join(pkg, "src/capability", f));
  prompts = { load: (await of("index.ts")).loadCapability, ids: [(await of("system-prompt.ts")).systemPromptCapability.id, (await of("model-instruction.ts")).modelInstructionCapability.id] };
  natives = await import(path.join(pkg, "../pi-natives/native/index.js"));
  for (const k of Object.keys(process.env)) if (!(k in GIVEN)) delete process.env[k];
  Object.assign(process.env, GIVEN);
  // omp's log would go to the person's ~/.omp/logs: its warnings go to the server's log instead
  sdk.logger.setLogForwarder({ emit: (e: any) => (e.level === "error" || e.level === "warn") && aside(`omp ${e.level}:`, clean(`${e.message} ${e.context ? JSON.stringify(e.context) : ""}`).slice(0, 500)), flush: () => {} });
  sessionsRoot = m.sessions;
  auth = await sdk.AuthStorage.create(":memory:"); // no credential file, not even an empty one
  setKeys(m.keys);
  settings = sdk.Settings.isolated({
    "tools.approvalMode": "always-ask",
    // a card may wait for a person as long as the server lets it: the server ends the wait, not omp
    "extensionHandlers.toolCallTimeoutMs": 24 * 3600_000,
    "edit.mode": "replace", // path, old_string, new_string: a card a person can read
    "retry.modelFallback": false, // the model that was chosen, or an error; never quietly another one
    "providers.cacheWarming": "off", // no model calls between turns
    "compaction.idleEnabled": false,
    "todo.reminders": false, // an answer that ended is not continued because of an open item on a list
    "features.yieldToAsk": "off",
    "dev.autoqa": false,
    "power.sleepPrevention": "off",
    "launch.enabled": false,
  });
  door = m.door;
  keyPlaces = m.closed ?? [];
  registry = registryFor(auth);
  send({ t: "ready", version: sdk.VERSION, ms: Math.round(performance.now() - started) });
}

const LEVELS = new Set(["off", "minimal", "low", "medium", "high", "xhigh", "max", "auto"]);
function modelOf(selector: string, registry: any) {
  const at = selector.lastIndexOf(":");
  const level = at > 0 && LEVELS.has(selector.slice(at + 1)) ? selector.slice(at + 1) : undefined;
  const name = level ? selector.slice(0, at) : selector;
  const slash = name.indexOf("/");
  const model = slash > 0 ? registry.find(name.slice(0, slash), name.slice(slash + 1)) : undefined;
  if (!model) throw new Error(`omp has no model "${name}": pick another one`);
  return { model, level };
}

/** The file of a session. Only a plain UUID gets this far (the server checks), so it cannot name a way out. */
async function fileOf(id: string): Promise<string | null> {
  if (!/^[0-9a-f-]{36}$/.test(id)) return null;
  for await (const f of new Bun.Glob(`*/*_${id}.jsonl`).scan({ cwd: sessionsRoot, absolute: true })) return f;
  return null;
}
/** omp's folder for the sessions of `cwd`. The first time it is asked, omp moves folders it named in an older way: so ask it
 *  before a file is looked for, a path found earlier leads nowhere afterwards. */
const folderFor = (cwd: string) => sdk.SessionManager.getDefaultSessionDirAsync(cwd, path.dirname(sessionsRoot)) as Promise<string>;

// ── a turn ────────────────────────────────────────────────────────────────────────────────────────────────────────
type Live = { stop: AbortController; session?: any; started: Set<string> };
const turns = new Map<number, Live>();
// sessions a turn writes now. After its answer a session is closed: the next turn waits for that, it is not "busy"
const open = new Map<string, { answered: boolean; closed: Promise<void> }>();
const asks = new Map<number, (a: Answer) => void>();
let asked = 0;

/** A tool call is told once, and before the question about it (omp asks about some before it tells). */
const started = (turn: number, live: Live, id: string, name: string, input: unknown) => {
  if (live.started.has(id)) return;
  live.started.add(id);
  send({ t: "ev", turn, e: "tool", id, name, input: input ?? {} });
};
const askFor = (turn: number, live: Live, stopped = live.stop.signal): Ask => (call, signal) =>
  new Promise((res) => {
    started(turn, live, call.call, call.tool, call.input);
    const id = ++asked;
    const done = (a: Answer) => {
      if (!asks.delete(id)) return;
      stopped.removeEventListener("abort", off);
      signal?.removeEventListener("abort", off);
      res(a);
    };
    const off = () => done({ ok: false, why: "the turn was stopped" });
    asks.set(id, done);
    if (stopped.aborted || signal?.aborted) return off();
    stopped.addEventListener("abort", off);
    signal?.addEventListener("abort", off);
    send({ t: "ask", turn, ask: id, ...call });
  });

/** What omp is told besides the prompt. AGENTS.md and friends and skills: the folder's own and the ones above it; the
 *  person's private ones (~/.omp, ~/.claude) stay out. */
async function instructions(m: Run, cwd: string, fence?: string) {
  // omp takes one line that is the name of a file for that file; with a line end it is a text
  const append = m.append ? { appendSystemPrompt: `${m.append}\n` } : {};
  if (fence) {
    // omp's own system prompt looks around: at folders above, at git, at files an AGENTS.md names with @. A person inside a
    // fence may write that AGENTS.md. So here is a prompt of ours, with the text of that one file as it is
    const file = await inside(fence, cwd, "AGENTS.md").then((f) => textOf(f, 1_000_000)).catch(() => "");
    const own = file.trim() && `The instructions of this folder (AGENTS.md):\n\n${file.slice(0, 40_000)}`;
    const base = `You help a person in a chat. You work in the folder ${cwd} and know nothing of what is outside it: your file tools take paths in there; there is no shell and no web. Use the tools for what the folder holds, and say plainly when something cannot be done from here. Answer in the person's language, and briefly.`;
    return { systemPrompt: [base, own, m.append].filter(Boolean) as string[], contextFiles: [], noContextFiles: true, skills: [] };
  }
  const near = (file: string) => {
    const dir = path.dirname(file);
    return dir === cwd || cwd.startsWith(dir === "/" ? "/" : dir + path.sep) || dir.startsWith(cwd + path.sep);
  };
  const found = ((await sdk.discoverContextFiles(cwd, agentDir)) as { path: string; content: string }[]).filter((f) => near(f.path));
  // <project>/.claude/skills/<name>/SKILL.md belongs to <project>; its text is in that folder and not behind a link
  const skills = [];
  for (const s of ((await sdk.discoverSkills(cwd, agentDir, {})).skills as { filePath: string }[]).filter((s) => near(path.resolve(s.filePath, "../../../../x"))))
    if (await inside(await realpath(path.dirname(s.filePath)), "/", s.filePath).then(() => true, () => false)) skills.push(s);
  const top = await repoOf(cwd);
  // a repo may bring a system prompt too (`.omp/SYSTEM.md`). omp reads it by itself and nobody can give it another text, so
  // one that is a link to somewhere else ends the turn before the model hears of it
  for (const id of prompts.ids)
    for (const f of (await prompts.load(id, { cwd, agentDir })).items as { path: string }[])
      if (below(top, f.path) && (await inside(top, "/", f.path).then(() => false, () => true)))
        throw new Error(`${path.relative(cwd, f.path)} is a link to a file outside this repository, and its text would go to the model: put the text itself there, or remove the link`);
  return { ...append, contextFiles: await ownContext(found, top), skills };
}
const below = (top: string, p: string) => p === top || p.startsWith(top === "/" ? "/" : top + path.sep);

/** The top folder of the repository this folder is in, or the folder itself. */
async function repoOf(cwd: string): Promise<string> {
  for (let d = cwd; ; d = path.dirname(d)) {
    if (await stat(path.join(d, ".git")).then(() => true, () => false)) return d;
    if (d === path.dirname(d)) return cwd;
  }
}

/** What a repo tells the model comes from the repo. omp follows a link in it anywhere, and puts in every file its text names
 *  with `@`: an AGENTS.md with `@~/.ssh/id_ed25519` in it sent that key to the model with the first word, and nobody was
 *  asked. So those texts are read again here. The files above the repo are the person's own and stay as they are. */
async function ownContext(files: { path: string; content: string }[], top: string) {
  const own = (p: string) => inside(top, "/", p).then((real) => textOf(real, 1_000_000)).catch(() => null);
  const out = [];
  for (const f of files) {
    if (!below(top, f.path)) {
      out.push(f);
      continue;
    }
    const text = await own(f.path);
    if (text !== null) out.push({ ...f, content: await imports.expandAtImports(text, f.path, { readFile: own }) });
    else out.push({ ...f, content: `(${path.basename(f.path)} leads out of this repository, so its text is not here. When it matters, tell the person to put the text itself there.)` });
  }
  return out;
}

// approvals go through this: omp's dialog opens and waits; the answer comes from the gate (with its reason), which closes it
const waitForGate = (_prompt: unknown, o?: { signal?: AbortSignal }) =>
  new Promise<undefined>((res) => {
    if (!o?.signal || o.signal.aborted) return res(undefined); // nobody can answer: omp takes it as a no
    o.signal.addEventListener("abort", () => res(undefined), { once: true });
  });
const NOTHING = async () => undefined;
const ui = new Proxy({ approve: waitForGate, select: NOTHING, confirm: async () => false, input: NOTHING, editor: NOTHING, custom: NOTHING, getEditorText: () => "", onTerminalInput: () => () => {}, getAllThemes: async () => [], getTheme: NOTHING, setTheme: async () => ({ success: false }), getToolsExpanded: () => false, getLinkClicksAvailable: () => false } as Record<string, unknown>, {
  get: (o, k) => (k in o ? o[k as string] : typeof k === "string" && /^(set|notify|paste|rerender|refresh|add)/.test(k) ? () => {} : undefined),
});

type End = { stop: "end" | "cancelled" | "limit" | "failed"; error?: string };
/** How long a stopped turn may take to end. One that hangs is left behind, and its session is free again. Less than the
 *  server's own patience (8 s), so the host is not replaced for it. */
const PATIENCE = 6000;
async function run(m: Run, live: Live): Promise<void> {
  const say = (e: object) => send({ t: "ev", turn: m.turn, ...e });
  const usage = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
  let steps = 0, cost = 0, apiMs = 0;
  const { promise: closed, resolve: close } = Promise.withResolvers<void>();
  const mine = { answered: false, closed };
  const end = (e: End) => {
    if (mine.answered) return;
    mine.answered = true;
    send({ t: "done", turn: m.turn, stop: e.stop, error: e.error, usage, steps, cost, apiMs: Math.round(apiMs) });
  };
  for (let other = open.get(m.session); other; other = open.get(m.session)) {
    if (!other.answered) return end({ stop: "failed", error: "omp is still busy with this session: wait for its answer, or stop it" });
    await other.closed;
  }
  open.set(m.session, mine);
  let session: any, store: any, opened: Awaited<ReturnType<typeof storeOf>> | undefined;
  // it goes on alone after it was left behind, and must not begin anything any more
  let left = false;
  const work = async () => {
   try {
    const { auth, registry } = (opened = await storeOf(m));
    const { model, level } = modelOf(m.model, registry);
    if (!(await registry.getApiKey(model))) return end({ stop: "failed", error: `there is no key for ${model.provider}` });
    const cwd = await realpath(m.cwd).catch(() => {
      throw new Error(`there is no folder ${m.cwd}`);
    });
    const fence = m.fence ? await realpath(m.fence) : undefined;
    if (fence && cwd !== fence && !cwd.startsWith(fence + path.sep)) return end({ stop: "failed", error: "the folder of this turn is outside the person's own folder" });

    if (m.resume) {
      await folderFor(cwd);
      const file = await fileOf(m.session);
      if (!file) return end({ stop: "failed", error: `omp has no session ${m.session}` });
      store = await sdk.SessionManager.open(file, undefined, undefined, { initialCwd: cwd, throwIfMissing: true, suppressBreadcrumb: true });
      const home = await realpath(store.getCwd()).catch(() => store.getCwd());
      if (fence && home !== fence && !home.startsWith(fence + path.sep)) return end({ stop: "failed", error: `omp has no session ${m.session} in this folder` });
      if (home !== cwd) await store.moveTo(cwd); // continued in another folder: omp files it there from now on
    } else {
      store = sdk.SessionManager.create(cwd, await folderFor(cwd), undefined, { sessionId: m.session });
      const none = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
      for (const b of m.before ?? []) {
        const words = { content: [{ type: "text", text: b.text }], timestamp: Date.now() };
        store.appendMessage(b.role === "user" ? { role: "user", ...words } : { role: "assistant", ...words, api: model.api, provider: model.provider, model: model.id, usage: none, stopReason: "stop" });
      }
    }

    const images: object[] = [];
    const also: string[] = []; // staged uploads a fenced turn may read although they lie outside its folder
    let prompt = fence ? withoutMentions(m.prompt) : await ownMentions(m.prompt, cwd, keyPlaces);
    for (const a of m.attachments) {
      if (/^image\/(png|jpe?g|gif|webp)$/.test(a.mediaType)) images.push({ type: "image", mimeType: a.mediaType, data: (await readFile(a.path)).toString("base64") });
      else {
        await stat(a.path);
        also.push(path.resolve(a.path));
        prompt += `\n\nAttached file (${a.mediaType}): ${a.path}`;
      }
    }

    const tools = fence ? (m.plan ? TOOLS.fencePlan : TOOLS.fence) : m.plan ? TOOLS.plan : TOOLS.all;
    const guard = gate({ ask: askFor(m.turn, live), cwd, tools, clean, also, closed: keyPlaces, fence: fence ? { root: fence, also } : undefined });
    const own = (pi: any) => {
      guard(pi);
      if (fence) fenced(pi, { root: fence, cwd, also, plan: m.plan, natives });
      else if (!m.plan) bash(pi, { cwd, env: m.env, given: GIVEN, mark: (pid, on) => send({ t: "cmd", turn: m.turn, pid, on }) });
    };
    const made = await sdk.createAgentSession({
      cwd,
      agentDir,
      authStorage: auth,
      modelRegistry: registry,
      settings: settings.overlay({}),
      sessionManager: store,
      model,
      ...(level ? { thinkingLevel: level } : {}),
      // exactly these tools: no MCP server, plugin, hook or tool file of a folder runs in this process, next to the key
      toolNames: tools,
      restrictToolNames: true,
      allowRestrictedExtensionTools: true,
      preloadedPreparedExtensions: [{ path: "<purrclaws>", resolvedPath: "<purrclaws>", factory: own, error: null }],
      disableExtensionDiscovery: true,
      enableMCP: false,
      enableLsp: false,
      ...(await instructions(m, cwd, fence)),
      rules: [],
      promptTemplates: [],
      slashCommands: [],
      agentId: `purrclaws:${m.session}`,
      bindProcessState: false,
      hasUI: false,
      interactivePrompts: false,
      cacheWarming: "off",
    });
    if (left) return void (await made.session.dispose());
    session = made.session;
    live.session = session;
    // the gate is what makes a tool ask: without it nothing runs
    const loaded = session.extensionRunner?.hasHandlers?.("tool_call_final") && session.extensionRunner.hasHandlers("tool_approval_requested");
    if (!loaded) return end({ stop: "failed", error: "the permission gate did not load: nothing was run" });
    await wireUp(session, { reportSendError: aside, reportRuntimeError: aside, uiContext: ui, mode: "rpc" });
    if (!session.extensionRunner.hasUI()) return end({ stop: "failed", error: "the permission gate has no way to ask: nothing was run" });

    let since = performance.now();
    let last: any; // the last answer of the model
    session.subscribe((e: any) => {
      switch (e.type) {
        case "message_update": {
          const d = e.assistantMessageEvent;
          if (d.type === "text_delta" && d.delta) say({ e: "text", text: d.delta });
          else if (d.type === "thinking_delta" && d.delta) say({ e: "thinking", text: d.delta });
          break;
        }
        case "turn_start":
          since = performance.now();
          break;
        case "message_end":
          if (e.message.role !== "assistant") break;
          last = e.message;
          steps++;
          apiMs += performance.now() - since;
          for (const k of ["input", "output", "cacheRead", "cacheWrite"] as const) usage[k] += e.message.usage?.[k] ?? 0;
          cost += e.message.usage?.cost?.total ?? 0;
          break;
        case "tool_execution_start":
          started(m.turn, live, e.toolCallId, e.toolName, e.args);
          break;
        case "tool_execution_end":
          say({ e: "result", id: e.toolCallId, ok: !e.isError, ...resultOf(e.result) });
          live.started.delete(e.toolCallId); // some models count their calls from 0 again in every answer
          break;
        case "auto_retry_start":
          say({ e: "note", text: clean(`trying again (${e.attempt} of ${e.maxAttempts}): ${e.errorMessage ?? ""}`) });
          break;
        case "auto_compaction_start":
          say({ e: "note", text: `making the conversation shorter (${e.reason ?? "auto"})` });
          break;
        case "notice":
          say({ e: "note", text: clean(`${e.level}: ${e.message}`) });
      }
    });
    if (live.stop.signal.aborted) return end({ stop: "cancelled" });
    const onStop = () => void session.abort({ reason: "stopped" }).catch(aside);
    live.stop.signal.addEventListener("abort", onStop, { once: true });
    // the file is there from the first word on: a turn stopped before its answer can still be continued
    await store.ensureOnDisk();
    await session.prompt(prompt, { ...(images.length ? { images } : {}), expandPromptTemplates: false, runCommands: false, throwOnDrop: true });
    if (live.stop.signal.aborted) end({ stop: "cancelled" });
    else if (last?.stopReason === "error" || last?.stopReason === "aborted") {
      const { text, dump } = refusal(last.errorMessage || "the model stopped without an answer");
      if (dump && path.basename(path.dirname(dump)) === "http-400-requests") await rm(dump, { force: true }).catch(aside);
      end({ stop: "failed", error: clean(text) });
    } else if (last?.stopReason === "length") end({ stop: "limit" });
    else if (!last) end({ stop: "failed", error: "the model gave no answer" });
    else end({ stop: "end" });
   } catch (e) {
    end(live.stop.signal.aborted ? { stop: "cancelled" } : { stop: "failed", error: words(e) });
   }
  };
  try {
    left = !(await endsInTime(work(), live.stop.signal, PATIENCE));
    if (left) aside("a stopped turn did not end and was left behind"), end({ stop: "cancelled" });
  } finally {
    // a session closes its file itself
    const closing = Promise.resolve(session ? session.dispose() : store?.close()).catch(aside);
    await (left ? Promise.race([closing, Bun.sleep(1000)]) : closing);
    opened?.close();
    open.delete(m.session);
    close();
    send({ t: "closed", turn: m.turn });
  }
}

function resultOf(r: any): { output: string; images: { mediaType: string; data: string }[] } {
  const parts = Array.isArray(r?.content) ? r.content : typeof r === "string" ? [{ type: "text", text: r }] : [];
  return {
    output: clean(parts.filter((p: any) => p?.type === "text").map((p: any) => p.text ?? "").join("\n")),
    images: parts.filter((p: any) => p?.type === "image" && typeof p.data === "string").map((p: any) => ({ mediaType: p.mimeType ?? "image/png", data: p.data })),
  };
}

// ── questions without a turn ──────────────────────────────────────────────────────────────────────────────────────
async function models() {
  await registry.awaitBackgroundRefresh?.();
  const list = registry.getAvailable("chat") as any[];
  return list.map((m) => ({
    value: `${m.provider}/${m.id}`,
    displayName: m.name ?? m.id,
    description: [m.provider, m.contextWindow && `${Math.round(m.contextWindow / 1000)}k context`, m.reasoning && "reasoning"].filter(Boolean).join(" · "),
  }));
}
async function fork(session: string, to: string) {
  const file = await fileOf(session);
  if (!file) throw new Error(`omp has no session ${session}`);
  const from = await sdk.SessionManager.open(file, undefined, undefined, { throwIfMissing: true, suppressBreadcrumb: true });
  const cwd = from.getCwd();
  await from.close();
  const folder = await folderFor(cwd);
  const m = await sdk.SessionManager.forkFrom((await fileOf(session)) ?? file, cwd, folder, undefined, { sessionId: to, suppressBreadcrumb: true, repairInterruptedTail: true });
  await m.ensureOnDisk();
  await m.close();
  return to;
}
const reply = (id: number, work: Promise<unknown>) => work.then((ok) => send({ t: "reply", id, ok }), (e) => send({ t: "reply", id, error: words(e) }));

// ── orders ────────────────────────────────────────────────────────────────────────────────────────────────────────
let ready: Promise<void> = Promise.reject(new Error("no init yet"));
ready.catch(() => {});
function take(m: Order) {
  switch (m.t) {
    case "init":
      ready = init(m);
      ready.catch((e) => {
        send({ t: "broken", error: `omp's SDK did not load: ${words(e)}` });
        setTimeout(() => process.exit(3), 100);
      });
      return;
    case "keys":
      return void ready.then(() => setKeys(m.keys));
    case "run": {
      const live: Live = { stop: new AbortController(), started: new Set() };
      turns.set(m.turn, live);
      return void ready.then(() => run(m, live)).finally(() => turns.delete(m.turn));
    }
    case "answer":
      return asks.get(m.ask)?.({ ok: m.ok === true, why: m.why || "no" });
    case "cancel":
      return turns.get(m.turn)?.stop.abort();
    case "ping":
      return send({ t: "reply", id: m.id, ok: true });
    case "models":
      return void reply(m.id, ready.then(models));
    case "fork":
      return void reply(m.id, ready.then(() => fork(m.session, m.to)));
  }
}

const dec = new TextDecoder();
let rest = "";
for await (const chunk of Bun.stdin.stream()) {
  const lines = (rest + dec.decode(chunk, { stream: true })).split("\n");
  rest = lines.pop() ?? "";
  for (const l of lines) {
    if (!l) continue;
    try {
      take(JSON.parse(l));
    } catch (e) {
      aside("an order I could not read:", (e as Error).message); // never the line itself: it may hold the key
    }
  }
}
// the server is gone (also after a kill -9): stop what runs, let the session files be written, go
for (const pid of running) killGroup(pid);
for (const l of turns.values()) l.stop.abort();
await Promise.race([Promise.allSettled([...turns.values()].map((l) => l.session?.dispose?.())), Bun.sleep(1500)]);
process.exit(0);

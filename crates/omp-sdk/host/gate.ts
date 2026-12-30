// Which tool calls ask a person, and which are refused outright. omp has its own idea of what is harmless (a web page,
// a web search); here everything that writes, runs or leaves the machine asks.
import { lstat, realpath } from "node:fs/promises";
import path from "node:path";

export type Kind = "read" | "search" | "edit" | "execute" | "fetch" | "think" | "other";
export type Answer = { ok: boolean; why: string };
export type Ask = (call: { tool: string; name?: string; kind: Kind; input: unknown; call: string }, signal?: AbortSignal) => Promise<Answer>;

/** Tools of a turn that may do everything a person allows; of one that only reads; of one inside a fence. */
export const TOOLS = {
  all: ["read", "grep", "glob", "edit", "write", "bash", "todo", "web_search"],
  plan: ["read", "grep", "glob", "todo"],
  fence: ["read", "grep", "glob", "edit", "write", "todo"],
  fencePlan: ["read", "grep", "glob", "todo"],
};

const KINDS: Record<string, Kind> = { read: "read", grep: "search", glob: "search", edit: "edit", write: "edit", bash: "execute", todo: "think", web_search: "fetch" };
const QUIET = new Set<Kind>(["read", "search", "think"]);
export const needsPerson = (k: Kind) => !QUIET.has(k);
/** What a question calls a tool that does more than its name says: "always" for `read (fetch)`, a web page, is remembered
 *  under that name and does not open `ssh://` or another session. */
export const nameOf = (tool: string, kind: Kind) => (KINDS[tool] && KINDS[tool] !== kind ? `${tool} (${kind})` : tool);

// omp's own addresses (`skill://…`): the ones that only read this session's own things pass, the ones that go to a forge
// are a fetch, ssh runs on another machine, everything else (other sessions, settings, processes) asks as "other"
const SCHEMES: Record<string, Kind> = { skill: "read", local: "read", help: "read", omp: "read", conflict: "read", http: "fetch", https: "fetch", issue: "fetch", pr: "fetch", mr: "fetch", ssh: "execute" };
const LOUD: Kind[] = ["execute", "other", "fetch", "edit", "search", "read", "think"]; // the strongest first

const strings = (v: unknown): string[] => (typeof v === "string" ? [v] : Array.isArray(v) ? v.flatMap(strings) : []);

/** Every path-like argument of a file tool. A list in one string (`a.ts;b.ts`) counts part by part as well as whole. */
function pathsOf(input: unknown): string[] {
  const o = (input ?? {}) as Record<string, unknown>;
  const all = [o.path, o.paths, o.file, o.file_path, o.glob].flatMap(strings);
  return all.flatMap((p) => [p, ...p.split(/[;,\s]+/)]).filter(Boolean);
}

// the kernel's view of processes: this host's own memory, files and channel are in there. And where a container has its
// secrets: reading a file asks nobody
const KERNEL = /^\/(proc|dev|sys|run\/secrets)(\/|$)/;
async function inKernel(p: string, cwd: string): Promise<boolean> {
  const abs = path.resolve(cwd, p.replace(/:[^/]*$/, ""));
  if (KERNEL.test(abs) || KERNEL.test(path.resolve(cwd, p))) return true;
  return KERNEL.test(await realpath(abs).catch(() => abs));
}

/** What a call does, or why it may not run at all. */
export async function classify(tool: string, input: unknown, cwd: string): Promise<{ kind: Kind; no?: string }> {
  const kind = KINDS[tool] ?? "other";
  if (!["read", "search", "edit"].includes(kind)) return { kind };
  const kinds: Kind[] = [kind];
  for (const p of pathsOf(input)) {
    const scheme = /^["'`(<]*([a-z][a-z0-9+.-]*):\/\//i.exec(p)?.[1]?.toLowerCase();
    if (scheme) kinds.push(SCHEMES[scheme] ?? "other");
    else if (/^["'`(<]*www\./i.test(p)) kinds.push("fetch");
    else if (await inKernel(p, cwd)) return { kind, no: "files of the kernel and of other processes (/proc, /dev, /sys) and secrets (/run/secrets) are not readable here" };
  }
  return { kind: LOUD.find((k) => kinds.includes(k)) ?? kind };
}

/** `p` as a real place inside `root` (every symlink followed, also in the part that exists of a new file), or a refusal. */
export async function inside(root: string, cwd: string, p: unknown, also: string[] = []): Promise<string> {
  if (typeof p !== "string" || !p.trim() || p.includes("\0")) throw new Error("a path is needed");
  const abs = path.resolve(cwd, p);
  if (also.includes(abs)) return abs;
  const no = new Error(`${p} is outside your folder (${root}): this session works only in there`);
  const rest: string[] = [];
  let at = abs;
  for (;;) {
    const real = await realpath(at).catch((e: NodeJS.ErrnoException) => {
      if (e.code !== "ENOENT") throw no;
      return null;
    });
    if (real !== null) {
      const full = path.join(real, ...rest);
      if (full !== root && !full.startsWith(root === "/" ? "/" : root + path.sep)) throw no;
      return full;
    }
    if (await lstat(at).then(() => true, () => false)) throw no; // a symlink to nowhere: writing it would make a file there
    rest.unshift(path.basename(at));
    at = path.dirname(at);
  }
}

/** The gate as an omp extension: omp's own permission prompt (mode always-ask) and its last check before a tool runs. */
export function gate(t: { ask: Ask; cwd: string; tools: string[]; clean: (s: string) => string; fence?: { root: string; also: string[] } }) {
  return (pi: any) => {
    const allowed = new Set<string>();
    const key = (id: string, input: unknown) => `${id} ${JSON.stringify(input ?? null)}`;
    // what nobody can allow: a tool this turn does not have, a place outside its fence. No card is shown for it
    const refused = async (tool: string, input: any): Promise<string | undefined> => {
      if (!t.tools.includes(tool)) return `the tool ${tool} is not available in this session`;
      if (!t.fence || tool === "todo") return undefined;
      const { root, also } = t.fence;
      return inside(root, t.cwd, input?.path ?? ".", tool === "read" ? also : []).then(() => undefined, (e) => e.message);
    };
    // 1. omp asks before every tool it calls "write" or "exec"
    pi.on("tool_approval_requested", (e: any, ctx: any) => {
      const say = (a: Answer) => {
        if (a.ok) allowed.add(key(e.toolCallId, e.input));
        ctx.resolveToolApproval(e.approvalId, a.ok ? "once" : "deny", a.ok ? undefined : { reason: a.why });
      };
      void (async () => {
        const c = await classify(e.toolName, e.input, t.cwd);
        const no = c.no ?? (await refused(e.toolName, e.input));
        if (no) return say({ ok: false, why: no });
        // omp thinks a person is needed: then one is, whatever the name says
        const kind = needsPerson(c.kind) ? c.kind : "other";
        say(await t.ask({ tool: e.toolName, name: nameOf(e.toolName, kind), kind, input: e.input, call: e.toolCallId }, e.signal));
      })().catch((err) => say({ ok: false, why: `the question could not be asked: ${err?.message ?? err}` }));
    });
    // 2. the last check, with the input that really runs: what omp calls harmless and we do not (web pages, web search)
    //    asks here; a yes counts only for the very same input
    pi.on("tool_call_final", async (e: any, ctx: any) => {
      const c = await classify(e.toolName, e.input, t.cwd);
      const no = c.no ?? (await refused(e.toolName, e.input));
      if (no) return { block: true, reason: no };
      if (!needsPerson(c.kind) || allowed.delete(key(e.toolCallId, e.input))) return undefined;
      const a = await t.ask({ tool: e.toolName, name: nameOf(e.toolName, c.kind), kind: c.kind, input: e.input, call: e.toolCallId }, ctx?.signal);
      return a.ok ? undefined : { block: true, reason: `Tool call denied: ${e.toolName}\nReason: ${a.why}` };
    });
    // 3. a key that a command printed never reaches the model, the session file or the page
    pi.on("tool_result", (e: any) => {
      let cut = false;
      const content = (e.content ?? []).map((b: any) => {
        if (b?.type !== "text") return b;
        const text = t.clean(b.text ?? "");
        if (text !== b.text) cut = true;
        return { ...b, text };
      });
      return cut ? { content } : undefined;
    });
  };
}

/** omp reads a file named as `@path` in a prompt without a tool call. Inside a fence such a name becomes plain text. */
export const withoutMentions = (prompt: string) => prompt.replace(/(^|[\s([{<"'`])(@+)(?=\S)/g, (_, before: string, ats: string) => before + "@ ".repeat(ats.length));

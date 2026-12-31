// Which tool calls ask a person, and which are refused outright. omp has its own idea of what is harmless (a web page,
// a web search); here everything that writes, runs or leaves the machine asks.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { lstat, realpath } from "node:fs/promises";
import { homedir } from "node:os";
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
 *  under that name and does not open `ssh://` or another session, and one for `edit` does not open the rest of the disk. */
export const nameOf = (tool: string, kind: Kind, outside = false) => (outside ? `${tool} (outside)` : KINDS[tool] && KINDS[tool] !== kind ? `${tool} (${kind})` : tool);

// omp's own addresses (`skill://…`): the ones that only read this session's own things pass, the ones that go to a forge
// are a fetch, ssh runs on another machine, everything else (other sessions, settings, processes) asks as "other"
const SCHEMES: Record<string, Kind> = { skill: "read", local: "read", help: "read", omp: "read", conflict: "read", http: "fetch", https: "fetch", issue: "fetch", pr: "fetch", mr: "fetch", ssh: "execute" };
const LOUD: Kind[] = ["execute", "other", "fetch", "edit", "search", "read", "think"]; // the strongest first

const strings = (v: unknown): string[] => (typeof v === "string" ? [v] : Array.isArray(v) ? v.flatMap(strings) : []);

/** Every path-like argument of a file tool, as it is written. */
const written = (tool: string, input: unknown): string[] => {
  const o = (input ?? {}) as Record<string, unknown>;
  return [o.path, o.paths, o.file, o.file_path, o.glob, tool === "glob" ? o.pattern : undefined].flatMap(strings);
};
/** A list in one string (`a.ts;b.ts`) counts part by part as well as whole. The folder's own name may hold a space or a
 *  comma: it is taken off the front of each part first, or every path written whole would count as one outside. */
const parts = (all: string[], cwd: string) => {
  const names = [cwd, `~/${path.relative(homedir(), cwd)}`].map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const own = new RegExp(`(^|[;,\\s])(?:${names.join("|")})(?:/|(?=$|[;,\\s]))`, "g");
  return all.flatMap((p) => [p, ...p.replace(own, "$1./").split(/[;,\s]+/)]).filter(Boolean);
};

// omp reads more into a path than is written there: `:/a`, `@~/a` and `[/a#1F]` are all `/a` for it, a wide space is a
// space. The page and the rules of the server take a path as it stands, so `:~/.bashrc` was a new file in the chat's own
// folder for them, passed "Accept edits" without a card, and omp wrote the person's `.bashrc`. A path that says one thing
// and means another is refused, and so is one with characters that hide or turn what is behind them
const ODD = /^[\s:]|\s$|^@[/\\~]|^\[.*#[^/]*\]$|^file:|^\\\\|[\u0000-\u001f\u007f-\u00a0\u061c\u2000-\u200f\u2028-\u202f\u205f-\u206f\u3000\ufeff]/i;
const ODD_WORDS = "that is not plainly a path: write the path alone, with nothing in front of it and nothing around it";

// the kernel's view of processes: this host's own memory, files and channel are in there. And where a container has its
// secrets: reading a file asks nobody
const KERNEL = /^\/(proc|dev|sys|run\/secrets)(\/|$)/;
/** Also: is it one of `closed`, the places of the keys that the server named, or in one of them? */
async function shut(p: string, cwd: string, closed: string[] = []): Promise<boolean> {
  const home = p.startsWith("~/") ? homedir() + p.slice(1) : p;
  const keys = [...closed, ...(await Promise.all(closed.map((c) => realpath(c).catch(() => c))))];
  const no = (at: string) => KERNEL.test(at) || keys.some((k) => at === k || at.startsWith(k + path.sep));
  for (const n of [home, home.replace(/:[^/]*$/, ""), home.replace(/:.*$/, "")].flatMap((n) => [n, ...alike(n)])) {
    const abs = path.resolve(cwd, n);
    if (no(abs) || no(await realpath(abs).catch(() => abs))) return true;
  }
  return false;
}

/** The keys that are in the closed places now: a search over a folder above one of them would answer with its line. */
function keysIn(closed: string[]): string[] {
  const files = (p: string): string[] => {
    try {
      const is = statSync(p);
      return is.isDirectory() ? readdirSync(p).flatMap((n) => files(path.join(p, n))) : is.isFile() && is.size < 65536 ? [p] : [];
    } catch {
      return [];
    }
  };
  const first = (f: string) => {
    try {
      return readFileSync(f, "utf8").split("\n").map((l) => l.trim()).find(Boolean) ?? "";
    } catch {
      return "";
    }
  };
  return closed.flatMap(files).map(first).filter((k) => k.length >= 8);
}

/** The other names omp looks for when a file is not there: letters as a Mac writes them, a curly quote, a shell's backslash. */
const alike = (p: string) => {
  const nfd = p.normalize("NFD");
  const all = [p, nfd].flatMap((n) => [n, n.replace(/'/g, "\u2019")]);
  return [...all, p.replace(/ (AM|PM)\./g, "\u202f$1."), p.replace(/\\([ \t"'(){}[\]])/g, "$1")].filter((n) => n !== p);
};

/** Does this path (or pattern) lead out of the folder, by its words or through a link? */
async function leadsOut(p: string, cwd: string, also: string[]): Promise<boolean> {
  const home = p === "~" || p.startsWith("~/") ? homedir() + p.slice(1) : p;
  const plain = home.split("/");
  const wild = plain.findIndex((s) => /[*?[{]/.test(s));
  // with a selector (`a.ts:10-20`), into an archive (`a.zip:b/c`), and what omp tries when there is no such file
  const names = [home, home.replace(/:[^/]*$/, ""), home.replace(/:.*$/, "")].flatMap((n) => [n, ...alike(n)]);
  if (wild >= 0) names.push(plain.slice(0, wild).join("/") || (home.startsWith("/") ? "/" : "."));
  for (const one of new Set(names.filter(Boolean))) {
    // omp takes a bare `/` for "here"
    const abs = /^\/+$/.test(one) && wild < 0 ? cwd : path.resolve(cwd, one);
    if (also.includes(abs)) continue;
    if (await inside(cwd, cwd, abs).then(() => false, () => true)) return true;
  }
  return false;
}

/** Is there anything by this name? When there is not, omp's `read` opens the one file somewhere below whose path ends like it:
 *  another file than the card and the rules saw, and it may be a link to any place. */
export async function isThere(p: string, cwd: string): Promise<boolean> {
  const one = async (p: string): Promise<boolean> => {
    if (/^["'`(<]*([a-z][a-z0-9+.-]*:\/\/|www\.)/i.test(p) || /[*?[{]/.test(p)) return true;
    const home = p === "~" || p.startsWith("~/") ? homedir() + p.slice(1) : p;
    for (const n of [home, home.replace(/:[^/]*$/, ""), home.replace(/:.*$/, "")].flatMap((n) => [n, ...alike(n)]))
      if (n && (await lstat(path.resolve(cwd, n)).then(() => true, () => false))) return true;
    return false;
  };
  if (await one(p)) return true;
  const list = p.split(/[;,\s]+/).filter(Boolean);
  return list.length > 1 && (await Promise.all(list.map(one))).every(Boolean);
}

/** What a call does, or why it may not run at all. `also`: files outside the folder that this turn was given. */
export async function classify(tool: string, input: unknown, cwd: string, also: string[] = [], closed: string[] = []): Promise<{ kind: Kind; no?: string; outside?: boolean }> {
  const kind = KINDS[tool] ?? "other";
  if (!["read", "search", "edit"].includes(kind)) return { kind };
  const kinds: Kind[] = [kind];
  let outside = false;
  const all = written(tool, input);
  if (kind === "edit" ? all.some((p) => ODD.test(p)) : parts(all, cwd).some((p) => ODD.test(p) && !/^\s*[a-z][a-z0-9+.-]*:\/\//i.test(p.replace(/^file:/i, "")))) return { kind, no: ODD_WORDS };
  for (const p of parts(all, cwd)) {
    const scheme = /^["'`(<]*([a-z][a-z0-9+.-]*):\/\//i.exec(p)?.[1]?.toLowerCase();
    if (scheme) kinds.push(SCHEMES[scheme] ?? "other");
    else if (/^["'`(<]*www\./i.test(p)) kinds.push("fetch");
    else if (await shut(p, cwd, closed)) return { kind, no: "files of the kernel and of other processes (/proc, /dev, /sys) and secrets (/run/secrets, the files with model keys) are not readable here" };
  }
  // only what is in the folder is read without a question: a file that came with a repo can tell the model to look anywhere
  for (const p of kind === "edit" ? all : parts(all, cwd)) if (!/^["'`(<]*([a-z][a-z0-9+.-]*:\/\/|www\.)/i.test(p) && (await leadsOut(p, cwd, also))) outside = true;
  if (outside && kind !== "edit") kinds.push("other");
  return { kind: LOUD.find((k) => kinds.includes(k)) ?? kind, outside };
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
export function gate(t: { ask: Ask; cwd: string; tools: string[]; clean: (s: string) => string; also?: string[]; closed?: string[]; fence?: { root: string; also: string[] } }) {
  return (pi: any) => {
    const allowed = new Set<string>();
    const key = (id: string, input: unknown) => `${id} ${JSON.stringify(input ?? null)}`;
    // what nobody can allow: a tool this turn does not have, a place outside its fence. No card is shown for it
    const refused = async (tool: string, input: any, outside?: boolean): Promise<string | undefined> => {
      if (!t.tools.includes(tool)) return `the tool ${tool} is not available in this session`;
      if (t.fence && outside) return `that is outside your folder (${t.fence.root}): this session works only in there`;
      if (!t.fence && tool === "read") for (const p of written(tool, input)) if (!(await isThere(p, t.cwd))) return `there is no ${p} here: look for it with glob, then read it by its whole path`;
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
        const c = await classify(e.toolName, e.input, t.cwd, t.also, t.closed);
        const no = c.no ?? (await refused(e.toolName, e.input, c.outside));
        if (no) return say({ ok: false, why: no });
        // omp thinks a person is needed: then one is, whatever the name says
        const kind = needsPerson(c.kind) ? c.kind : "other";
        say(await t.ask({ tool: e.toolName, name: nameOf(e.toolName, kind, c.outside), kind, input: e.input, call: e.toolCallId }, e.signal));
      })().catch((err) => say({ ok: false, why: `the question could not be asked: ${err?.message ?? err}` }));
    });
    // 2. the last check, with the input that really runs: what omp calls harmless and we do not (web pages, web search)
    //    asks here; a yes counts only for the very same input
    pi.on("tool_call_final", async (e: any, ctx: any) => {
      const c = await classify(e.toolName, e.input, t.cwd, t.also, t.closed);
      const no = c.no ?? (await refused(e.toolName, e.input, c.outside));
      if (no) return { block: true, reason: no };
      if (!needsPerson(c.kind) || allowed.delete(key(e.toolCallId, e.input))) return undefined;
      const a = await t.ask({ tool: e.toolName, name: nameOf(e.toolName, c.kind, c.outside), kind: c.kind, input: e.input, call: e.toolCallId }, ctx?.signal);
      return a.ok ? undefined : { block: true, reason: `Tool call denied: ${e.toolName}\nReason: ${a.why}` };
    });
    // 3. a key that a command printed never reaches the model, the session file or the page
    pi.on("tool_result", (e: any) => {
      let cut = false;
      const keys = keysIn(t.closed ?? []);
      const content = (e.content ?? []).map((b: any) => {
        if (b?.type !== "text") return b;
        const text = keys.reduce((s, k) => s.replaceAll(k, "<a model key>"), t.clean(b.text ?? ""));
        if (text !== b.text) cut = true;
        return { ...b, text };
      });
      return cut ? { content } : undefined;
    });
  };
}

/** omp reads a file named as `@path` in a prompt without a tool call. Inside a fence such a name becomes plain text. */
export const withoutMentions = (prompt: string) => prompt.replace(/(^|[\s([{<"'`])(@+)(?=\S)/g, (_, before: string, ats: string) => before + "@ ".repeat(ats.length));

/** The same for every other turn, but for files of its own folder: the words of a turn also come from other agents, from a
 *  room or a task, and none of them may have a file read that the model itself would have to ask for. */
export async function ownMentions(prompt: string, cwd: string, closed: string[] = []): Promise<string> {
  const names = [...prompt.matchAll(/@(?:"([^"]+)"|'([^']+)'|([^\s@]+))/g)].map((m) => m[1] ?? m[2] ?? m[3]!);
  for (const n of names) {
    // the end of a sentence is not part of a name
    const tries = [n, n.replace(/[.,;:!?)\]}"'`>]+$/, "")];
    for (const p of tries) if (ODD.test(p) || (await leadsOut(p, cwd, [])) || (await shut(p, cwd, closed))) return withoutMentions(prompt);
  }
  return prompt;
}

// purrclaws' own tools for omp. `bash`: a real child process per command, with the turn's variables, its own process
// group and nothing of this host's (omp's own shell runs inside the host process, next to the key, and has one
// environment for all sessions). `fenced`: file tools that cannot leave one folder.
import { constants } from "node:fs";
import { mkdir, open, readdir, stat } from "node:fs/promises";
import path from "node:path";
import { inside } from "./gate";

const MAX = 50_000; // characters of a result the model gets
const text = (s: string, isError = false) => ({ content: [{ type: "text", text: s }], details: {}, ...(isError ? { isError } : {}) });

/** The last MAX characters of what a command prints, however much that is. */
class Tail {
  #s = "";
  #cut = 0;
  chunks = 0;
  add(s: string) {
    this.chunks++;
    this.#s += s;
    if (this.#s.length > MAX * 2) this.#trim();
  }
  #trim() {
    const over = this.#s.length - MAX;
    if (over <= 0) return;
    this.#cut += over;
    this.#s = this.#s.slice(over);
  }
  get value() {
    this.#trim();
    return this.#cut ? `[${this.#cut} earlier characters are left out]\n${this.#s}` : this.#s;
  }
}

/** Every command that runs now, by its process group: stopped when the host goes down. */
export const running = new Set<number>();

/** Waits for the work; when it is stopped, for so many ms longer. False: it did not end. */
export async function endsInTime(work: Promise<unknown>, stop: AbortSignal, ms: number): Promise<boolean> {
  const late = Promise.withResolvers<false>();
  let timer: Timer | undefined;
  const onStop = () => (timer = setTimeout(() => late.resolve(false), ms));
  if (stop.aborted) onStop();
  else stop.addEventListener("abort", onStop, { once: true });
  try {
    return await Promise.race([work.then(() => true as const), late.promise]);
  } finally {
    stop.removeEventListener("abort", onStop);
    clearTimeout(timer);
  }
}

export function killGroup(pid: number, how: NodeJS.Signals = "SIGKILL") {
  try {
    process.kill(-pid, how);
  } catch {}
}

const HOST_ONLY = /^(PI_|OMP_|BUN_|NODE_|PURRCLAWS_|PURRBOT_)/;
export function commandEnv(given: Record<string, string>, extra: Record<string, string>): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(given)) if (!HOST_ONLY.test(k)) env[k] = v;
  // a pager or a question on a terminal nobody sees would wait forever
  return { ...env, TERM: "dumb", PAGER: "cat", GIT_PAGER: "cat", GIT_TERMINAL_PROMPT: "0", ...extra };
}

export function bash(pi: any, t: { cwd: string; env: Record<string, string>; given: Record<string, string>; mark: (pid: number, on: boolean) => void }) {
  const z = pi.zod;
  pi.registerTool({
    name: "bash",
    label: "Bash",
    description:
      "Run a command with bash -c in the session's folder and get what it prints. Each command starts fresh: `cd` and variables do not carry over (use cwd, or && in one command). A program that keeps running goes in the background with its output in a file: `server > server.log 2>&1 &`.",
    parameters: z.object({
      command: z.string().describe("The command line"),
      cwd: z.string().optional().describe("Folder to run it in; relative to the session's folder"),
      timeout: z.number().optional().describe("Seconds until it is stopped (300 when left out, 3600 at most)"),
    }),
    loadMode: "essential",
    approval: "exec",
    async execute(_id: string, p: { command: string; cwd?: string; timeout?: number }, signal?: AbortSignal) {
      const cwd = path.resolve(t.cwd, p.cwd ?? ".");
      const seconds = Math.min(Math.max(Number(p.timeout) || 300, 1), 3600);
      if (signal?.aborted) return text("stopped before it started", true);
      const c = Bun.spawn(["bash", "-c", p.command], { cwd, env: commandEnv(t.given, t.env), stdin: "ignore", stdout: "pipe", stderr: "pipe", detached: true });
      running.add(c.pid);
      t.mark(c.pid, true);
      let why = "";
      const stop = (w: string) => {
        why ||= w;
        killGroup(c.pid);
      };
      const onAbort = () => stop("stopped by the person");
      signal?.addEventListener("abort", onAbort, { once: true });
      const timer = setTimeout(() => stop(`stopped after ${seconds} s`), seconds * 1000);
      const out = new Tail();
      const pipes = [c.stdout, c.stderr].map(async (s) => {
        const dec = new TextDecoder();
        for await (const b of s as unknown as AsyncIterable<Uint8Array>) out.add(dec.decode(b, { stream: true }));
      });
      try {
        const code = await c.exited;
        // read what is still in the pipes. Something left in the background may hold them open for ever: its words are not
        // this command's result, so three quiet looks in a row are enough (one could just mean that this process was busy)
        const all = Promise.allSettled(pipes).then(() => true);
        for (let quiet = 0, looks = 0; quiet < 3 && looks < 20; looks++) {
          const before = out.chunks;
          if (await Promise.race([all, Bun.sleep(100).then(() => false)])) break;
          quiet = out.chunks === before ? quiet + 1 : 0;
        }
        const said = out.value.trimEnd();
        const end = why || (code === 0 ? "" : c.signalCode ? `killed by ${c.signalCode}` : `exit code ${code}`);
        return text([said, end && `[${end}]`].filter(Boolean).join("\n") || "(no output)", Boolean(end));
      } finally {
        clearTimeout(timer);
        signal?.removeEventListener("abort", onAbort);
        running.delete(c.pid);
        t.mark(c.pid, false);
      }
    },
  });
}

const IMAGES: Record<string, string> = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp" };
const clip = (s: string) => (s.length > MAX ? `${s.slice(0, MAX)}\n[cut: ${s.length - MAX} more characters]` : s);

async function bytesOf(file: string, max: number) {
  // the last part must be a plain file: no symlink put there in the meantime, no pipe that never ends
  const f = await open(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const s = await f.stat();
    if (!s.isFile()) throw new Error("not a plain file");
    if (s.size > max) throw new Error(`too big (${s.size} bytes, ${max} at most)`);
    return await f.readFile();
  } finally {
    await f.close();
  }
}
/** A plain text file of a fenced folder, up to `max` bytes. */
export const textOf = async (file: string, max: number) => (await bytesOf(file, max)).toString("utf8");
async function save(file: string, content: string) {
  await mkdir(path.dirname(file), { recursive: true });
  const f = await open(file, constants.O_WRONLY | constants.O_CREAT | constants.O_TRUNC | constants.O_NOFOLLOW | constants.O_NONBLOCK, 0o666);
  try {
    if (!(await f.stat()).isFile()) throw new Error("not a plain file");
    await f.writeFile(content);
  } finally {
    await f.close();
  }
}

/** read, grep, glob, write and edit for one folder. Each works out the real place first and refuses any other. */
export function fenced(pi: any, t: { root: string; cwd: string; also: string[]; plan: boolean; natives: any }) {
  const z = pi.zod;
  const at = (p: unknown, also: string[] = []) => inside(t.root, t.cwd, p, also);
  const show = (p: string) => path.relative(t.cwd, p) || ".";
  const tool = (name: string, approval: "read" | "write", description: string, parameters: unknown, run: (p: any, signal?: AbortSignal) => Promise<unknown>) =>
    pi.registerTool({ name, label: name, description, parameters, approval, loadMode: "essential", execute: (_id: string, p: unknown, signal?: AbortSignal) => run(p, signal) });

  tool("read", "read", "Read a file (numbered lines), a picture, or a folder's list.", z.object({ path: z.string(), offset: z.number().optional().describe("first line, from 1"), limit: z.number().optional().describe("how many lines") }), async (p) => {
    const file = await at(p.path, t.also);
    if ((await stat(file)).isDirectory()) {
      const list = (await readdir(file, { withFileTypes: true })).map((e) => (e.isDirectory() ? `${e.name}/` : e.name)).sort();
      return text(clip(list.join("\n")) || "(empty folder)");
    }
    const mime = IMAGES[path.extname(file).slice(1).toLowerCase()];
    if (mime) return { content: [{ type: "image", data: (await bytesOf(file, 5_000_000)).toString("base64"), mimeType: mime }], details: {} };
    const b = await bytesOf(file, 20_000_000);
    if (b.subarray(0, 8000).includes(0)) return text(`${show(file)} is not a text file (${b.length} bytes)`, true);
    const lines = b.toString("utf8").split("\n");
    const from = Math.max(1, Math.floor(p.offset ?? 1));
    const some = lines.slice(from - 1, from - 1 + Math.max(1, Math.floor(p.limit ?? 2000)));
    const more = lines.length - (from - 1 + some.length);
    return text(clip(some.map((l, i) => `${from + i}\t${l}`).join("\n")) + (more > 0 ? `\n[${more} more lines: read again with offset ${from + some.length}]` : ""));
  });
  tool("grep", "read", "Search file contents with a regular expression.", z.object({ pattern: z.string(), path: z.string().optional().describe("file or folder; the session's folder when left out"), glob: z.string().optional().describe("only files that match, like *.ts"), ignoreCase: z.boolean().optional() }), async (p, signal) => {
    const where = await at(p.path ?? ".");
    const dir = (await stat(where)).isDirectory();
    const r = await t.natives.grep({ pattern: p.pattern, path: where, ...(p.glob ? { glob: p.glob } : {}), ignoreCase: p.ignoreCase === true, followLinks: false, maxCount: 300, maxColumns: 400, timeoutMs: 20_000, signal });
    const lines = r.matches.map((m: any) => `${show(dir ? path.resolve(where, m.path) : where)}:${m.lineNumber}: ${m.line}`);
    return text(clip(lines.join("\n")) || "nothing found");
  });
  tool("glob", "read", "Find files by name, like **/*.ts.", z.object({ pattern: z.string(), path: z.string().optional() }), async (p, signal) => {
    const where = await at(p.path ?? ".");
    if (path.isAbsolute(p.pattern) || p.pattern.split(/[\\/]/).includes("..")) throw new Error("the pattern must stay inside the folder");
    const r = await t.natives.glob({ pattern: p.pattern, path: where, followLinks: false, hidden: true, maxResults: 500, timeoutMs: 20_000, signal });
    return text(clip(r.matches.map((m: any) => show(path.resolve(where, m.path))).join("\n")) || "nothing found");
  });
  if (t.plan) return;
  tool("write", "write", "Write a whole file; folders are made when needed.", z.object({ path: z.string(), content: z.string() }), async (p) => {
    const file = await at(p.path);
    await save(file, p.content);
    return text(`wrote ${show(file)} (${p.content.length} characters)`);
  });
  tool("edit", "write", "Replace a piece of a file. old_string must be there exactly once, unless replace_all is true.", z.object({ path: z.string(), old_string: z.string(), new_string: z.string(), replace_all: z.boolean().optional() }), async (p) => {
    const file = await at(p.path);
    const was = (await bytesOf(file, 20_000_000)).toString("utf8");
    const n = p.old_string ? was.split(p.old_string).length - 1 : 0;
    if (n === 0) throw new Error("old_string is not in the file");
    if (n > 1 && !p.replace_all) throw new Error(`old_string is there ${n} times: give more of the lines around it, or set replace_all`);
    await save(file, was.split(p.old_string).join(p.new_string));
    return text(`changed ${show(file)} (${n} ${n === 1 ? "place" : "places"})`);
  });
}

/** Why the model's service refused. omp says it as `400 {the whole JSON}` and, on a line below, names a file in ~/.omp/logs
 *  where it kept the request: the talk, and the server's own path. The file is `dump`, for the host to take away. What stays
 *  is the status and what the service said, as `400 {"message":…}`: the server words it, the same for every engine. */
export function refusal(message: string): { text: string; dump?: string } {
  const lines = message.split("\n"), dump = lines.find((l) => l.startsWith("raw-http-request="))?.slice("raw-http-request=".length).trim();
  const text = lines.filter((l) => !l.startsWith("raw-http-request")).join("\n").trim();
  const [, status, body] = /^(\d{3})\s+(\{.*\})$/s.exec(text) ?? [];
  let said: unknown;
  try {
    const v = body && JSON.parse(body);
    said = v?.error?.message ?? v?.message ?? v?.msg;
  } catch {}
  return { text: typeof said === "string" && said.trim() ? `${status} ${JSON.stringify({ message: said.trim() })}` : text, ...(dump ? { dump } : {}) };
}

// One of the two servers on a home of its own: started, looked at from outside (/proc), stopped.
import { closeSync, openSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const ROOT = join(import.meta.dir, "../..");
export type Kind = "bun" | "rust";
export type Server = { base: string; pid: number; home: string; log: string; startMs: number; stop: () => Promise<void>; alive: () => boolean };

const has = (p: string) => Bun.which(p) !== null;
const cores = navigator.hardwareConcurrency;
/** the server gets 4 cores and whoever asks gets others: neither takes the other's time */
export const pinned = (who: "server" | "client") => (cores >= 8 && has("taskset") ? ["taskset", "-c", who === "server" ? "0-3" : "4-7"] : []);

export async function start(kind: Kind, binary: string, w: { home: string; bin: string }, name: string): Promise<Server> {
  // a free one: asked for, and given back
  const free = Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data() {} } }), port = free.port;
  free.stop(true);
  const config = join(w.home, ".config/purrbot");
  const env = {
    HOME: w.home, LANG: "C.UTF-8", TZ: "UTC", USER: "bench",
    PATH: `${w.bin}:${join(process.execPath, "..")}:/usr/bin:/bin`,
    PURRBOT_PORT: String(port), PURRBOT_DATA_DIR: config, PURRBOT_HOME: join(w.home, ".purrbot"), PURRBOT_UPLOADS: join(w.home, ".cache/uploads"),
    PURRBOT_MACHINE: "bench", PURRBOT_PEERS: "", PURRBOT_KEEPER: "0",
    // an agent that waits for its next turn goes after 5 minutes; the bench presses an hour into one
    PURRBOT_WARM_MS: "5000",
    // the Bun server's thClaws is a plugin; ours is inside, and a scripted engine stands in for its model
    PURRBOT_PLUGIN_DIRS: join(ROOT, "plugins"),
    THCLAWS_BIN: join(w.bin, "thclaws"), PURRBOT_CLAUDE: join(w.bin, "claude"), ZAI_API_KEY: "made-up-for-the-bench",
    PURRCLAWS_FAKE_ENGINE: "1", PURRCLAWS_ROOT: ROOT, PURRCLAWS_DIST: join(ROOT, "dist"), PURRCLAWS_GLM_KEY_FILE: join(w.home, "glm.key"),
  };
  await Bun.write(env.PURRCLAWS_GLM_KEY_FILE, "made-up-for-the-bench");
  // as the image starts the Rust server (Dockerfile)
  if (kind === "rust") Object.assign(env, { MALLOC_ARENA_MAX: "8" });
  const log = join(w.home, "..", `${name}.log`), fd = openSync(log, "w");
  const argv = kind === "bun" ? [process.execPath, join(ROOT, "server.ts")] : [binary];
  const t = performance.now();
  const p = Bun.spawn([...pinned("server"), ...argv], { cwd: ROOT, env, stdin: "ignore", stdout: fd, stderr: fd });
  closeSync(fd);
  const base = `http://127.0.0.1:${port}`;
  for (;;) {
    const ok = await fetch(`${base}/api/working`).then((r) => r.ok, () => false);
    if (ok) break;
    if (p.exitCode !== null || performance.now() - t > 60_000) throw new Error(`${kind} did not start:\n${readFileSync(log, "utf8").slice(-2000)}`);
    await Bun.sleep(2);
  }
  const startMs = performance.now() - t;
  return {
    base, pid: p.pid, home: w.home, log, startMs, alive: () => p.exitCode === null && p.signalCode === null,
    stop: async () => {
      p.kill("SIGTERM");
      const hard = setTimeout(() => p.kill("SIGKILL"), 12_000);
      await p.exited;
      clearTimeout(hard);
    },
  };
}

function family(pid: number): number[] {
  const parent = new Map<number, number>();
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d)) continue;
    try {
      parent.set(Number(d), Number(readFileSync(`/proc/${d}/stat`, "utf8").split(") ")[1]!.split(" ")[1]));
    } catch {}
  }
  const all = [pid];
  for (let i = 0; i < all.length; i++) for (const [p, of] of parent) if (of === all[i]) all.push(p);
  return all;
}
const pss = (pid: number) => {
  try {
    const m = /^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8"));
    return m ? Number(m[1]) / 1024 : 0;
  } catch (e) {
    // one that ended counts nothing. One that may not be looked into would count nothing too, and that is no number:
    // the Rust server shuts its /proc to everybody but root
    const why = (e as NodeJS.ErrnoException).code;
    if (why === "EACCES" || why === "EPERM") throw new Error(`the memory of process ${pid} is closed: run the bench as root (in a container also with --cap-add SYS_PTRACE)`);
    return 0;
  }
};
/** MB of the server alone, and with every program it runs (a page two of them share counts half for each) */
export function memory(s: Server): { own: number; all: number; programs: number; threads: number; files: number } {
  const all = family(s.pid);
  const count = (d: string) => {
    try {
      return readdirSync(`/proc/${s.pid}/${d}`).length;
    } catch {
      return 0;
    }
  };
  return { own: pss(s.pid), all: all.reduce((n, p) => n + pss(p), 0), programs: all.length - 1, threads: count("task"), files: count("fd") };
}
/** seconds of processor time so far, its programs included */
export function cpu(s: Server): number {
  return family(s.pid).reduce((n, p) => {
    try {
      const f = readFileSync(`/proc/${p}/stat`, "utf8").split(") ")[1]!.split(" ");
      return n + (Number(f[11]) + Number(f[12]) + Number(f[13]) + Number(f[14])) / 100;
    } catch {
      return n;
    }
  }, 0);
}

/** reads an answer to its end and keeps none of it: the asking side has the same 3 GB as the server */
export async function drain(r: Response): Promise<number> {
  let n = 0;
  for await (const c of (r.body ?? []) as AsyncIterable<Uint8Array>) n += c.byteLength;
  return n;
}

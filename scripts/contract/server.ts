// One server on a home of its own: started with an environment that holds nothing of this machine, waited for, stopped.
import { closeSync, existsSync, openSync, readdirSync, readFileSync } from "node:fs";
import { createServer } from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { ompBase } from "./engines";
import { startModel } from "./model";
import { ROOT } from "./paths";
import { newWorld, removeWorld, type World } from "./seed";

/** where a server is and what it lives in. `model`: the scripted model it asks, host and port */
export type Place = { base: string; port: number; home: string; dir: string; model?: string };
export type Running = Place & { pid: number; log: () => string; stop: () => Promise<void>; /** how it ended, if it did so by itself */ ended: () => Promise<string | null> };
export type StartOptions = { name?: string; layer?: string; env?: Record<string, string>; port?: number; keep?: boolean };

/** the version the golden answers are recorded with (an engine's error words differ between versions) */
export const BUN = "1.4.5";
/** a bun of that version: this one, or the one installed beside it; else this one */
export function bunBinary(): string {
  if (Bun.version === BUN) return process.execPath;
  const share = join(homedir(), ".local", "share");
  const named = existsSync(share) ? readdirSync(share).filter((d) => d.endsWith(`bun-${BUN}`)).map((d) => join(share, d, "bin", "bun")) : [];
  return process.env.CONTRACT_BUN ?? named.find((p) => existsSync(p)) ?? process.execPath;
}
export const BUN_SERVER = "bun";

/** ms a server has to start (the tests of this tool wait less) */
const START = Number(process.env.CONTRACT_START_MS) || 30_000;
const NOWHERE = "http://127.0.0.1:9"; // the discard port: nobody listens
/** what every server gets, and nothing else: no HOME, PATH or key of whoever runs this */
export function environment(w: World, port: number, more: Record<string, string> = {}): Record<string, string> {
  const at = (...p: string[]) => join(w.home, ...p);
  return {
    PATH: join(w.dir, "bin"), HOME: w.home, LANG: "C.UTF-8", TZ: "Asia/Bangkok", USER: "demo",
    PURRBOT_PORT: String(port),
    PURRBOT_DATA_DIR: at(".config/purrbot"), PURRBOT_HOME: at(".purrbot"), PURRBOT_UPLOADS: at(".cache/purrbot/uploads"),
    PURRBOT_MACHINE: "testbox",
    PURRBOT_KEEPER: "0", // nobody looks after long runs every 30 s
    PURRBOT_SITES: "https://site.example",
    PURRBOT_PAIR_BASE: "https://testbox.example",
    PURRBOT_TAILNET_USERS: "owner@example.com",
    PURRBOT_PEERS: "",
    PURRBOT_PLUGIN_DIRS: `${join(w.dir, "library")}:${at(".config/purrbot/plugins")}`,
    PURRBOT_PLUGINS: "hello-maw,ghost", // the maw plugins it may call: one that is there, one that is not
    PURRBOT_CHARTER: at("Code/github.com/demo-org/demo-charter"),
    PASSWORD_STORE_DIR: at(".password-store"),
    GHQ_ROOT: at("Code"),
    PURRCLAWS_ROOT: ROOT,
    PURRCLAWS_DIST: join(w.dir, "page"), // a stand-in for the built page: what is in it is not the server's business
    // nothing outside answers, whatever a server tries: a model's API, Google, another machine
    HTTPS_PROXY: NOWHERE, HTTP_PROXY: NOWHERE, ALL_PROXY: NOWHERE, NO_PROXY: "127.0.0.1,localhost,::1",
    TS_SOCKET: at(".no-tailscale-here"), // nor does the tailscale of whoever runs this: a server may ask its socket
    PURRCLAWS_GLM_KEY_FILE: at(".config/purrclaws/glm.key"),
    THCLAWS_BIN: join(w.dir, "bin/thclaws"),
    FAKE_THCLAWS_LOG: join(w.dir, "thclaws.log"),
    FAKE_THCLAWS_PAUSE: "60",
    FAKE_THCLAWS_PLAIN: "1",
    ...more,
  };
}

let model: ReturnType<typeof startModel> | null = null;
/** the scripted model (model.ts), one for all servers of this run, for one that asks the model itself. The Bun server never
 *  does: its engines are the stand-ins on its PATH */
const scripted = (): Record<string, string> => ({ ZAI_BASE_URL: `${(model ??= startModel()).base}/api/coding/paas/v4` });

/** the servers of this run: whoever stops the run stops them too, and takes their homes away */
const alive = new Map<ReturnType<typeof Bun.spawn>, { world: World; keep?: boolean }>();
function stopAll() {
  for (const [proc, { world, keep }] of alive) {
    proc.kill("SIGKILL");
    if (!keep) removeWorld(world);
  }
  alive.clear();
}
process.on("exit", stopAll);
/** Ctrl-C, or a shell that has had enough */
export const stopOnSignals = () => {
  for (const [s, code] of [["SIGINT", 130], ["SIGTERM", 143], ["SIGHUP", 129]] as const) process.on(s, () => process.exit(code));
};

const freePort = () =>
  new Promise<number>((res, rej) => {
    const s = createServer();
    s.on("error", rej);
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address() as { port: number };
      s.close(() => res(port));
    });
  });

const get = async (url: string) => {
  try {
    const r = await fetch(url, { signal: AbortSignal.timeout(2000) });
    return { status: r.status, body: await r.json().catch(() => null) as unknown };
  } catch {
    return null;
  }
};

/** start `command` ("bun" alone = this repo's Bun server) on a fresh home and wait until it answers */
export async function start(command: string[], o: StartOptions = {}): Promise<Running> {
  for (let left = o.port ? 1 : 4; ; left--)
    try {
      return await tryStart(command, o);
    } catch (e) {
      // somebody else took the free port in between: another one
      if (left <= 1 || !/EADDRINUSE|address (already )?in use|port \d+ in use|another server/i.test((e as Error).message)) throw e;
    }
}
async function tryStart(command: string[], o: StartOptions): Promise<Running> {
  const bun = bunBinary();
  const ours = command.length === 1 && command[0] === BUN_SERVER;
  // a program named without its folder is one of whoever runs this: the server's own PATH holds only the home's tools
  const program = command[0].includes("/") ? command[0] : (Bun.which(command[0]) ?? command[0]);
  const argv = ours ? [bun, join(ROOT, "server.ts")] : [program, ...command.slice(1)];
  const world = await newWorld(o.name ?? "serve", bun, o.layer, !ours);
  const port = o.port ?? (await freePort());
  const logFile = join(world.dir, "server.log");
  const fd = openSync(logFile, "w");
  let proc: ReturnType<typeof Bun.spawn>;
  try {
    const env = ours ? o.env : { ...(o.env?.ZAI_BASE_URL ? {} : scripted()), ...o.env };
    if (env?.ZAI_BASE_URL && !ours) env.PURRCLAWS_OMP_BASE_URL ??= ompBase(env.ZAI_BASE_URL);
    proc = Bun.spawn(argv, { cwd: ours ? ROOT : process.cwd(), env: environment(world, port, env), stdin: "ignore", stdout: fd, stderr: fd });
  } catch (e) {
    removeWorld(world);
    throw new Error(`could not start ${argv[0]}: ${(e as Error).message}`);
  } finally {
    closeSync(fd);
  }
  alive.set(proc, { world, keep: o.keep });
  const log = () => readFileSync(logFile, "utf8");
  const stop = async () => {
    proc.kill("SIGTERM");
    const hard = setTimeout(() => proc.kill("SIGKILL"), 3000);
    await proc.exited;
    clearTimeout(hard);
    alive.delete(proc);
    if (!o.keep) removeWorld(world);
  };
  const ended = async () => {
    await Promise.race([proc.exited, Bun.sleep(500)]); // a connection breaks a moment before its process is gone
    return proc.signalCode ? `by ${proc.signalCode}` : proc.exitCode !== null ? `with exit code ${proc.exitCode}` : null;
  };
  const base = `http://127.0.0.1:${port}`;
  const until = Date.now() + START;
  // the page's own path: an /api call would already count in GET /api/debug/routes. A 503 says not yet, for a while
  const soon = Date.now() + 5000;
  for (let r = await get(`${base}/favicon.svg`); !r || (r.status === 503 && Date.now() < soon); r = await get(`${base}/favicon.svg`)) {
    const code = proc.exitCode;
    if (code !== null || Date.now() > until) {
      const said = log().trim().split("\n").slice(-15).join("\n"); // before stop(): the log goes with the home
      await stop();
      throw new Error(`${argv.join(" ")} ${code !== null ? `ended with ${code} before it answered` : `does not answer on ${base} after ${START / 1000} s (the port is in PURRBOT_PORT)`}${said ? `:\n${said}` : ""}`);
    }
    await Bun.sleep(8);
  }
  // it answers: but is it ours, and does it live in the home it was given? Nothing is asked of a server that does not
  const info = (await get(`${base}/api/info`))?.body as { configFile?: string } | null;
  const elsewhere = Boolean(info?.configFile && !info.configFile.startsWith(`${world.home}/`));
  // another server got the port first? Then ours is about to give up, and is started again on another one
  if (elsewhere) await Promise.race([proc.exited, Bun.sleep(2000)]);
  if (proc.exitCode !== null || elsewhere) {
    const mine = proc.exitCode === null;
    await stop();
    throw new Error(mine ? `${argv.join(" ")} does not live in the home it was given: its config is ${info?.configFile}, HOME was ${world.home}. Stopped before anything was written.` : `another server answers on ${base}`);
  }
  // its plugins start a moment later
  while (Date.now() < until) {
    const r = await get(`${base}/api/plugin-library`);
    const list = (r?.body as { plugins?: { on?: boolean; status?: { state?: string } }[] } | null)?.plugins;
    if (r?.status !== 200 || !list?.some((p) => p.on && p.status?.state === "starting")) break;
    await Bun.sleep(25);
  }
  return { base, port, home: world.home, dir: world.dir, ...(model && !ours ? { model: new URL(model.base).host } : {}), pid: proc.pid, log, stop, ended };
}

// `serve`: a server on a fresh home that stays up, and can be asked for a fresh home again. `check <its address>` asks for
// one before every group, so a check can run against the same address all day. The asking goes over a second port of this
// computer, written down in ~/.cache/purrclaws-contract/serve/<port>.json.
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { WORLDS } from "./paths";
import { isMade } from "./seed";
import { start, type Running, type StartOptions } from "./server";

const noteOf = (port: string | number) => join(WORLDS, "serve", `${port}.json`);
const lives = (pid: number) => {
  try {
    return process.kill(pid, 0);
  } catch {
    return false;
  }
};
type Place = Pick<Running, "base" | "port" | "home" | "dir">;

/** until a signal ends the program, and the server with it (stopOnSignals) */
export async function serve(command: string[], o: StartOptions): Promise<never> {
  let now = await start(command, o);
  const place = (): Place => ({ base: now.base, port: now.port, home: now.home, dir: now.dir });
  let asking = 0; // the process of the check that has this server
  const fresh = async (q: URLSearchParams) => {
    const pid = Number(q.get("pid"));
    // two checks would take the home away from under each other, and both would call it a difference
    if (asking && asking !== pid && lives(asking)) throw new Error(`another check (process ${asking}) is asking this server. Wait for it, or let yours start its own:\n  bun scripts/contract check ${command.join(" ")}`);
    asking = pid;
    await now.stop();
    now = await start(command, { ...o, port: now.port, name: q.get("name") ?? "serve", layer: q.get("layer") ?? undefined });
  };
  let last: Promise<unknown> = Promise.resolve(); // one after the other: between two homes there is no server to speak of
  const control = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    idleTimeout: 120,
    fetch(req) {
      const u = new URL(req.url);
      const wants = req.method === "POST" && u.pathname === "/fresh";
      const done = last.then(() => (wants ? fresh(u.searchParams) : undefined)).then(() => Response.json(place()), (e: Error) => Response.json({ error: e.message }, { status: 500 }));
      last = done;
      return done;
    },
  });
  const note = noteOf(now.port);
  mkdirSync(join(WORLDS, "serve"), { recursive: true });
  writeFileSync(note, JSON.stringify({ control: `http://127.0.0.1:${control.port}`, pid: process.pid, command }));
  process.on("exit", () => rmSync(note, { force: true }));
  console.log(now.base);
  console.error(`  home     ${now.home}\n  log      ${join(now.dir, "server.log")}\n  check    bun scripts/contract check ${now.base}\n  stop     Ctrl-C`);
  return new Promise<never>(() => {});
}

/** a server that runs already, by its address: with a fresh home for every group when `serve` runs it.
 *  The cases write, delete, import and reset. So a server whose home this tool did not make (somebody's own purrbot, say)
 *  is refused, whoever typed its address, and all it was ever asked is GET /api/info */
export async function byAddress(url: string): Promise<{ fresh: ((name: string, layer?: string) => Promise<Place>) | null; place: Place }> {
  const { origin: base, hostname, port: p } = new URL(url), port = Number(p || 80);
  if (/^(127\.0\.0\.1|localhost|\[::1\])$/.test(hostname) && existsSync(noteOf(port))) {
    const { control } = JSON.parse(readFileSync(noteOf(port), "utf8")) as { control: string };
    // the note of a serve that was killed may name a port that is somebody else's by now
    const place = await fetch(control, { signal: AbortSignal.timeout(30_000) }).then((r) => r.json() as Promise<Place>).catch(() => null);
    if (place?.port === port && place.home && isMade(place.home)) {
      const fresh = async (name: string, layer?: string) => {
        const r = await fetch(`${control}/fresh?${new URLSearchParams({ name, pid: String(process.pid), ...(layer ? { layer } : {}) })}`, { method: "POST", signal: AbortSignal.timeout(60_000) });
        const got = (await r.json()) as Place & { error?: string };
        if (got.error) throw new Error(got.error);
        return got;
      };
      return { fresh, place };
    }
  }
  const instead = "Let this tool start it, on a made-up home:\n  bun scripts/contract check ./target/debug/purrclaws";
  // started by hand on a home this tool left there (--keep): it says itself where its home is
  const said = await fetch(`${base}/api/info`, { signal: AbortSignal.timeout(5000) }).catch((e) => { throw new Error(`nothing answers at ${base}: ${(e as Error).message}. ${instead}`); });
  const info = (await said.json().catch(() => null)) as { configFile?: unknown } | null;
  const home = /^(.*)\/\.config\/purrbot\/config\.json$/.exec(String(info?.configFile ?? ""))?.[1];
  if (!home) throw new Error(`${base} does not say where its home is (GET /api/info, configFile), so nothing was asked of it. ${instead}`);
  if (!isMade(home)) throw new Error(`${base} lives in ${home}, which this tool did not make. The questions write, delete and reset, so nothing was asked of it. ${instead}`);
  return { fresh: null, place: { base, port, home, dir: dirname(home) } };
}

// `serve`: a server on a fresh home that stays up, and can be asked for a fresh home again. `check <its address>` asks for
// one before every group, so a check can run against the same address all day. The asking goes over a second port of this
// computer, written down in ~/.cache/purrclaws-contract/serve/<port>.json.
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { WORLDS } from "./paths";
import { isMade } from "./seed";
import { start, type Running, type StartOptions } from "./server";

const noteOf = (port: string | number) => join(WORLDS, "serve", `${port}.json`);
type Place = Pick<Running, "base" | "port" | "home" | "dir">;

export async function serve(command: string[], o: StartOptions): Promise<void> {
  let now = await start(command, o);
  const place = (): Place => ({ base: now.base, port: now.port, home: now.home, dir: now.dir });
  const control = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    idleTimeout: 120,
    async fetch(req) {
      const u = new URL(req.url);
      if (req.method !== "POST" || u.pathname !== "/fresh") return Response.json(place());
      await now.stop();
      try {
        now = await start(command, { ...o, port: now.port, name: u.searchParams.get("name") ?? "serve", layer: u.searchParams.get("layer") ?? undefined });
        return Response.json(place());
      } catch (e) {
        return Response.json({ error: (e as Error).message }, { status: 500 });
      }
    },
  });
  mkdirSync(join(WORLDS, "serve"), { recursive: true });
  writeFileSync(noteOf(now.port), JSON.stringify({ control: `http://127.0.0.1:${control.port}`, pid: process.pid, command }));
  console.log(now.base);
  console.error(`  home     ${now.home}\n  log      ${join(now.dir, "server.log")}\n  check    bun scripts/contract check ${now.base}\n  stop     Ctrl-C`);
  await new Promise<void>((done) => {
    for (const s of ["SIGINT", "SIGTERM", "SIGHUP"] as const) process.on(s, () => done());
  });
  rmSync(noteOf(now.port), { force: true });
  await now.stop();
}

/** a server that runs already, by its address: with a fresh home for every group when `serve` runs it.
 *  The cases write, delete, import and reset. So a server whose home this tool did not make (somebody's own purrbot, say)
 *  is refused, whoever typed its address, and all it was ever asked is GET /api/info */
export async function byAddress(url: string): Promise<{ fresh: ((name: string, layer?: string) => Promise<Place>) | null; place: Place }> {
  const { origin: base, hostname, port: p } = new URL(url), port = Number(p || 80);
  if (/^(127\.0\.0\.1|localhost|\[::1\])$/.test(hostname) && existsSync(noteOf(port))) {
    const { control } = JSON.parse(readFileSync(noteOf(port), "utf8")) as { control: string };
    // the note of a serve that was killed may name a port that is somebody else's by now
    const place = await fetch(control, { signal: AbortSignal.timeout(5000) }).then((r) => r.json() as Promise<Place>).catch(() => null);
    if (place?.port === port && place.home && isMade(place.home)) {
      const fresh = async (name: string, layer?: string) => {
        const r = await fetch(`${control}/fresh?${new URLSearchParams({ name, ...(layer ? { layer } : {}) })}`, { method: "POST", signal: AbortSignal.timeout(60_000) });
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

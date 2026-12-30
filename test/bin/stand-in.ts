// A stand-in for the server, for the command line's tests: it answers what a test needs, keeps made-up sessions in memory
// and writes down what it was asked. The real command line runs against it as a child, with a HOME, a config and folders
// of its own, so nothing of this machine is read or written. test/bin/real.test.ts asks the real server.
import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { TailMessage } from "../../sdk";

export const ROOT = join(import.meta.dir, "..", "..");
export const CLI = join(ROOT, "bin", "purrbot.ts");

/** a temp folder by its real path (on macOS the temp folder is behind a link) */
export const tempDir = (name: string) => realpathSync(mkdtempSync(join(tmpdir(), `purr-${name}-`)));

let n = 0;
const message = (role: string, blocks: TailMessage["blocks"], more: Partial<TailMessage> = {}): TailMessage => ({ role, uuid: `m${++n}`, at: Date.now(), blocks, ...more });
export const user = (text: string, more?: Partial<TailMessage>) => message("user", [{ type: "text", text }], more);
export const said = (text: string, more?: Partial<TailMessage>) => message("assistant", [{ type: "text", text }], more);
export const used = (name: string, input: unknown, more?: Partial<TailMessage>) => message("assistant", [{ type: "tool_use", id: `t${++n}`, name, input }], more);

/** one session the stand-in knows. modified: ms since epoch */
export type Talk = { cwd: string; engine?: string; modified?: number; messages?: TailMessage[] };
export const fileOf = (id: string) => `/srv/purrbot/projects/x/${id}.jsonl`;

export type Seen = { method: string; path: string; body: any };
export type StandIn = {
  talks?: Record<string, Talk>;
  /** more routes, before the ones below; undefined: not mine */
  on?: (path: string, req: { method: string; url: URL; body: any }) => unknown;
  /** the events of POST /api/turn */
  turn?: (body: any) => object[];
};

/** Start it. seen: every request but GET /api/info */
export function standIn(s: StandIn) {
  const seen: Seen[] = [];
  const talks = () => Object.entries(s.talks ?? {}).map(([sessionId, t]) => ({ sessionId, cwd: t.cwd, engine: t.engine ?? "thclaws", summary: "", lastModified: t.modified ?? 1 }));
  const server = Bun.serve({
    hostname: "localhost", // loopback only, a free port
    port: 0,
    async fetch(req) {
      const url = new URL(req.url);
      const path = url.pathname;
      const text = await req.text();
      const body = text ? JSON.parse(text) : undefined;
      seen.push({ method: req.method, path: path + url.search, body });
      const own = s.on?.(path, { method: req.method, url, body });
      if (own instanceof Response) return own;
      if (own !== undefined) return Response.json(own);
      const id = path.match(/^\/api\/sessions\/([^/]+)\/(tail|meta)$/);
      if (id) {
        const t = s.talks?.[id[1]];
        if (!t) return Response.json({ error: "no such session" }, { status: 404 });
        if (id[2] === "meta") return Response.json({ cwd: t.cwd, title: "" });
        const last = Number(url.searchParams.get("last") ?? 25);
        return Response.json({ session: id[1], engine: t.engine ?? "thclaws", cwd: t.cwd, title: "", file: fileOf(id[1]), bytes: 1200, modified: t.modified ?? 1, messages: last ? (t.messages ?? []).slice(-last) : [] });
      }
      if (path === "/api/sessions") {
        const dir = url.searchParams.get("dir");
        return Response.json(talks().filter((x) => !dir || x.cwd === dir || x.cwd === realpathSync(dir)).sort((a, b) => b.lastModified - a.lastModified));
      }
      if (path === "/api/herdr" || path === "/api/working" || path === "/api/proof" || path === "/api/workspaces") return Response.json([]);
      if (path === "/api/turn" && s.turn) return new Response(s.turn(body).map((e) => JSON.stringify(e) + "\n").join(""), { headers: { "content-type": "application/x-ndjson" } });
      return Response.json({ error: `the stand-in has no ${req.method} ${path}` }, { status: 404 });
    },
  });
  return { url: server.url.origin, seen, stop: () => server.stop(true) };
}

export type Run = { code: number; out: string; err: string };
/** the command line as a child process. config: its cli.json before it starts */
export async function cli(args: string[], o: { url: string; home: string; cwd?: string; config?: object; env?: Record<string, string | undefined>; stdin?: string }): Promise<Run> {
  mkdirSync(o.home, { recursive: true });
  const file = join(o.home, "cli.json");
  if (o.config) writeFileSync(file, JSON.stringify(o.config));
  const env: Record<string, string | undefined> = { ...process.env, HOME: o.home, PURRBOT_URL: o.url, PURRBOT_DATA_DIR: join(o.home, "data"), PURRBOT_CLI_CONFIG: file, NO_COLOR: "1", COLUMNS: "200", TZ: "UTC", ...o.env };
  // the child is no herdr pane, no turn and nobody's with a token, whoever runs the tests
  for (const k of Object.keys(env)) if (/^(HERDR_|PURRBOT_(TOKEN|TURN|SESSION|BOT_NAME|CLI_NAME)$)/.test(k) && !(k in (o.env ?? {}))) delete env[k];
  const p = Bun.spawn([process.execPath, CLI, ...args], { cwd: o.cwd ?? ROOT, env, stdin: o.stdin === undefined ? "ignore" : new Blob([o.stdin]), stdout: "pipe", stderr: "pipe" });
  const kill = setTimeout(() => p.kill(), 50_000);
  const [code, out, err] = await Promise.all([p.exited, new Response(p.stdout).text(), new Response(p.stderr).text()]);
  clearTimeout(kill);
  return { code, out, err };
}

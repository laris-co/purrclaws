// The routes: test/contract/routes.json holds method, path, role and the TypeScript file of each. A check needs only
// that file (it outlives the Bun backend); `fromServer` makes it again out of server/ when the answers are recorded.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { ROOT, ROUTES } from "./paths";

export type Route = { route: string; role: "public" | "user" | "admin"; why: string; file: string };

let list: Route[] | null = null;
export const routes = (): Route[] => (list ??= existsSync(ROUTES) ? (JSON.parse(readFileSync(ROUTES, "utf8")) as Route[]) : []);

type Pattern = { route: string; method: string; parts: string[]; weight: number };
let patterns: Pattern[] | null = null;
/** the route a request goes to: a named part before :param before *, as the router decides */
export function routeOf(method: string, path: string): string {
  patterns ??= routes()
    .map(({ route }) => {
      const [m, p] = route.split(" ");
      const parts = p.split("/").slice(1);
      return { route, method: m, parts, weight: parts.reduce((w, x) => w * 3 + (x === "*" ? 0 : x.startsWith(":") ? 1 : 2), 0) };
    })
    .sort((a, b) => b.parts.length - a.parts.length || b.weight - a.weight);
  const m = method === "HEAD" ? "GET" : method;
  const at = path.split("?")[0].split("/").slice(1);
  const fits = (p: Pattern) =>
    (p.method === m || p.method === "*") &&
    (p.parts.at(-1) === "*" ? at.length >= p.parts.length : at.length === p.parts.length) &&
    p.parts.every((x, i) => x === "*" || (x.startsWith(":") ? Boolean(at[i]) : x === at[i]));
  return patterns.find(fits)?.route ?? `${method} ${path.split("?")[0]}`;
}

/** every route of the running Bun server (GET /api/roles) with the file that defines it (the route plugins, asked) */
export async function fromServer(base: string): Promise<Route[]> {
  const files = new Map<string, string>();
  const dir = join(ROOT, "server", "routes");
  // a stand-in for the server object: the plugins only keep it, their handlers never run here
  const purr = new Proxy({}, { get: (_t, k) => (k === "port" ? 4747 : () => null) });
  for (const f of readdirSync(dir).filter((x) => x.endsWith(".ts")))
    for (const made of Object.values((await import(join(dir, f))) as Record<string, unknown>)) {
      const plugin = typeof made === "function" && /Routes$/.test((made as { name?: string }).name ?? "") ? made(f === "static.ts" ? "/nowhere" : purr) : made;
      const own = (plugin as { routes?: { method: string; path: string }[] } | null)?.routes;
      if (Array.isArray(own)) for (const r of own) if (r?.method && r.path) files.set(`${r.method} ${r.path}`, `server/routes/${f}`);
    }
  const { routes: rows } = (await (await fetch(`${base}/api/roles`)).json()) as { routes: { route: string; role: Route["role"]; why: string }[] };
  return rows.map(({ route, role, why }) => ({ route, role, why, file: files.get(route) ?? (route.includes("/openapi") ? "server/http/openapi.ts" : "server/app.ts") }));
}

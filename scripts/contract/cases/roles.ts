import { routes } from "../routes";
import { Group, type Row } from "../runner";
import { byId, GONE, LOGIN, LONG, MAIS } from "./seed";

// one request per route of the table: its :parts filled in, nothing in it that would do something where it is let in
const PARTS: Record<string, string> = { ":ws": "demo-team", ":bot": "alpha-oracle", ":what": "live", ":act": "sleep", ":machine": "local", ":pane": "w1:p1", ":name": "ghost", ":action": "greet" };
const IDS: [RegExp, string][] = [[/\/sessions\//, LOGIN], [/\/rooms\//, "0a0b0c01"], [/\/tasks\//, "0d0e0f01"], [/\/users\//, "u_mai000000002"], [/\/tokens\//, "t_ada00001"], [/\/plugin-library\//, "hello"], [/\/engines\//, "thclaws"], [/\/orchestra\//, "abc123"], [/./, GONE]];
// routes that look at the request before they look at who asks get one that fits
const TEAM = { ws: "demo-team", bot: "alpha-oracle" };
const FITS: Record<string, { body?: unknown; query?: Record<string, string> }> = {
  "GET /api/bot-memory": { query: TEAM }, "DELETE /api/bot-memory": { query: TEAM }, "GET /api/orchestra/tree": { query: TEAM },
  "POST /api/bots/identities": { body: [] }, "POST /api/workspaces/import": { body: { path: "/nothing" } }, "POST /api/workspaces/:ws/add": { body: { cwd: "/nothing" } },
  "POST /api/orchestra/send": { body: { ...TEAM, text: "x" } }, "POST /api/orchestra/sync": { body: TEAM }, "POST /api/orchestra/reply": { body: { session: "x", text: "x" } }, "POST /api/orchestra/sync/:id/report": { body: { session: "x", text: "x" } },
  "POST /api/users/invite": { body: { login: "x" } }, "PUT /api/users/settings": { body: { userPermission: null } },
  "POST /api/me/password": { body: { password: "x" } }, "POST /api/me/tokens": { body: { name: "x" } }, "POST /api/me/passkeys/verify": { body: { credential: { id: "x", response: { clientDataJSON: "x" } } } },
  "POST /api/auth/login": { body: { login: "x", password: "x" } }, "POST /api/auth/invite": { body: { token: "x", password: "x" } }, "POST /api/auth/passkey/verify": { body: { id: "x", response: { clientDataJSON: "x" } } },
};
const request = (route: string): Row => {
  const [m, p] = route.split(" ");
  const path = p.split("/").map((x) => (x === ":id" ? IDS.find(([re]) => re.test(p))![1] : (PARTS[x] ?? x))).join("/").replace(/\*$/, "nothing-here");
  const method = m === "*" ? (path === "/mcp" || path.endsWith("/sleep") ? "POST" : "GET") : m;
  const { body, query } = FITS[route] ?? {};
  return [method, path, method === "GET" || method === "DELETE" ? undefined : (body ?? {}), query ? { query } : undefined];
};
const all = routes().filter((r) => r.route !== "* /*");
const of = (...roles: string[]) => all.filter((r) => roles.includes(r.role)).map((r) => request(r.route));
const few: Row[] = [["GET", "/api/me"], ["GET", "/api/config"], ["GET", "/api/sessions"], ["POST", "/api/rooms", {}], ["GET", "/api/nothing-here"], ["GET", "/openapi/json"]];
const s = (id: string, what = "") => `/api/sessions/${id}${what}`;

export const roles = new Group("roles", "Who may call which route", [6])
  .get("the-table", "/api/roles")
  .table("a-user-meets-admin-routes", of("admin"), { as: "mai", note: "every admin route refuses a person with role user, whatever is asked" })
  .table("not-signed-in", of("admin", "user"), { as: "nobody", note: "every route but the ones for signing in" })
  .table("another-sites-page", of("admin", "user", "public").filter(([, path]) => path.startsWith("/api/")), { as: "foreign", note: "a page of another site in this computer's browser drives nothing" })
  .table("a-wrong-token", few, { as: "wrong-token", note: "a client that sends a token meant to be someone: refused even from this computer" })
  .table("another-authorization", few, { as: "junk-auth" })
  .table("a-cookie-that-is-over", few, { as: "old-cookie" })
  .table("a-blocked-person", few, { as: "kit" })
  .table("waiting-for-approval", few, { as: "noi" })
  .table("through-a-tunnel", few, { as: "tunnel", note: "a Cloudflare tunnel passes any header on: a tailnet login in it counts for nothing" })
  .table("a-new-tailnet-login", [["GET", "/api/me"], ["GET", "/api/config"], ["GET", "/api/users", undefined, { as: "local", headers: {} }]], { headers: { "x-forwarded-for": "203.0.113.9", "tailscale-user-login": "new@example.com" }, note: "is written down as waiting" })
  .table("a-user-and-sessions-of-others", [
    ["GET", s(LOGIN)], ["GET", s(LOGIN, "/meta")], ["GET", s(LOGIN, "/writer")], ["GET", s(LOGIN, "/status")], ["GET", s(LOGIN, "/health")], ["POST", s(LOGIN, "/rename"), { title: "mine" }],
    ["GET", "/api/approvals", undefined, { query: { session: LOGIN } }], ["POST", `/api/approvals/${LONG}`, { allow: true }], ["POST", "/api/turn/stop", { sessionId: LOGIN }],
    ["POST", "/api/turn", { prompt: "hello", sessionId: LOGIN }], ["POST", "/api/turn", { prompt: "hello", cwd: "{home}" }], ["POST", "/api/turn", { prompt: "hello", workspace: "demo-team", bot: "nobody" }],
  ], { as: "mai" })
  .table("a-user-and-her-own", [
    ["GET", "/api/sessions"], ["GET", "/api/sessions", undefined, { query: { limit: 1 } }], ["GET", s(MAIS)], ["GET", s(MAIS, "/meta")], ["GET", s(MAIS, "/writer")], ["GET", s(MAIS, "/status")], ["GET", s(MAIS, "/health")],
    ["GET", "/api/timings"], ["GET", "/api/approvals"], ["GET", "/api/working"], ["GET", "/api/session-states"], ["POST", "/api/turn/stop", { turnId: "x" }],
    ["GET", "/api/workspaces", undefined, { pick: byId }], ["GET", "/api/workspaces/demo-team"],
  ], { as: "mai", note: "lists hold her own rows only; a team shows no soul, key or session" })
  .get("a-users-table", "/api/sessions/table", { as: "mai" });

// A real MCP client (the TypeScript SDK) against a running server: as an admin, as a person with role user, and with a
// token that was revoked. It makes the people and a team with one bot itself, as this computer.
//   BASE=http://127.0.0.1:4747 bun scripts/proof/mcp-client.ts        (PURRCLAWS_FAKE_ENGINE=1 on the server: no model)
// Every line that starts with a tick was checked; the first thing that is wrong ends the run with code 1.
import { mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const BASE = process.env.BASE ?? "http://127.0.0.1:4747";
const c = (n: number, s: string) => `\x1b[${n}m${s}\x1b[0m`;
let good = 0;
const must = (what: string, ok: boolean, seen: unknown) => {
  if (!ok) {
    console.log(`${c(31, "✗")} ${what}\n  ${JSON.stringify(seen)}`);
    process.exit(1);
  }
  good++;
  console.log(`${c(32, "✓")} ${what}`);
};
const api = async (method: string, path: string, body?: unknown, headers: Record<string, string> = {}) => {
  const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json", ...headers }, body: body === undefined ? undefined : JSON.stringify(body) });
  const t = await r.text();
  if (!r.ok) throw new Error(`${method} ${path}: ${r.status} ${t}`);
  return { body: JSON.parse(t || "null"), cookie: (r.headers.get("set-cookie") ?? "").split(";")[0] };
};

// a team with one bot, on the scripted engine
const folder = join(homedir(), "bots", "alpha");
mkdirSync(folder, { recursive: true });
await api("PUT", "/api/config", { engine: process.env.ENGINE ?? "fake" });
const teams = (await api("GET", "/api/workspaces")).body as { id: string }[];
if (!teams.some((w) => w.id === "demo-team")) {
  await api("POST", "/api/workspaces/new", { name: "Demo team" });
  await api("POST", "/api/workspaces/demo-team/add", { cwd: folder, name: "Alpha" });
}
const REMOTE = { "x-forwarded-for": "203.0.113.9" };
async function person(login: string, role: "user" | "admin") {
  const invite = (await api("POST", "/api/users/invite", { login, name: login[0].toUpperCase() + login.slice(1), role })).body.link as string;
  const { cookie } = await api("POST", "/api/auth/invite", { token: new URL(invite).searchParams.get("invite"), password: "correct horse battery" }, REMOTE);
  const me = { ...REMOTE, cookie };
  const token = async (name: string) => (await api("POST", "/api/me/tokens", { name }, me)).body as { token: string; meta: { id: string } };
  return { token, revoke: (id: string) => api("DELETE", `/api/me/tokens/${id}`, undefined, me) };
}
const requests: string[] = [];
async function connect(token: string) {
  const client = new Client({ name: "proof", version: "1.0" });
  const counted = (url: string | URL, init?: RequestInit) => (requests.push(init?.method ?? "GET"), fetch(url, init));
  await client.connect(new StreamableHTTPClientTransport(new URL(`${BASE}/mcp`), { requestInit: { headers: { authorization: `Bearer ${token}` } }, fetch: counted }));
  return client;
}
const call = async (client: Client, name: string, args: Record<string, unknown> = {}) => {
  const r = (await client.callTool({ name, arguments: args })) as { isError?: boolean; content: { text: string }[] };
  const text = r.content[0].text;
  console.log(`  ${c(36, name)} ${c(90, JSON.stringify(args))}\n    ${c(r.isError ? 33 : 37, text.replace(/\s+/g, " ").slice(0, 150))}`);
  return { error: Boolean(r.isError), text };
};

const [annSays, benSays] = [await person("ann", "admin"), await person("ben", "user")];
const [annToken, benToken] = [await annSays.token("mcp"), await benSays.token("mcp")];

console.log(c(1, "ben, role user"));
const ben = await connect(benToken.token);
must(`initialize: ${ben.getServerVersion()?.name} ${ben.getServerVersion()?.version}`, ben.getServerCapabilities()?.tools !== undefined, ben.getServerCapabilities());
const names = (await ben.listTools()).tools.map((t) => t.name);
must(`${names.length} tools, no admin tool among them`, names.length === 8 && !names.some((n) => n.startsWith("api_")), names);
const me = await call(ben, "whoami");
must("the tools act as ben", /"login": "ben"/.test(me.text) && /"role": "user"/.test(me.text), me);
const bots = await call(ben, "list_bots");
must("he sees the team's bot", bots.text.includes('"bot": "alpha"'), bots);
const said = await call(ben, "send_message", { text: "hello from an MCP client", workspace: "demo-team", bot: "alpha" });
const his = JSON.parse(said.text).session_id as string;
must("he talks to it, and hears its answer", !said.error && /hello from an MCP client/.test(JSON.parse(said.text).answer), said);
await Bun.sleep(1000); // the list hears of a new transcript from its watcher, a moment later
const chats = await call(ben, "list_chats");
must("the chat is his", chats.text.includes(his), chats);
const read = await call(ben, "read_chat", { session_id: his });
must("and he reads it", !read.error && read.text.includes("You said"), read);
must("an admin's tool is not there for him", (await call(ben, "api_get", { path: "/api/config" })).error, null);

console.log(c(1, "ann, role admin"));
const ann = await connect(annToken.token);
must("10 tools, with api_get and api_call", (await ann.listTools()).tools.length === 10, null);
const hers = await call(ann, "send_message", { text: "only for admins", workspace: "demo-team", bot: "alpha" });
const herChat = JSON.parse(hers.text).session_id as string;
const at = JSON.parse((await call(ann, "api_get", { path: `/api/sessions/${herChat}/meta` })).text) as { cwd?: string };
must("her talk with the bot runs in the bot's folder", at.cwd === folder, at);
const users = await call(ann, "api_get", { path: "/api/users" });
must("she reads any route", !users.error && users.text.includes('"login": "ben"') && !users.text.includes("argon2"), users);
const others = await call(ben, "read_chat", { session_id: herChat });
must("ben cannot read her chat", others.error && others.text.includes("403"), others);
const list = await call(ben, "list_chats");
must("nor see it in his list", !list.text.includes(herChat), list);

console.log(c(1, "ben again, his token revoked"));
await benSays.revoke(benToken.meta.id);
const gone = await ben.callTool({ name: "whoami", arguments: {} }).then(() => "it answered", (e: Error) => e.message);
must(`the open client is out at its next call: ${gone.slice(0, 120)}`, gone.includes("not valid"), gone);
const again = await connect(benToken.token).then(() => "it connected", (e: Error) => e.message);
must("and a new one does not get in", again.includes("not valid"), again);

const before = requests.length;
await Bun.sleep(3000);
must("an idle client asks nothing (the old server was asked once a second)", requests.length === before, requests);
console.log(c(1, `${good} checks, all good`));
process.exit(0);

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { Group, type Ctx, type Options } from "../runner";
import { ALPHA, NOTES } from "./seed";

type Plugin = { id: string; on: boolean; status: { state: string } };
/** the library once every plugin that is on has said how it is */
async function settled(x: Ctx): Promise<Plugin[]> {
  for (let i = 0; ; i++) {
    const { plugins } = (await x.get("/api/plugin-library")).json as { plugins: Plugin[] };
    if (i > 200 || !plugins.some((p) => p.on && p.status.state === "starting")) return plugins;
    await Bun.sleep(25);
  }
}
/** a plugin without the long texts of its plugin.json (the case on-and-ready has one with them) */
const short = ({ description, warning, fields, actions, ...p }: any) => ({ ...p, fields: fields.map((f: { key: string; type: string }) => `${f.key}: ${f.type}`), actions: actions.map((a: { id: string }) => a.id), "has a description": Boolean(description), "has a warning": Boolean(warning) });
const lib = (id: string, what = "") => `/api/plugin-library/${id}${what}`;
const one = (id: string) => async (x: Ctx) => x.marks.json((await settled(x)).find((p) => p.id === id));

export const plugins = new Group("plugins", "The plugin library, and maw plugins", [12])
  .get("library", "/api/plugin-library", { pick: (b) => ({ ...b, plugins: b.plugins.map(short) }), note: "purrbot's own, the home's, and one that is on but no longer there; one with a bad id is left out" })
  .put("on", lib("hello"), { on: true, settings: { greeting: "  Good evening ", secret: "providers/demo" } }, { pick: (p) => ({ id: p.id, on: p.on, settings: p.settings }) })
  .script("on-and-ready", ["GET /api/plugin-library"], one("hello"), "a pass field holds an entry's NAME; the plugin gets the value, no answer ever does")
  .post("action", lib("hello", "/action/greet"))
  .post("action-that-fails", lib("hello", "/action/break"))
  .post("action-unknown", lib("hello", "/action/dance"))
  .put("settings-only", lib("hello"), { settings: { greeting: "Hi", secret: "" } }, { pick: (p) => ({ on: p.on, settings: p.settings }), note: "they replace all settings; an empty one is dropped" })
  .script("restarted-with-them", ["GET /api/plugin-library"], one("hello"))
  .put("off", lib("hello"), { on: false }, { pick: (p) => ({ on: p.on, settings: p.settings, state: p.status.state }) })
  .post("action-while-off", lib("hello", "/action/greet"))
  .put("unknown-setting", lib("hello"), { settings: { colour: "blue" } })
  .put("a-secret-where-a-name-belongs", lib("hello"), { settings: { secret: "a key, with spaces" } }, { pick: (b) => String(b.error).replace(/ \(like [^)]*\)/, "") })
  .put("wrong-type", lib("hello"), { on: "yes" })
  .put("unknown", lib("nosuch"), { on: true })
  .put("gone-can-be-switched-off", lib("went-away"), { on: false })
  .post("action-of-an-unknown", lib("nosuch", "/action/greet"))
  .script("tailnet-sign-in-off", ["PUT /api/plugin-library/:id"], async (x) => {
    await x.put("/api/users/u_noi000000004", { status: "approved", role: "admin" });
    const out: Record<string, unknown> = { "by an admin who came in that way": x.brief(await x.put(lib("signin-tailnet"), { on: false }, { as: "noi" })) };
    await x.put(lib("signin-tailnet"), { on: false });
    out["when it is off, she is nobody"] = x.brief(await x.get("/api/me", { as: "noi" }));
    out["the owner still gets in"] = x.brief(await x.get("/api/me", { as: "owner" }));
    out["the ways in that are left"] = ((await x.get("/api/users/signin")).json as { ways: string[] }).ways;
    return out;
  })
  .script("engine-off", ["PUT /api/plugin-library/:id", "GET /api/engines", "POST /api/turn"], async (x) => {
    await x.put(lib("thclaws"), { on: false });
    const turn = { prompt: "hi", cwd: NOTES, engine: "thclaws" };
    const out = { engines: x.brief(await x.get("/api/engines")), "a turn on it": x.brief(await x.post("/api/turn", turn)), "a turn that names none": x.brief(await x.post("/api/turn", { ...turn, engine: undefined })), "its models": x.brief(await x.get("/api/engines/thclaws/models")) };
    await x.put(lib("thclaws"), { on: true, settings: { bin: "{home}/no-such-thclaws" } });
    await settled(x);
    return { ...out, "on, but its program is not there": x.brief(await x.get("/api/engines")), "a turn on it then": x.brief(await x.post("/api/turn", turn)) };
  }, "a folder set to an engine that is off never quietly answers on another one")
  // ── maw plugins: PURRBOT_PLUGINS names hello-maw and ghost ──
  .get("maw", "/api/plugins")
  .post("maw-run", "/api/plugins/hello-maw", { args: ["there", 2] })
  .post("maw-run-fails", "/api/plugins/hello-maw", { args: ["fail"] })
  .post("maw-not-there", "/api/plugins/ghost", {})
  .post("maw-not-allowed", "/api/plugins/other", {})
  .post("maw-bad-name", "/api/plugins/a%20b", {})
  .post("maw-wrong-type", "/api/plugins/hello-maw", { args: "x" });

const at = (cwd: string): Options => ({ query: { cwd } });
/** how much room the notes take, and in which order a folder lists them, is the disk's business */
const streamed = (r: any) => ({ ...r, events: r.events.map((e: { line?: string }) => (e.line ? { ...e, line: e.line.replace(/, [\d.]+ [KMG]B\)/, ", <size>)") } : e)).sort((a: { line?: string }, b: { line?: string }) => (/^scan: m/.test(a.line ?? "") && /^scan: m/.test(b.line ?? "") ? (a.line! < b.line! ? -1 : 1) : 0)) });
export const brain = new Group("brain", "A folder's memory: what is built, its map, one memory; maw is not here", [12])
  .get("status", "/api/brain", at(ALPHA))
  .get("status-none", "/api/brain", at(NOTES))
  .get("status-no-folder", "/api/brain", at("{home}/not-there"))
  .get("overview", "/api/brain/overview", at(ALPHA))
  .get("overview-none", "/api/brain/overview", at(NOTES))
  .get("graph", "/api/brain/graph", { ...at(ALPHA), note: "positions, neighbours with their cosine (16-bit floats), rooms" })
  .get("graph-none", "/api/brain/graph", at(NOTES))
  .table("node", [0, 4, 5, 11].map((i) => ["GET", "/api/brain/node", undefined, { query: { cwd: ALPHA, i } }]))
  .get("node-past-the-end", "/api/brain/node", { query: { cwd: ALPHA, i: 12 } })
  .get("node-far-past-the-end", "/api/brain/node", { query: { cwd: ALPHA, i: 99 } })
  .get("node-none-named", "/api/brain/node", at(ALPHA))
  .get("node-wrong-type", "/api/brain/node", { query: { cwd: ALPHA, i: "first" } })
  .put("recall-off", "/api/brain", { cwd: ALPHA, on: false })
  .put("recall-on", "/api/brain", { cwd: ALPHA, on: true })
  .put("recall-wrong-type", "/api/brain", { cwd: ALPHA, on: "yes" })
  .post("search-without-maw", "/api/brain/search", { cwd: ALPHA, q: "how do we roll back?" })
  .post("search-wrong-type", "/api/brain/search", { k: "many" })
  .post("build-no-folder", "/api/brain/build", { cwd: "{home}/not-there" })
  .post("build-without-maw", "/api/brain/build", { cwd: ALPHA, name: "alpha" })
  .script("build-streamed-without-maw", ["POST /api/brain/build"], async (x) => streamed(x.record(await x.post("/api/brain/build", { cwd: ALPHA, name: "alpha" }, { query: { stream: 1 } }))), "every line the build prints, then done or error")
  .post("build-broken-json", "/api/brain/build", undefined, { raw: "{" });

const rpc = (method: string, params: unknown = {}, id = 1) => ({ jsonrpc: "2.0", id, method, params });
const tool = (name: string, args: unknown = {}) => rpc("tools/call", { name, arguments: args });
const accept = { accept: "application/json, text/event-stream" };
const as = (who: "mai" | "ada" | "paired" | "local", o: Options = {}): Options => ({ as: who, headers: accept, ...o });
/** a tool answers with text that holds JSON: shown as the JSON it is */
const said = (b: any) => (b?.result?.content ? { isError: b.result.isError ?? false, says: b.result.content.map((c: { text: string }) => { try { return JSON.parse(c.text); } catch { return c.text; } }) } : b);
export const mcp = new Group("mcp", "purrbot as an MCP server: the same API, as the token's person", [12])
  .post("no-token", "/mcp", rpc("initialize"), as("local"))
  .post("initialize", "/mcp", rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "contract", version: "1" } }), as("mai", { mask: { "result.serverInfo.version": "the version" } }))
  .post("tools-of-a-user", "/mcp", rpc("tools/list"), as("mai", { pick: tools }))
  .post("tools-of-an-admin", "/mcp", rpc("tools/list"), as("ada", { pick: (b) => (tools(b) as { name: string }[]).map((t) => t.name) }))
  .post("whoami", "/mcp", tool("whoami"), as("mai", { pick: said }))
  .post("list-bots", "/mcp", tool("list_bots"), as("mai", { pick: (b) => (said(b).says?.[0] ?? []).sort((x: { workspace: string }, y: { workspace: string }) => (x.workspace < y.workspace ? -1 : x.workspace > y.workspace ? 1 : 0)) }))
  .post("list-chats", "/mcp", tool("list_chats", { limit: 5 }), as("mai", { pick: said }))
  .post("read-a-chat", "/mcp", tool("read_chat", { session_id: "a1000000-0000-4000-8000-000000000003" }), as("mai", { pick: said }))
  .post("read-a-chat-of-others", "/mcp", tool("read_chat", { session_id: "a1000000-0000-4000-8000-000000000001" }), as("mai", { pick: said }))
  .post("asks", "/mcp", tool("list_permission_asks"), as("mai", { pick: said }))
  .post("api-get", "/mcp", tool("api_get", { path: "/api/tasks/stats" }), as("ada", { pick: said }))
  .post("api-get-as-a-phone", "/mcp", tool("api_get", { path: "/api/pool" }), as("paired", { pick: said }))
  .post("api-call", "/mcp", tool("api_call", { method: "PUT", path: "/api/tasks/0d0e0f01", body: { title: "By MCP" } }), as("ada", { pick: said }))
  .post("unknown-tool", "/mcp", tool("api_get", { path: "/api/config" }), as("mai", { pick: (b) => ({ "it is an error": Boolean(b.error ?? b.result?.isError) }) }));
function tools(b: any): unknown {
  return b?.result?.tools?.map((t: any) => ({ name: t.name, description: t.description, takes: Object.keys(t.inputSchema?.properties ?? {}), needs: t.inputSchema?.required ?? [] })) ?? b;
}

const names = (rows: { route: string }[]) => rows.map((r) => r.route).filter((r) => r !== "GET /api/plugin-library").sort();
export const debug = new Group("debug", "What happens behind the page", [12])
  .get("a-request-first", "/api/sessions/a1000000-0000-4000-8000-000000000001/meta")
  .get("routes", "/api/debug/routes", { pick: (rows) => ({ routes: names(rows), "each has": Object.keys(rows[0] ?? {}).sort() }), note: "time per route since the start; ids are written :id" })
  .get("handlers", "/api/debug/handlers", { pick: (rows) => ({ routes: names(rows), "each has": Object.keys(rows[0] ?? {}).sort() }) })
  .post("client", "/api/debug/client", { kind: "fetch.failed", session: null, data: { url: "/api/x", status: 502 } })
  .post("client-empty", "/api/debug/client", undefined, { raw: "" })
  .post("client-wrong-type", "/api/debug/client", { kind: 1 })
  .script("stream", ["GET /api/debug"], async (x) => {
    const e = await x.stream("GET", "/api/debug");
    await x.post("/api/debug/client", { kind: "contract.probe!", data: { a: 1 } });
    const mine = await e.until((v) => v.data?.kind === "app.contract.probe");
    e.close();
    const { seq, t, ...rest } = mine!.data;
    return { status: e.response.status, headers: x.marks.headers(e.response.headers), "an event of the page": rest, "with its number and time": typeof seq === "number" && typeof t === "number" };
  });

const byName = (a: { id: string }, b: { id: string }) => (a.id < b.id ? -1 : 1);
export const data = new Group("data", "Your data: where it is, taking it out, bringing it back", [12])
  .get("map", "/api/data", { mask: { "[].bytes": "bytes" } })
  .get("export", "/api/data/export", { pick: (d) => ({ ...d, workspaces: d.workspaces.map((w: { id: string; bots: unknown[] }) => ({ id: w.id, bots: w.bots.length })).sort(byName), rooms: d.rooms.map((r: { id: string; messages: unknown[] }) => ({ id: r.id, messages: r.messages.length })), tasks: d.tasks.map((t: { id: string; status: string }) => ({ id: t.id, status: t.status })) }), note: "a download; conversations and keys are not in it" })
  .script("import", ["POST /api/data/import", "GET /api/data/export"], async (x) => {
    const all = (await x.get("/api/data/export")).json as any;
    const release = all.rooms.find((r: { id: string }) => r.id === "0a0b0c01");
    const more = {
      workspaces: [...all.workspaces, { ...all.workspaces[0], id: "from-elsewhere", name: "From elsewhere" }, { id: "../bad", bots: [] }, { id: "no-bots" }],
      rooms: [
        { ...release, messages: [...release.messages, { id: "00000009", at: Date.parse("2026-12-03T03:00:30Z"), from: "you", name: "you", text: "said on the other machine", on: "otherbox" }] },
        all.rooms.find((r: { id: string }) => r.id === "0a0b0c02"),
        { ...release, id: "0a0b0c09", busy: "alpha-oracle" }, null,
      ],
      tasks: [...all.tasks, { ...all.tasks[0], id: "0d0e0f09", status: "doing" }, { id: "0d0e0f0a" }],
    };
    return {
      "its own export again": x.brief(await x.post("/api/data/import", all)),
      "with more in it": x.brief(await x.post("/api/data/import", more)),
      "the room both have": x.brief(await x.get("/api/rooms/0a0b0c01")),
      "the new room": x.brief(await x.get("/api/rooms/0a0b0c09"), { pick: (r) => ({ sessions: r.sessions, seen: r.seen, busy: r.busy, messages: r.messages.length }) }),
      "a task that was running there": x.brief(await x.get("/api/tasks/0d0e0f09")),
      "the new team": x.brief(await x.get("/api/workspaces/from-elsewhere"), { pick: (w) => ({ id: w.id, name: w.name, bots: w.bots.length }) }),
    };
  }, "only what is missing is added; nothing here is overwritten")
  .script("a-team-file-that-is-broken", ["GET /api/workspaces", "GET /api/data/export"], async (x) => {
    writeFileSync(join(x.home, ".config/purrbot/workspaces/broken.json"), "{ not JSON\n");
    return { "the list leaves it out": x.brief(await x.get("/api/workspaces"), { pick: (l) => l.map((w: { id: string }) => w.id).sort() }), "the export": (await x.get("/api/data/export")).status };
  }, "one bad file must not take the rest with it")
  .post("import-nothing", "/api/data/import", {})
  .post("import-wrong-type", "/api/data/import", { rooms: "all" })
  .post("import-broken-json", "/api/data/import", undefined, { raw: "{" });

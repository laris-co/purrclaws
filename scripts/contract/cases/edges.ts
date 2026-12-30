// What the first round of cases left out, found by reading server/routes/*.ts branch by branch: limits of 0, names that are
// too long, a list as a person with role user sees it, an answer to nothing, what MCP says to a client that asks wrongly.
import { Group, type Ctx, type Options, type Row } from "../runner";
import { ALPHA, BETA, byId, CHARTER, DOWN, FIX, GONE, LOGIN, LONG, MAIS, MUTE, NOBODY, NOTES, OMP, THAI } from "./seed";

const s = (id: string, what = "") => `/api/sessions/${id}${what}`;
const w = (ws: string, what = "") => `/api/workspaces/${ws}${what}`;
const get = (path: string, query?: Options["query"], o: Omit<Options, "query"> = {}): Row => ["GET", path, undefined, { ...(query ? { query } : {}), ...o }];
const post = (path: string, body?: unknown, o?: Row[3]): Row => ["POST", path, body, o];
const put = (path: string, body?: unknown, o?: Row[3]): Row => ["PUT", path, body, o];
const ids = (rows: any) => (Array.isArray(rows) ? rows.map((r: { sessionId: string }) => r.sessionId) : rows);
const PNG = Uint8Array.from(Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64"));

const rpc = (method: string, params: unknown = {}, id: unknown = 1) => ({ jsonrpc: "2.0", ...(id === null ? {} : { id }), method, params });
const tool = (name: string, args: unknown = {}) => rpc("tools/call", { name, arguments: args });
const accept = { accept: "application/json, text/event-stream" };
/** how an MCP answer went, without the words of the library behind it */
const how = (b: any) => (b?.error ? { "an error, code": b.error.code } : b?.result?.content ? { isError: b.result.isError ?? false, says: b.result.content.map((c: { text: string }) => c.text) } : b);

export const edges = new Group("edges", "What the first cases left out: limits, long names, a person's own view, wrong MCP", [5, 58])
  // ── a person with role user: each list holds only what is theirs, cut after that and not before ──
  .table("mai-sees-her-own", [
    get("/api/sessions"), get("/api/sessions", { limit: 1 }), get("/api/sessions", { limit: 0 }), get("/api/sessions", { dir: ALPHA }), get("/api/sessions/table", undefined, { pick: (t) => ids(t.rows) }), get("/api/sessions/table", { limit: 1 }, { pick: (t) => ids(t.rows) }),
    get(s(MAIS)), get(s(MAIS, "/meta")), get(s(MAIS, "/writer")), get(s(MAIS, "/status")), get(s(MAIS, "/health"), undefined, { pick: (h) => ({ ...h, at: undefined }) }),
    get(s(LOGIN)), get(s(LOGIN, "/meta")), get(s(LOGIN, "/writer")), get(s(LOGIN, "/status")), get(s(LOGIN, "/health")), get(s(NOBODY)),
    get("/api/timings"), get("/api/timings", { limit: 1 }), get("/api/working"), get("/api/session-states"), get("/api/approvals"), get("/api/approvals", { session: LOGIN }),
    get("/api/workspaces", undefined, { pick: byId }), get(w("demo-team")), get(w("nobody")), get("/api/models", { cwd: ALPHA }, { pick: Array.isArray }),
    post(s(LOGIN, "/rename"), { title: "x" }), post("/api/turn/stop", { sessionId: LOGIN }), post("/api/turn/stop", { turnId: "nope" }),
    post("/api/turn", { prompt: "hi", sessionId: LOGIN }), post("/api/turn", { prompt: "hi" }), post("/api/turn", { prompt: "hi", cwd: ALPHA }), post("/api/turn", { prompt: "hi", workspace: "demo-team", bot: "nobody" }),
  ], { as: "mai" })
  // ── sessions ──
  .table("lists-and-limits", [
    get("/api/sessions", { limit: 0 }, { pick: ids }), get("/api/sessions", { dir: "" }, { pick: ids }), get("/api/sessions", { dir: `${ALPHA}/` }, { pick: ids }), get("/api/sessions", { dir: "{home}/not-there" }),
    get("/api/sessions/table", { limit: 0 }, { pick: (t) => ids(t.rows) }),
    get("/api/proof", { limit: 0 }), get("/api/timings", { limit: 0 }), get("/api/timings", { oracle: "nobody" }),
    get("/api/proof/started", { dir: "relative" }),
  ])
  .table("sessions", [
    post(s(LOGIN, "/rename"), {}), post(s(MAIS, "/rename"), { title: "Opening hours" }, { as: "mai" }), post(s(THAI, "/fork"), { title: "x".repeat(200) }, { pick: (b) => Object.keys(b ?? {}) }), post(s(GONE, "/fork"), {}, { pick: (b) => (b?.sessionId ? { ...b, sessionId: "<new>" } : b) }),
    post(s(MAIS, "/fork-herdr"), {}), post(s(GONE, "/fork-herdr"), {}), post(s(LOGIN, "/fork-herdr"), { target: "testbox:default" }), post(s(LOGIN, "/fork-herdr"), { hsession: "nosuch" }),
    post(s(MAIS, "/summon"), {}), post(s(GONE, "/summon"), {}), post(s(LOGIN, "/summon"), { quietMin: "soon" }), post(s(MAIS, "/keep"), { sleep: "longrun" }), post(s(GONE, "/keep"), { sleep: "longrun" }),
    post(s(LONG, "/keep"), undefined, { raw: "" }), post(s(LONG, "/keep"), undefined, { raw: "{" }), post(s(LONG, "/keep"), { sleep: "adhoc", cwd: null, quietMin: null }), post(s(NOBODY, "/keep"), { sleep: "short" }), get(s(NOBODY, "/keep")), post(s(NOBODY, "/keep"), { sleep: null }),
    post(s(THAI, "/file"), { workspace: "local" }), post(s(THAI, "/file"), {}), post(s(MAIS, "/file"), {}), post(s(LOGIN, "/file"), { workspace: "nobody" }),
    post(s(LOGIN, "/ask"), { cancel: true }), post(s(LOGIN, "/ask"), {}), post(s(LOGIN, "/send"), {}), post(s(NOBODY, "/open-herdr")), post(s(NOBODY, "/send"), { text: "hi" }),
    get(s(LOGIN.toUpperCase())), get(s("a1000000")), get(s(LOGIN, "/nothing")), get(s(LOGIN, "/health"), { lines: -1 }), get(s(LOGIN, "/health"), { lines: 1.5 }, { pick: (h) => h?.error ?? h?.level }),
  ])
  // ── files ──
  .table("files", [
    get("/api/file", { path: "{home}/Pictures" }), get("/api/file", { path: "Pictures/cat.png" }), get("/api/file", { path: "{home}/Code/../Pictures/cat.png" }),
    post("/api/github", { paths: ["~/Code/github.com/demo-org/alpha-oracle", "relative/path", "", `${ALPHA}/wt`, `${ALPHA}/ψ`] }), post("/api/github", { paths: [] }),
    post("/api/upload", undefined, { raw: "x", query: { name: "แมว น้อย.png", type: "image/png" } }), post("/api/upload", undefined, { raw: "x", query: { name: "../", type: "" } }), post("/api/upload", undefined, { raw: "x", query: { name: ".env" } }),
  ], { pick: (b) => (b?.path && b.mediaType !== undefined ? { ...b, path: String(b.path).replace(/^.*\/\w+-\w+-/, "<uploads>/<new>-") } : b) })
  // ── settings and this server ──
  .table("settings", [
    get("/api/engines/No%20Such/models"), put("/api/prefs", {}), put("/api/prefs", { nonsense: 1, pinnedSessions: ["x", "x"], hiddenSessions: [] }), put("/api/prefs", { model: { "thclaws:*": "zai/glm-5.4-air" }, engine: { [NOTES]: "" }, perm: { [NOTES]: "plan" }, auth: { [NOTES]: "provider:demo" }, args: { [NOTES]: "--x" } }),
    put("/api/config", {}), put("/api/config", { orphanSeconds: 5, defaultPermission: "sometimes", userPermission: "bypassPermissions", engine: "" }), put("/api/config", { orphanSeconds: 100000, defaultPermission: "plan", providers: [{ id: "a", name: " ", baseUrl: "https://a.example.com/", keyRef: "a/b" }, { id: "a", name: "Twice", baseUrl: "https://a.example.com", keyRef: "a/b" }] }), put("/api/config", { defaultPermission: "default", providers: null }),
    get("/api/where", { cwd: "" }), get("/api/where", { cwd: [`${FIX}/`, "/", "~"] }), get("/api/peer", { machine: "" }), post("/api/pool/release", { sessions: [] }), put("/api/users/settings", {}, { pick: (b) => ({ ...b, sandbox: undefined }) }),
  ])
  // ── teams ──
  .table("teams", [
    get(w("local")), ["DELETE", w("local")], ["DELETE", w("nobody")], post(w("new"), { name: "x".repeat(100) }, { pick: (b) => ({ ...b, id: b.id?.length, name: b.name?.length }) }), post(w("new"), { name: "Local" }), post(w("new"), {}),
    post(w("demo-team", "/add"), { cwd: NOTES, engine: "nosuch" }), post(w("demo-team", "/add"), { cwd: NOTES, engine: "omp", soul: "", title: "" }), post(w("demo-team", "/add"), { cwd: "~/Code/notes", name: "Notes again" }),
    put(w("demo-team", "/bots/alpha-oracle"), { engine: "nosuch" }), put(w("demo-team", "/bots/alpha-oracle"), { engine: "" }, { pick: (b) => b.engine ?? null }), put(w("demo-team", "/bots/alpha-oracle"), { aliases: Array.from({ length: 20 }, (_, i) => `a${i}`) }, { pick: (b) => b.aliases }), put(w("demo-team", "/bots/alpha-oracle"), { mainSession: "not-an-id" }, { pick: (b) => b.mainSession ?? null }), put(w("demo-team", "/bots/alpha-oracle"), {}, { pick: (b) => b.id }), put(w("demo-team", "/bots/beta-app"), { cwd: "relative" }, { pick: (b) => b.cwd ?? b.error }), put(w("demo-team", "/bots/beta-app"), { cwd: "{home}/not-there" }, { pick: (b) => b.cwd ?? b.error }), put(w("demo-team", "/bots/beta-app"), { cwd: `${BETA}/`, model: " zai/glm-5.4 ", title: "t".repeat(300), token: "no name!" }, { pick: (b) => ({ ...b, title: b.title?.length }) }),
    post(w("check"), { path: ALPHA }), post(w("check"), { path: CHARTER }, { pick: (b) => ({ ...b, lines: b.lines?.length }) }), post(w("check"), { path: `${DOWN}/nothing.yaml` }), post(w("check"), undefined, { raw: "{" }),
    post(w("import"), { path: `${ALPHA}/team.yaml`, workspace: "night-notes" }), post(w("import"), { path: `${ALPHA}/team.yaml`, workspace: "nobody" }), post(w("import"), { path: ALPHA }), post(w("import"), { type: "openbot", path: `${DOWN}/pictures.zip` }), post(w("import"), {}),
    post(w("demo-team", "/room-out"), {}), post(w("demo-team", "/bots/gamma-oracle/wake"), {}), post(w("nobody", "/bots/x/wake"), {}), post("/api/local/wake", {}), post("/api/local/status", { members: [{ name: "x" }] }), post("/api/local/sleep", { name: "Nobody", cwd: "{home}/not-there" }),
    post("/api/bots", { name: "Iota", id: "../up" }), post("/api/bots", { name: "Iota", id: "Iota Two" }), post("/api/bots", { name: "Iota", engine: "nosuch" }), post("/api/bots", { name: " " }), post("/api/bots", { name: "Lambda", workspace: "local", soul: "x".repeat(2500), team: "x" }, { pick: (b) => ({ ...b, bot: b.bot && { ...b.bot, soul: b.bot.soul?.length } }) }),
    post("/api/bots/identities", []), get("/api/bots/icon"), put("/api/bots/icon", undefined, { raw: PNG, headers: { "content-type": "image/png" } }), put("/api/bots/icon", undefined, { raw: new Uint8Array(4 * 1024 * 1024 + 1), headers: { "content-type": "image/png" }, query: { key: "x", scope: "local" } }), ["DELETE", "/api/bots/icon"],
    get("/api/teams", { path: "" }, { pick: (b) => b.teams?.length }), get("/api/teams", { path: NOTES }), get("/api/teams", { live: "" }, { pick: (b) => b.teams?.length }),
  ])
  // ── rooms and tasks ──
  .table("rooms-and-tasks", [
    post("/api/rooms", { workspace: "demo-team", members: [] }), post("/api/rooms", { workspace: "demo-team", members: ["alpha-oracle"], name: "n".repeat(200) }, { pick: (b) => b.name?.length }), put("/api/rooms/0a0b0c01", { members: ["beta-app", "beta-app", "nobody"], name: " Renamed " }, { pick: (b) => ({ name: b.name, members: b.members }) }), put("/api/rooms/0a0b0c01", {}, { pick: (b) => ({ name: b.name, members: b.members }) }),
    post("/api/tasks", { workspace: "demo-team", bot: "Beta", title: "Later", run: "", by: "b".repeat(80), detail: "  " }), post("/api/tasks", { workspace: "demo-team", bot: "beta-app", title: "Later", run: 0 }), post("/api/tasks", { workspace: "demo-team", bot: "beta-app", title: "Later", run: null }),
    put("/api/tasks/0d0e0f03", { title: "", detail: " trimmed? ", bot: "beta-app" }), put("/api/tasks/0d0e0f03", { bot: "Alpha" }), put("/api/tasks/0d0e0f03", { status: "todo" }), put("/api/tasks/0d0e0f03", {}),
  ])
  // ── memory, plugins, herdr, the hub ──
  .table("memory", [
    post("/api/brain/search", { cwd: NOTES, q: "x" }), post("/api/brain/search", { cwd: ALPHA, q: "" }), post("/api/brain/search", { cwd: ALPHA }), get("/api/brain/node", { cwd: ALPHA, i: -1 }), get("/api/brain/node", { cwd: ALPHA, i: 1.5 }), get("/api/brain/node", { cwd: NOTES, i: 0 }), put("/api/brain", { cwd: NOTES, on: true }), put("/api/brain", { cwd: ALPHA }), put("/api/brain", {}), get("/api/brain/overview", { cwd: "{home}/not-there" }), get("/api/brain/graph", { cwd: "{home}/not-there" }),
  ], { mask: { ms: "how long it took" } })
  .table("plugins-and-panes", [
    put("/api/plugin-library/hello", {}, { pick: (p) => ({ on: p.on, settings: p.settings }) }), put("/api/plugin-library/Hello", { on: true }), post("/api/plugin-library/hello/action/Greet"), put("/api/plugin-library/hello", { on: true, settings: { greeting: 5 } }), post("/api/plugins/hello-maw"), post("/api/plugins/hello-maw", undefined, { raw: "{" }),
    get("/api/machines/local/pane/w1:p1", { lines: 0 }), get("/api/machines/local/pane/w1:p1", { lines: -5 }), get("/api/machines/nosuch/pane/w1:p1"), post("/api/herdr/show", {}), post("/api/herdr/show", { hsession: "demo", workspace: "a-b" }), post("/api/herdr/move", {}), post("/api/herdr/move", { sessionIds: [], workspace: "local" }), get("/api/herdr/layout", { session: NOBODY }), get("/api/herdr/targets"), get("/api/agents", { minutes: 0, sdk: 0 }, { pick: (b) => Object.keys(b ?? {}).sort() }),
  ])
  .table("hub", [
    get("/api/orchestra/tree", { ws: "nobody", bot: "x" }), get("/api/orchestra/tree", { ws: "demo-team", bot: "gamma-oracle" }, { pick: (r) => ({ ...r, report: undefined }) }), get("/api/orchestra/tree", { ws: "demo-team", bot: "delta-oracle" }, { pick: (r) => ({ ...r, report: undefined }) }),
    post("/api/orchestra/send", { ws: "demo-team", bot: "alpha", text: "hi", to: "nonsense" }), post("/api/orchestra/send", { ws: "night-notes", bot: "notes", text: "hi", to: "all" }), post("/api/orchestra/send", { ws: "demo-team", bot: "alpha", text: "hi", to: NOBODY, replyTo: { session: "bad" } }), post("/api/orchestra/sync", { ws: "demo-team" }), post("/api/orchestra/reply", { session: NOBODY, text: "x" }), post("/api/debug/client", { kind: "", session: "x", data: null }),
  ])
  .script("a-sync-of-nobody", ["POST /api/orchestra/sync"], async (x) => x.brief(await x.post("/api/orchestra/sync", { ws: "night-notes", bot: "notes", minutes: null }), { pick: ({ id, deadline, ...r }) => ({ ...r, "an id": /^[a-z0-9]{6}$/.test(id), "a deadline": deadline > Date.now() }) }), "a bot without worktrees")
  .script("another-page-hears-only-its-session", ["GET /api/debug"], async (x) => {
    const e = await x.stream("GET", "/api/debug", undefined, { query: { session: LOGIN } });
    await x.post("/api/debug/client", { kind: "for.others", session: LONG });
    await x.post("/api/debug/client", { kind: "for.everybody" });
    await x.post("/api/debug/client", { kind: "for.it", session: LOGIN });
    await e.until((v) => v.data?.kind === "app.for.it");
    e.close();
    return [...new Set(e.events.map((v) => v.data?.kind as string).filter((k) => k?.startsWith("app.for")))];
  })
  // ── MCP, asked in ways a client may ask ──
  .table("mcp", [
    post("/mcp", rpc("ping")), post("/mcp", rpc("notifications/initialized", {}, null)), post("/mcp", [rpc("ping", {}, 1), rpc("ping", {}, "two")]), post("/mcp", rpc("no/such")), post("/mcp", tool("no_such_tool"), { pick: (b) => ({ "it is an error": Boolean(b.error ?? b.result?.isError) }) }), post("/mcp", { hello: 1 }), post("/mcp", undefined, { raw: "{", headers: { ...accept, "content-type": "application/json" } }),
    post("/mcp", rpc("ping"), { headers: { accept: "application/json" }, pick: how }), post("/mcp", undefined, { raw: JSON.stringify(rpc("ping")), headers: { ...accept, "content-type": "text/plain" }, pick: how }), ["DELETE", "/mcp"], ["PUT", "/mcp", {}],
    post("/mcp", tool("list_chats", { limit: 0 }), { pick: (b) => ({ "it is an error": Boolean(b.error ?? b.result?.isError) }) }), post("/mcp", tool("list_chats", { limit: "x" }), { pick: (b) => ({ "it is an error": Boolean(b.error ?? b.result?.isError) }) }), post("/mcp", tool("read_chat", { session_id: MAIS, last: 1 })), post("/mcp", tool("read_chat", { session_id: "bad" })), post("/mcp", tool("answer_permission", { id: NOBODY, allow: true })), post("/mcp", tool("stop_turn", { session_id: MAIS })), post("/mcp", tool("send_message", { text: "hi" })), post("/mcp", tool("send_message", { text: "hi", session_id: LOGIN })), post("/mcp", tool("send_message", { text: "" }), { pick: (b) => ({ "it is an error": Boolean(b.error ?? b.result?.isError) }) }),
    post("/mcp", tool("api_call", { method: "DELETE", path: "/api/rooms" }), { as: "ada", pick: how }), post("/mcp", tool("api_get", { path: "no-slash" }), { as: "ada", pick: (b) => ({ "it is an error": Boolean(b.error ?? b.result?.isError) }) }), post("/mcp", tool("api_get", { path: "/api/sessions/bad" }), { as: "ada", pick: how }),
  ], { as: "mai", headers: accept, pick: how })
  // ── people ──
  .table("people", [
    put("/api/users/u_ada000000001", { role: "user" }, { as: "ada" }), put("/api/users/u_ada000000001", { status: "blocked" }, { as: "ada" }), ["DELETE", "/api/users/u_ada000000001", undefined, { as: "ada" }], put("/api/users/u_mai000000002", {}), put("/api/users/u_mai000000002", { name: "" }), put("/api/users/u_mai000000002", { name: "n".repeat(100) }),
    post("/api/users/invite", { login: "x".repeat(100) }), post("/api/users/invite", { login: "someone@example.com" }, { pick: (b) => (b.user ? { login: b.user.login, name: b.user.name, role: b.user.role } : b) }), post("/api/me/tokens", { name: " " }, { as: "mai" }), ["DELETE", "/api/me/passkeys/nope", undefined, { as: "mai" }], ["DELETE", "/api/me/tokens/nope"],
  ]);

type Room = { busy: string | null; messages: { from: string; error?: boolean; text: string }[] };
/** the turns that go through a room, MCP and the hub to more than one */
export const chains = new Group("chains", "One word that starts several turns: a room's hand-over, MCP, a whole team", [5, 58])
  .script("a-room-hands-over", ["POST /api/rooms/:id/messages"], async (x) => {
    const { id } = x.must(await x.post("/api/rooms", { workspace: "demo-team", members: ["alpha-oracle", "beta-app"], name: "Two" })).json as { id: string };
    x.keep("two", id);
    x.must(await x.post("/api/rooms/{two}/messages", { text: "@Alpha what is new?" }));
    const r = await x.wait<Room>("/api/rooms/{two}", (v) => v.messages.length >= 3 && !v.busy);
    // the engine says back what it was sent, so it names the others too, and each name wakes somebody, until it is enough
    return { who: r.messages.map((m) => m.from), errors: r.messages.filter((m) => m.error).length };
  }, "an @name in an answer wakes that bot; a chain has an end")
  .script("two-messages-at-once", ["POST /api/rooms/:id/messages"], async (x) => {
    const { id } = x.must(await x.post("/api/rooms", { workspace: "night-notes", members: ["notes"], name: "Quick" })).json as { id: string };
    x.keep("quick-room", id);
    x.must(await x.post("/api/rooms/{quick-room}/messages", { text: "one" }));
    x.must(await x.post("/api/rooms/{quick-room}/messages", { text: "two" }));
    const r = await x.wait<Room>("/api/rooms/{quick-room}", (v) => !v.busy && v.messages.at(-1)?.from === "notes" && v.messages.some((m) => m.from === "notes" && m.text.includes("two")));
    return r.messages.map((m) => m.from);
  }, "said while the bot answers: it is asked again when it is done")
  .script("mcp-new-chat-and-on", ["POST /mcp"], async (x: Ctx) => {
    const ask = async (args: unknown) => {
      const a = await x.post("/mcp", tool("send_message", args), { as: "ada", headers: accept });
      return JSON.parse((a.json as any)?.result?.content?.[0]?.text ?? "null") as { session_id: string; answer: string };
    };
    const first = await ask({ text: "Hello from a client", workspace: "night-notes", bot: "notes" });
    x.keep("mcp-chat", first.session_id);
    return x.marks.json([first, await ask({ text: "And again", session_id: first.session_id })]);
  }, "send_message waits for the answer and says which chat it was")
  .script("mcp-waits-no-longer", ["POST /mcp"], async (x: Ctx) => {
    const a = await x.post("/mcp", tool("send_message", { text: "SLOW please", workspace: "night-notes", bot: "notes", wait_seconds: 5 }), { as: "ada", headers: accept });
    const r = JSON.parse((a.json as any)?.result?.content?.[0]?.text ?? "null") as { session_id: string; so_far?: string };
    x.keep("mcp-slow", r.session_id);
    const out = { ...r, so_far: /^\d+( \d+)+$/.test(r.so_far ?? "") ? "1 2 3 …" : r.so_far };
    const working = (await x.get("/api/working")).json;
    const stop = x.brief(await x.post("/mcp", tool("stop_turn", { session_id: r.session_id }), { as: "ada", headers: accept }), { pick: how });
    await x.wait<string[]>("/api/working", (v) => !v.length);
    return x.marks.json({ "after 5 s": out, "it still works": working, stop });
  }, "a slow turn goes on; stop_turn ends it")
  .script("cards-of-one-session", ["GET /api/approvals"], async (x) => {
    const t = await x.stream("POST", "/api/turn", { prompt: "write a.txt please", cwd: NOTES, engine: "omp", permissionMode: "default" });
    x.keep("asks-chat", (await t.need("init")).sessionId);
    x.keep("asks-card", (await t.need("approval")).id);
    const of = async (session: string) => ((await x.get("/api/approvals", { query: { session } })).json as { id: string }[]).map((c) => x.marks.text(c.id));
    const out = { "its own": await of("{asks-chat}"), "another's": await of(LOGIN), "what it is doing": x.brief(await x.get("/api/sessions/{asks-chat}/writer")) };
    await x.post("/api/approvals/{asks-card}", {});
    return { ...out, "an answer without allow is a no": (await t.rest()).filter((e) => (e as { type: string }).type === "approval_done") };
  })
  .script("a-members-model", ["POST /api/turn", "PUT /api/workspaces/:ws/bots/:bot"], async (x) => {
    x.must(await x.put("/api/workspaces/night-notes/bots/notes", { engine: "omp", model: "zai/glm-4.7" }));
    const on = async (o: object) => {
      const t = await x.stream("POST", "/api/turn", { prompt: "Which one are you?", workspace: "night-notes", bot: "notes", cwd: NOTES, ...o });
      const { engine, model } = await t.need("init");
      await t.rest();
      return { engine, model };
    };
    return { "on its own engine": await on({}), "on another one": await on({ engine: "thclaws" }), "and when the turn names one": await on({ engine: "thclaws", model: "zai/glm-4.6" }) };
  }, "a model belongs to an engine: a turn on another one does not get it")
  .script("a-line-to-all-worktrees", ["POST /api/orchestra/send"], async (x) => {
    const r = x.must(await x.post("/api/orchestra/send", { ws: "demo-team", bot: "alpha", to: "all", text: "What is left?" }));
    await x.wait<string[]>("/api/working", (v) => !v.length);
    const sent = (r.json as { sent: { cwd?: string }[] }).sent;
    return { status: r.status, sent: x.marks.json(sent.filter((v) => !v.cwd?.includes("/.purrbot-users/"))) };
  }, "every worktree is asked, main is not: each is told how to send its answer to main");

const events = async (x: Ctx, body: Record<string, unknown>, keep?: string) => {
  const t = await x.stream("POST", "/api/turn", { cwd: NOTES, ...body });
  if (keep) x.keep(keep, (await t.need("init")).sessionId);
  return t;
};
const cat = (what = "") => `/api/sessions/{cat-chat}${what}`;
const only = { pick: (all: { id: string }[]) => all.filter((e) => e.id === "cats") };
/** an engine that a plugin brings (the layer seed/cats): off, on, a chat on it, off again */
export const plugin = new Group("engine-plugin", "An engine that a plugin brings: off, on, a chat on it, and off again", [12, 58], "cats")
  .get("off", "/api/engines", only)
  .get("models-while-off", "/api/engines/cats/models")
  .post("a-turn-while-off", "/api/turn", { prompt: "hi", cwd: NOTES, engine: "cats" }, { note: "a folder set to an engine that is off never quietly answers on another one" })
  .script("on", ["PUT /api/plugin-library/:id", "GET /api/engines"], async (x) => {
    await x.put("/api/plugin-library/cats", { on: true });
    const all = await x.wait<{ id: string; ready: boolean }[]>("/api/engines", (l) => Boolean(l.find((e) => e.id === "cats")?.ready));
    return all.filter((e) => e.id === "cats");
  })
  .get("models", "/api/engines/cats/models")
  .script("a-chat", ["POST /api/turn"], async (x) => (await events(x, { prompt: "Hello", engine: "cats" }, "cat-chat")).rest())
  .script("next-message", ["POST /api/turn"], async (x) => (await events(x, { prompt: "Again", sessionId: "{cat-chat}", model: "cats/tabby" })).rest())
  .get("kept", cat())
  .get("in-the-list", "/api/sessions", { query: { dir: NOTES } })
  .get("status", cat("/status"))
  .get("warm", "/api/pool/omp", { mask: { "[].key": "which process" } })
  .script("a-card", ["POST /api/turn", "POST /api/approvals/:id"], async (x) => {
    const t = await events(x, { prompt: "ask me", sessionId: "{cat-chat}", permissionMode: "default" });
    x.keep("cat-card", (await t.need("approval")).id);
    await x.post("/api/approvals/{cat-card}", { allow: true });
    return t.rest();
  })
  .script("a-turn-that-fails", ["POST /api/turn"], async (x) => (await events(x, { prompt: "fail", engine: "cats" })).rest())
  .script("stop", ["POST /api/turn/stop"], async (x) => {
    const t = await events(x, { prompt: "slow", engine: "cats", turnId: "cat-slow" }, "cat-slow-chat");
    await t.until((e) => e.type === "delta");
    const stop = x.brief(await x.post("/api/turn/stop", { turnId: "cat-slow" }));
    return { stop, "how it ended": ((await t.rest()) as { type: string }[]).at(-1) };
  })
  .post("fork", cat("/fork"), {})
  .post("summon", cat("/summon"), {})
  .put("off-again", "/api/plugin-library/cats", { on: false }, { pick: (p) => ({ on: p.on, state: p.status?.state }) })
  .post("its-chat-while-off", "/api/turn", { prompt: "still there?", cwd: NOTES, sessionId: "{cat-chat}" })
  .get("still-to-read", cat(), { pick: (m) => m.length });

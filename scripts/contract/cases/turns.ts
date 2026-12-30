import { existsSync } from "node:fs";
import { join } from "node:path";
import { Group, type Ctx, type Options, type Stream } from "../runner";
import { ALPHA, BETA, GONE, LOGIN, NOBODY, NOTES, OMP } from "./seed";

type Event = Record<string, any>;
const s = (id: string, what = "") => `/api/sessions/${id}${what}`;
const stateOf = async (x: Ctx, id: string) => ({
  writer: (await x.get(s(id, "/writer"))).json, working: x.marks.json((await x.get("/api/working")).json), states: x.marks.json((await x.get("/api/session-states")).json),
});
/** how far a counting answer came is a matter of milliseconds */
const counted = (v: unknown): unknown => JSON.parse(JSON.stringify(v).replace(/"(?:\d+ ){2,}"/g, '"1 2 3 …"').replace(/"1 "/g, '"1 2 3 …"'));
/** a turn from its first line to its last, as it is recorded; its session gets a name */
async function turn(x: Ctx, body: Record<string, unknown>, name?: string, o?: Options): Promise<unknown> {
  const t = await x.stream("POST", "/api/turn", body, o);
  if (name) x.keep(name, String((await t.until((e) => e.type === "init"))?.sessionId ?? "none"));
  return t.rest();
}
const card = (t: Stream) => t.need("approval");

/** what both engines share: a turn that is running, a second one that wants the same session, and Stop */
const oneWriter = (engine: string, prompt: string) => async (x: Ctx) => {
  const t = await x.stream("POST", "/api/turn", { prompt, cwd: NOTES, engine, turnId: "turn-slow" });
  x.keep("slow-chat", (await t.need("init")).sessionId);
  await t.until((e) => e.type === "delta");
  const during = await stateOf(x, "{slow-chat}");
  const second = x.record(await x.post("/api/turn", { prompt: "me too", cwd: NOTES, sessionId: "{slow-chat}" }));
  const rename = x.brief(await x.post(s("{slow-chat}", "/rename"), { title: "now" }));
  const stop = x.brief(await x.post("/api/turn/stop", { turnId: "turn-slow" }));
  const stream = counted(await t.rest());
  return { stream, "while it runs": during, "a second turn in this session": second, "a new name meanwhile": rename, stop, "after it": await stateOf(x, "{slow-chat}"), "stop once more": x.brief(await x.post("/api/turn/stop", { turnId: "turn-slow" })) };
};
/** a closed tab: the turn goes on to its end */
const leaving = (engine: string) => async (x: Ctx) => {
  const t = await x.stream("POST", "/api/turn", { prompt: "I will not wait for you", cwd: NOTES, engine, trace: "t-contract-left" });
  x.keep("left-chat", (await t.need("init")).sessionId);
  t.close();
  const [end] = await x.wait<Event[]>("/api/timings", ([t]) => t?.trace === "t-contract-left", { query: { limit: 1 } });
  return { "it ended": { trace: end.trace, ok: end.ok, error: end.error }, "all of it is kept": x.brief(await x.get(s("{left-chat}"))) };
};

export const turns = new Group("turns", "A turn on thClaws: the stream, what is kept of it, one writer, Stop", [7])
  // ── refused before anything starts ──
  .post("empty-prompt", "/api/turn", { prompt: "  " })
  .post("no-such-folder", "/api/turn", { prompt: "hi", cwd: "{home}/not-there" })
  .post("a-file-is-no-folder", "/api/turn", { prompt: "hi", cwd: `${NOTES}/todo.md` })
  .post("bad-argument", "/api/turn", { prompt: "hi", cwd: NOTES, args: "--resume abc" })
  .post("argument-that-is-no-flag", "/api/turn", { prompt: "hi", cwd: NOTES, args: "hello" })
  .post("argument-with-an-open-quote", "/api/turn", { prompt: "hi", cwd: NOTES, args: "--name 'Al" })
  .post("unknown-provider", "/api/turn", { prompt: "hi", cwd: NOTES, auth: "provider:nosuch" })
  .post("unknown-token", "/api/turn", { prompt: "hi", cwd: NOTES, auth: "token:nosuch" })
  .post("provider-without-a-key", "/api/turn", { prompt: "hi", cwd: NOTES, auth: "provider:nokey" })
  .post("wrong-type", "/api/turn", { prompt: 5 })
  .post("wrong-attachment", "/api/turn", { prompt: "hi", attachments: [{ path: "/x" }] })
  .post("broken-json", "/api/turn", undefined, { raw: "{" })
  // ── a chat ──
  .script("new-chat", ["POST /api/turn"], async (x) => {
    const t = await x.stream("POST", "/api/turn", { prompt: "Hello there", cwd: `${ALPHA}/web`, origin: "human", via: "web", from: "iss", trace: "t-contract-1", queuedAt: Date.now() - 1500 });
    x.keep("chat", (await t.need("init")).sessionId);
    return { status: t.response.status, headers: x.marks.headers(t.response.headers), events: await t.rest() };
  }, "no engine named: thClaws. Asked for a folder inside a repo, it runs at the repo's root")
  .get("new-chat-kept", s("{chat}"))
  .get("new-chat-meta", s("{chat}", "/meta"))
  .get("new-chat-status", s("{chat}", "/status"))
  .get("new-chat-proof", "/api/proof", { query: { limit: 1 } })
  .get("new-chat-timing", "/api/timings", { query: { limit: 1 } })
  .get("new-chat-in-its-folder", "/api/sessions", { query: { dir: ALPHA, limit: 1 } })
  .get("new-chat-in-the-table", "/api/sessions/table", { query: { refresh: 1, limit: 1 } })
  .get("new-chat-started-for", "/api/proof/started", { query: { dir: `${ALPHA}/web` } })
  .script("next-message", ["POST /api/turn"], (x) => turn(x, { prompt: "And again", cwd: ALPHA, sessionId: "{chat}" }), "the same session goes on, with no engine named")
  .script("a-model-for-this-turn", ["POST /api/turn"], (x) => turn(x, { prompt: "Which one are you?", cwd: ALPHA, sessionId: "{chat}", model: "zai/glm-5.4-air" }))
  .get("both-kept", s("{chat}"))
  .script("a-chat-of-the-seed-goes-on", ["POST /api/turn"], (x) => turn(x, { prompt: "One more thing", cwd: ALPHA, sessionId: LOGIN }))
  .script("a-provider-of-the-settings", ["POST /api/turn"], async (x) => ({ stream: await turn(x, { prompt: "Hello", cwd: NOTES, auth: "provider:demo" }), proof: x.brief(await x.get("/api/proof", { query: { limit: 1 } })) }), "the proof names the provider and its pass entry, never the key")
  .script("the-folders-own-gateway", ["POST /api/turn"], async (x) => ({ stream: await turn(x, { prompt: "Hello", cwd: ALPHA, auth: "folder" }), proof: x.brief(await x.get("/api/proof", { query: { limit: 1 } })) }))
  .script("a-bots-turn", ["POST /api/turn", "GET /api/bot-memory"], async (x) => ({
    stream: await turn(x, { prompt: "What do you do?", workspace: "demo-team", bot: "alpha-oracle", cwd: ALPHA, origin: "human" }, "bot-chat"),
    "what the bot remembers of it": x.brief(await x.get("/api/bot-memory", { query: { ws: "demo-team", bot: "alpha-oracle", limit: 1 } })),
  }))
  .script("a-turn-that-fails", ["POST /api/turn"], async (x) => ({ stream: await turn(x, { prompt: "FAIL now", cwd: NOTES }, "failed-chat"), timing: x.brief(await x.get("/api/timings", { query: { limit: 1 } })) }))
  .script("one-writer-and-stop", ["POST /api/turn", "POST /api/turn/stop", "GET /api/sessions/:id/writer", "GET /api/working", "GET /api/session-states"], oneWriter("thclaws", "SLOW please"))
  .script("leaving-is-no-stop", ["POST /api/turn"], leaving("thclaws"))
  .post("stop-nothing", "/api/turn/stop", { turnId: "nope", sessionId: NOBODY })
  .post("stop-wrong-type", "/api/turn/stop", { turnId: 1 })
  // ── the cards, when nobody asks ──
  .get("approvals", "/api/approvals")
  .post("approval-over", `/api/approvals/${GONE}`, { allow: true })
  .post("approval-bad-id", "/api/approvals/nope", { allow: true })
  .post("approval-wrong-type", `/api/approvals/${GONE}`, { allow: "yes" })
  .post("approval-ask-without-a-turn", "/api/approvals/ask", { turn: "nope", tool: "Write", input: {} })
  .post("approval-ask-wrong-type", "/api/approvals/ask", { input: "x" });

/** a turn that asks: what the page sees while the card waits, then the answer */
const asks = (prompt: string, answer: Record<string, unknown>, body: Record<string, unknown> = {}) => async (x: Ctx) => {
  const t = await x.stream("POST", "/api/turn", { prompt, cwd: NOTES, engine: "omp", permissionMode: "default", ...body });
  const c = await card(t);
  x.keep("card", c.id);
  const [listed, ofMai, state] = [x.brief(await x.get("/api/approvals")), x.brief(await x.get("/api/approvals", { as: "mai" })), x.brief(await x.get("/api/session-states"))];
  const hers = x.brief(await x.post("/api/approvals/{card}", { allow: true }, { as: "mai" }));
  const said = x.brief(await x.post("/api/approvals/{card}", answer));
  return { stream: await t.rest(), "while it waits": { "GET /api/approvals": listed, "and for a user": ofMai, "a user answers it": hers, "GET /api/session-states": state }, "the answer": said, "answered again": x.brief(await x.post("/api/approvals/{card}", answer)) };
};
const there = (x: Ctx, file: string) => existsSync(join(x.home, "Code/notes", file));

export const omp = new Group("omp", "A turn on omp (ACP): the stream, the Allow / Deny cards, one writer, Stop", [8])
  .script("the-folders-engine", ["POST /api/turn"], async (x) => ({ stream: await turn(x, { prompt: "Hello omp", cwd: BETA }, "omp-chat"), proof: x.brief(await x.get("/api/proof", { query: { limit: 1 } })), timing: x.brief(await x.get("/api/timings", { query: { limit: 1 } })) }), "no engine named, the folder's prefs say omp")
  .get("kept", s("{omp-chat}"))
  .script("next-message", ["POST /api/turn"], (x) => turn(x, { prompt: "And again", cwd: BETA, sessionId: "{omp-chat}" }))
  .script("a-chat-of-the-seed-goes-on", ["POST /api/turn"], (x) => turn(x, { prompt: "One more thing", cwd: ALPHA, sessionId: OMP }))
  .script("thinking", ["POST /api/turn"], (x) => turn(x, { prompt: "think about it", cwd: NOTES, engine: "omp" }))
  .get("warm", "/api/pool/omp", { mask: { "[].key": "which process" } })
  .script("allow", ["POST /api/approvals/:id", "GET /api/approvals"], async (x) => ({ ...(await asks("write allowed.txt please", { allow: true })(x)), "the file is there": there(x, "allowed.txt") }))
  .script("deny", ["POST /api/approvals/:id", "GET /api/approvals"], async (x) => ({ ...(await asks("write denied.txt please", { allow: false, reason: "not now" })(x)), "the file is there": there(x, "denied.txt") }))
  .script("always", ["POST /api/approvals/:id"], async (x) => {
    const t = await x.stream("POST", "/api/turn", { prompt: "write first.txt please", cwd: NOTES, engine: "omp", permissionMode: "default" });
    x.keep("always-chat", (await t.need("init")).sessionId);
    x.keep("always-card", (await card(t)).id);
    await x.post("/api/approvals/{always-card}", { allow: true, always: true });
    return { "the first turn asks": await t.rest(), "the next one does not": await turn(x, { prompt: "write second.txt please", cwd: NOTES, sessionId: "{always-chat}", permissionMode: "default" }), "both files are there": there(x, "first.txt") && there(x, "second.txt") };
  }, "always = this tool, for the rest of the session")
  .script("accept-edits", ["POST /api/turn"], async (x) => {
    const edit = await turn(x, { prompt: "write edited.txt please", cwd: NOTES, engine: "omp", permissionMode: "acceptEdits" });
    const t = await x.stream("POST", "/api/turn", { prompt: "run something", cwd: NOTES, engine: "omp", permissionMode: "acceptEdits" });
    x.keep("run-card", (await card(t)).id);
    await x.post("/api/approvals/{run-card}", { allow: false });
    return { "an edit passes": edit, "a command still asks": await t.rest() };
  })
  .script("skip-all", ["POST /api/turn"], async (x) => {
    const t = await x.stream("POST", "/api/turn", { prompt: "run anything", cwd: NOTES, engine: "omp", permissionMode: "bypassPermissions" });
    const first = await t.until((e) => e.type === "approval" || e.type === "result");
    if (first?.type === "approval") await x.post(`/api/approvals/${first.id}`, { allow: true });
    return { "it asked": first?.type === "approval", "how it ended": (await t.rest()).at(-1) };
  }, "Skip all named by the turn, not by the folder")
  .script("skip-all-while-it-waits", ["PUT /api/prefs", "GET /api/approvals"], async (x) => {
    const t = await x.stream("POST", "/api/turn", { prompt: "write meanwhile.txt please", cwd: NOTES, engine: "omp", permissionMode: "default" });
    await card(t);
    await x.put("/api/prefs", { perm: { [NOTES]: "bypassPermissions" } });
    const stream = await t.rest();
    await x.put("/api/prefs", { perm: {} });
    return stream;
  }, "the folder is set to Skip all in the prefs: a waiting card is answered with yes")
  .script("stopped-while-it-waits", ["POST /api/turn/stop"], async (x) => {
    const t = await x.stream("POST", "/api/turn", { prompt: "write stopped.txt please", cwd: NOTES, engine: "omp", permissionMode: "default", turnId: "turn-waits" });
    await card(t);
    const stop = x.brief(await x.post("/api/turn/stop", { turnId: "turn-waits" }));
    return { stop, stream: await t.rest(), "cards left": x.brief(await x.get("/api/approvals")), "the file is there": there(x, "stopped.txt") };
  }, "no answer means no")
  .script("a-turn-that-fails", ["POST /api/turn"], (x) => turn(x, { prompt: "fail please", cwd: NOTES, engine: "omp" }))
  .script("one-writer-and-stop", ["POST /api/turn", "POST /api/turn/stop", "GET /api/sessions/:id/writer", "GET /api/working", "GET /api/session-states"], oneWriter("omp", "slow please"))
  .script("leaving-is-no-stop", ["POST /api/turn"], leaving("omp"));

/** what the stream says from a moment on: each line and how often it came. In which order an audit line and a card go out is nobody's promise */
const heard = (x: Ctx, e: Stream, from: number) => {
  const out: Record<string, number> = {};
  for (const { data } of x.marks.json(e.events.slice(from).filter((v) => v.data)) as Event[]) {
    const { type, ...rest } = data;
    // told by whoever watches the folder of the transcripts, half a second after the writing: before or after this look
    if (type === "sessions.changed") continue;
    const line = [type, ...Object.values(rest).map((v) => (Array.isArray(v) ? `[${v.join(", ")}]` : v))].join(" ");
    out[line] = (out[line] ?? 0) + 1;
  }
  return out;
};
/** wait until every one of these was heard as often as said ("idle": nobody works any more), in whatever order; then a moment
 *  more, for one that should not come. A server that stays silent is not waited for long: what it did say is compared */
const allOf = async (e: Stream, from: number, needs: Record<string, number>, more = 60) => {
  const kind = (d: Event) => (d.type === "working.changed" && !d.ids.length ? "idle" : d.type);
  const enough = () => {
    const kinds = e.events.slice(from).filter((v) => v.data).map((v) => kind(v.data));
    return Object.entries(needs).every(([k, n]) => kinds.filter((x) => x === k).length >= n);
  };
  for (const late = Date.now() + 5000; !enough() && Date.now() < late; ) await Bun.sleep(10);
  await Bun.sleep(more);
};
export const events = new Group("events", "The stream a page listens to (Server-Sent Events)", [9])
  .script("hello", ["GET /api/events"], async (x) => {
    const e = await x.stream("GET", "/api/events");
    await e.until((v) => v.data?.type === "hello");
    e.close();
    return { status: e.response.status, headers: x.marks.headers(e.response.headers), "the first event": e.events[0] };
  })
  .script("what-it-tells", ["GET /api/events"], async (x) => {
    const e = await x.stream("GET", "/api/events");
    await e.until((v) => v.data?.type === "hello");
    const out: Record<string, unknown> = {};
    const act = async (name: string, needs: Record<string, number>, act: () => Promise<unknown>) => {
      const from = e.events.length;
      await act();
      await allOf(e, from, needs);
      out[name] = heard(x, e, from);
    };
    await act("a read", { "audit.changed": 1 }, async () => (await x.get("/api/rooms"), x.must(await x.post("/api/turn/stop", {}))));
    await act("a new room", { "rooms.changed": 1, "audit.changed": 1 }, async () => x.must(await x.post("/api/rooms", { workspace: "night-notes", members: ["notes"], name: "Heard" })));
    await act("a new task", { "tasks.changed": 1, "audit.changed": 1 }, async () => x.must(await x.post("/api/tasks", { workspace: "night-notes", bot: "notes", title: "Heard" })));
    await act("a turn", { "turn.ended": 1, idle: 1, "audit.changed": 1 }, () => turn(x, { prompt: "Hello", cwd: NOTES, engine: "omp" }, "heard-chat"));
    await act("a turn that asks", { "turn.ended": 1, idle: 1, "approvals.changed": 2, "audit.changed": 2 }, async () => {
      const t = await x.stream("POST", "/api/turn", { prompt: "write heard.txt please", cwd: NOTES, engine: "omp", permissionMode: "default" });
      x.keep("heard-card", (await card(t)).id);
      await x.post("/api/approvals/{heard-card}", { allow: true });
      await t.rest();
    });
    e.close();
    return out;
  }, "names and ids only: the page reads again what an event names")
  .script("what-a-user-hears", ["GET /api/events"], async (x) => {
    const e = await x.stream("GET", "/api/events", undefined, { as: "mai" });
    await e.until((v) => v.data?.type === "hello");
    await x.post("/api/tasks", { workspace: "night-notes", bot: "notes", title: "Not for her" });
    await turn(x, { prompt: "Hello", cwd: NOTES, engine: "omp" });
    await allOf(e, 0, { idle: 2 }, 150);
    e.close();
    return heard(x, e, 0);
  }, "only her own sessions; what is an admin's page never reaches her");

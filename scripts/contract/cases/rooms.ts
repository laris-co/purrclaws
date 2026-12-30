import { Group, type Ctx } from "../runner";

const room = (id = "{room}") => `/api/rooms/${id}`;
const task = (id = "{task}") => `/api/tasks/${id}`;
const again = async <T>(x: Ctx, path: string, ready: (v: T) => boolean): Promise<T> => {
  for (let i = 0; ; i++) {
    const v = (await x.get(path)).json as T;
    if (ready(v) || i > 400) return v;
    await Bun.sleep(25);
  }
};
type Room = { busy: string | null; messages: { from: string }[] };

export const rooms = new Group("rooms", "Rooms: chats with one or more bots", [10])
  .get("list", "/api/rooms", { note: "newest activity first, no messages; whoever was answering when the server stopped is not busy any more" })
  .get("list-of-a-team", "/api/rooms", { query: { workspace: "night-notes" } })
  .get("list-of-nobody", "/api/rooms", { query: { workspace: "nobody" } })
  .get("one", room("0a0b0c01"))
  .get("unknown", room("ffffffff"))
  .get("bad-id", room("a.b"))
  .post("new", "/api/rooms", { workspace: "demo-team", members: ["beta-app", "nobody", "alpha-oracle", "beta-app"] }, { keep: { room: "id" }, note: "named after its members; ids that are no bot of the team, and doubles, are dropped" })
  .post("new-with-a-name", "/api/rooms", { workspace: "night-notes", members: ["notes"], name: " Quiet talk " }, { keep: { quiet: "id" } })
  .post("new-no-members", "/api/rooms", { workspace: "demo-team", members: ["nobody"] })
  .post("new-no-team", "/api/rooms", { members: ["alpha-oracle"] })
  .post("new-wrong-type", "/api/rooms", { workspace: "demo-team", members: "alpha-oracle" })
  .post("new-broken-json", "/api/rooms", undefined, { raw: "" })
  .put("change", room(), { name: "Sign-in", members: ["alpha-oracle"] })
  .put("change-nothing", room(), { name: "  ", members: ["nobody"] })
  .put("change-unknown", room("ffffffff"), { name: "x" })
  .put("change-wrong-type", room(), { name: 1 })
  .get("list-after", "/api/rooms")
  .post("say-nothing", `${room()}/messages`, { text: "  " })
  .post("say-to-nobody", `${room("ffffffff")}/messages`, { text: "hi" })
  .post("say-wrong-type", `${room()}/messages`, { text: 1 })
  .script("say-and-be-answered", ["POST /api/rooms/:id/messages", "GET /api/rooms/:id"], async (x) => {
    const said = x.brief(await x.post(`${room("{quiet}")}/messages`, { text: " Water the plants? " }));
    const r = await again<Room>(x, room("{quiet}"), (v) => v.messages.length >= 2 && !v.busy);
    x.keep("quiet-chat", Object.values((r as unknown as { sessions: Record<string, string> }).sessions)[0] ?? "none");
    const second = x.brief(await x.post(`${room("{quiet}")}/messages`, { text: "And the cat?" }));
    await again<Room>(x, room("{quiet}"), (v) => v.messages.length >= 4 && !v.busy);
    return { said, "the first answer (the engine says back what it was sent)": x.marks.json(r.messages.at(-1)), second, "the room after both": x.brief(await x.get(room("{quiet}"))) };
  }, "a bot's first turn in a room is told who is there; later ones only what is new")
  .script("a-bot-says-something", ["POST /api/rooms/:id/messages"], async (x) => ({
    "by its id": x.brief(await x.post(`${room()}/messages`, { text: "I am done.", from: "alpha-oracle" })),
    "nobody answers a bot that names nobody": ((await x.get(room())).json as Room).messages.map((m) => m.from),
    "by its name": x.brief(await x.post(`${room()}/messages`, { text: "Me too.", from: "Beta" })),
  }), "a bot posts with curl and names itself; its words start a turn only for a bot it mentions");

export const tasks = new Group("tasks", "Tasks: a job for one bot", [10])
  .get("list", "/api/tasks", { note: "a task that was running when the server stopped has failed, and says so" })
  .get("list-of-a-team", "/api/tasks", { query: { workspace: "night-notes" } })
  .get("stats", "/api/tasks/stats")
  .get("stats-of-a-team", "/api/tasks/stats", { query: { workspace: "night-notes" } })
  .get("one", task("0d0e0f03"))
  .get("unknown", task("ffffffff"))
  .get("bad-id", task("a.b"))
  .post("new", "/api/tasks", { workspace: "night-notes", bot: "Notes", title: ` ${"Write it down. ".repeat(20)}`, detail: " All of it. ", by: "beta" }, { keep: { task: "id" }, note: "the bot by its id or name; a title is cut at 200 characters" })
  .post("new-no-title", "/api/tasks", { workspace: "night-notes", bot: "notes" })
  .post("new-no-bot", "/api/tasks", { workspace: "night-notes", bot: "nobody", title: "x" })
  .post("new-no-team", "/api/tasks", { title: "x", bot: "notes" })
  .post("new-wrong-type", "/api/tasks", { workspace: "night-notes", bot: "notes", title: 1 })
  .put("change", task(), { title: "Shorter", detail: "", status: "failed" })
  .put("change-doing-is-ignored", task(), { status: "doing", bot: "nobody" })
  .put("change-unknown", task("ffffffff"), { title: "x" })
  .put("change-bad-state", task(), { status: "later" })
  .get("list-after", "/api/tasks", { query: { workspace: "night-notes" } })
  .post("run-unknown", `${task("ffffffff")}/run`)
  .script("run", ["POST /api/tasks/:id/run", "GET /api/tasks/:id"], async (x) => {
    const run = x.brief(await x.post(`${task()}/run`));
    await again<{ status: string }>(x, task(), (t) => t.status !== "doing");
    return { run, "when it is done": x.brief(await x.get(task())) };
  }, "one turn in a new session; the engine here says back what it was sent, so the result shows the words a bot gets")
  .script("run-and-stop", ["POST /api/tasks/:id/run", "PUT /api/tasks/:id", "POST /api/turn/stop"], async (x) => {
    const { id } = (await x.post("/api/tasks", { workspace: "night-notes", bot: "notes", title: "SLOW work" })).json as { id: string };
    await x.post(`${task(id)}/run`);
    const during = { "run it once more": x.brief(await x.post(`${task(id)}/run`)), "change it": x.brief(await x.put(task(id), { title: "x" })), stats: (await x.get("/api/tasks/stats", { query: { workspace: "night-notes" } })).json };
    const [session] = await again<string[]>(x, "/api/working", (w) => w.length > 0);
    const stop = x.brief(await x.post("/api/turn/stop", { sessionId: session }));
    const t = await again<{ status: string; result?: string }>(x, task(id), (v) => v.status !== "doing");
    return { "while it runs": during, stop, "stopped, it has failed": x.marks.json({ ...t, result: /^([\d ]+|the turn failed)$/.test(t.result ?? "") ? "<what it had said by then, or: the turn failed>" : t.result }) };
  })
  .script("new-and-run", ["POST /api/tasks"], async (x) => {
    const made = await x.post("/api/tasks", { workspace: "night-notes", bot: "notes", title: "Do it now", run: "yes" });
    const path = task((made.json as { id: string }).id);
    await again<{ status: string }>(x, path, (t) => t.status !== "doing");
    return { made: x.brief(made), "when it is done": x.brief(await x.get(path)) };
  })
  .script("run-where-the-folder-is-gone", ["POST /api/tasks/:id/run", "GET /api/tasks/:id"], async (x) => {
    const { id } = (await x.post("/api/tasks", { workspace: "demo-team", bot: "gamma-oracle", title: "Nowhere to work" })).json as { id: string };
    await x.post(`${task(id)}/run`);
    return x.marks.json(await again<{ status: string }>(x, task(id), (t) => t.status !== "doing"));
  })
  .get("stats-after", "/api/tasks/stats");

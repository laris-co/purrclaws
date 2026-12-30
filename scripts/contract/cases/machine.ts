import { Group, type Ctx, type Row } from "../runner";
import { ALPHA, LOGIN, NOBODY, NOTES, OMP, THAI } from "./seed";

type Event = Record<string, any>;
const S = (id: string, what = "") => `/api/sessions/${id}${what}`;
/** every process of the machine is in this answer: that it names some is enough */
const anything = "whatever runs on this machine";

export const herdr = new Group("herdr", "Panes, agents and machines, where herdr is not installed", [11])
  .get("agents-in-herdr", "/api/herdr")
  .get("agents-in-herdr-fresh", "/api/herdr", { query: { fresh: 1 } })
  .get("layout", "/api/herdr/layout", { query: { cwd: ALPHA } })
  .get("map", "/api/herdr/map")
  .get("targets", "/api/herdr/targets", { query: { session: LOGIN } })
  .post("move-nothing-is-there", "/api/herdr/move", { sessionIds: [LOGIN, "no-id"] })
  .post("move-wrong-type", "/api/herdr/move", { sessionIds: "all" })
  .post("show-bad-names", "/api/herdr/show", { hsession: "a b" })
  .post("show-bad-pane", "/api/herdr/show", { hsession: "demo", pane: "x" })
  .post("show-wrong-type", "/api/herdr/show", { hsession: 1 })
  .get("spaces", "/api/spaces", { mask: { outside: anything, top: anything, totalMb: "this machine's memory" } })
  .get("agents", "/api/agents", { note: "every agent on this machine: panes, background sessions, headless turns" })
  .get("agents-wrong-type", "/api/agents", { query: { minutes: "many" } })
  .get("machines", "/api/machines")
  .get("pane-unknown", "/api/machines/local/pane/w1:p1")
  .get("pane-of-an-unknown-peer", "/api/machines/other__local/pane/w1:p1")
  .get("pane-bad-id", "/api/machines/local/pane/nope")
  .get("pane-wrong-lines", "/api/machines/local/pane/w1:p1", { query: { lines: "all" } });

const refused = (query: Record<string, string>): Row => ["GET", "/api/term", undefined, { query }];
/** a terminal on the omp stand-in: it says one line, takes one, says it back and ends */
async function terminal(x: Ctx) {
  const ws = new WebSocket(`${x.base.replace("http", "ws")}/api/term?session=${OMP}&cwd=${encodeURIComponent(x.fill(ALPHA))}&cols=90&rows=24`);
  ws.binaryType = "arraybuffer";
  const heard: Event[] = [];
  let screen = "", writer: unknown, second: unknown;
  await new Promise<void>((done, fail) => {
    const late = setTimeout(() => fail(new Error(`the terminal did not end; it showed ${JSON.stringify(screen)}`)), 8000);
    let typed = false;
    ws.onerror = () => fail(new Error("the WebSocket failed"));
    ws.onclose = () => (clearTimeout(late), done());
    ws.onmessage = async ({ data }) => {
      if (typeof data === "string") {
        const m = JSON.parse(data) as Event;
        heard.push(m);
        if (m.type === "exit") ws.close();
        return;
      }
      screen += new TextDecoder().decode(data as ArrayBuffer);
      if (typed || !screen.includes("stand-in")) return;
      typed = true;
      writer = x.brief(await x.get(S(OMP, "/writer")));
      second = x.brief(await x.post("/api/turn", { prompt: "me too", sessionId: OMP, cwd: ALPHA }));
      ws.send(JSON.stringify({ type: "resize", cols: 100, rows: 30 }));
      ws.send(JSON.stringify({ type: "input", data: "hello terminal\r" }));
    };
  });
  const { terminals } = (await x.get("/api/info")).json as { terminals: unknown };
  return { "what it says about itself": x.marks.json(heard), "what it shows": x.marks.text(screen).split("\r\n"), "who writes the session meanwhile": writer, "a turn meanwhile": second, "in /api/info afterwards": x.marks.json(terminals) };
}

export const term = new Group("term", "The terminal over a WebSocket", [11])
  .table("refused", [
    refused({ session: "not-an-id" }), refused({ session: LOGIN }), refused({ cwd: "{home}/not-there" }), refused({ cwd: `${ALPHA}/.purrbot-users/mai` }), refused({ pane: "nope", cwd: NOTES }),
    refused({ args: "--resume x", cwd: NOTES }), refused({ auth: "provider:nosuch", cwd: NOTES }), refused({ session: OMP, cwd: ALPHA }),
  ], { note: "before any upgrade; the last one is well asked, but not by a WebSocket" })
  .script("a-session-in-a-terminal", ["GET /api/term"], terminal, "an omp session opens in omp itself, in a real terminal of 90 by 24");

/** the report line by line. The last words of each session stand apart: the old code had them for Claude Code's only */
const tree = (r: any) => {
  if (!r?.report) return r;
  const lines = String(r.report).split("\n"), words = (l: string) => l.startsWith("   last words:");
  return { ...r, report: lines.filter((l) => !words(l)), "last words in the report": lines.filter(words) };
};
const lastOf = async (x: Ctx, dir: string) => ((await x.get("/api/sessions", { query: { dir, limit: 1 } })).json as Event[])[0];
/** how many turns have ended here, and waiting for so many more */
const turns = async (x: Ctx) => (await x.wait<Event[]>("/api/timings", () => true)).length;
const ended = (x: Ctx, n: number) => x.wait<Event[]>("/api/timings", (t) => t.length >= n);
/** the question and the answer a session ends with, once somebody's words were answered there. (Counting turns would not do:
 *  one that an earlier case left behind counts too) */
type Said = { role: string; blocks: { text?: string }[] };
const answered = async (x: Ctx, session: string, words: string) => {
  const asked = (m: Said[]) => m.filter((v) => v.role === "user" && v.blocks.some((b) => b.text?.includes(words))).at(-1);
  const all = await x.wait<Said[]>(S(session), (m) => Boolean(asked(m)) && m.at(-1)!.role === "assistant" && m.at(-1)!.blocks.some((b) => b.text));
  return [asked(all)!, all.at(-1)!];
};
export const hub = new Group("hub", "One line to a bot's sessions, and a report from all its worktrees", [11])
  .get("tree", "/api/orchestra/tree", { query: { ws: "demo-team", bot: "alpha-oracle" }, pick: tree, note: "the bot's checkout, then every worktree with a session; the report is what a sync would tell its main session" })
  .get("tree-by-another-name", "/api/orchestra/tree", { query: { ws: "demo-team", bot: "อัลฟ่า" }, pick: (r) => r.bot })
  .get("tree-no-sessions", "/api/orchestra/tree", { query: { ws: "night-notes", bot: "notes" }, pick: tree })
  .get("tree-unknown-bot", "/api/orchestra/tree", { query: { ws: "demo-team", bot: "nobody" } })
  .get("tree-no-bot", "/api/orchestra/tree", { query: { ws: "demo-team" } })
  .post("send-nothing", "/api/orchestra/send", { ws: "demo-team", bot: "alpha", text: " " })
  .post("send-unknown-bot", "/api/orchestra/send", { ws: "demo-team", bot: "nobody", text: "hi" })
  .post("send-to-a-session-of-others", "/api/orchestra/send", { ws: "demo-team", bot: "alpha", to: NOBODY, text: "hi" })
  .post("send-reply-to-an-unknown-turn", "/api/orchestra/send", { ws: "demo-team", bot: "alpha", text: "hi", replyTo: { turn: "nope" } })
  .post("send-wrong-type", "/api/orchestra/send", { ws: "demo-team", bot: "alpha" })
  .script("send-to-a-bot-with-no-session-yet", ["POST /api/orchestra/send"], async (x) => {
    const before = await turns(x);
    const sent = x.brief(x.must(await x.post("/api/orchestra/send", { ws: "night-notes", bot: "notes", text: "Water the plants.", from: "Alpha" })));
    await ended(x, before + 1);
    const { sessionId } = await lastOf(x, NOTES);
    return { sent, "the session it started": x.brief(await x.get(S(sessionId))) };
  }, "the exact line the bot reads: who sent it, from where, and how to answer")
  .script("send-and-the-answer-comes-back", ["POST /api/orchestra/send"], async (x) => {
    const before = await turns(x);
    const sent = x.brief(x.must(await x.post("/api/orchestra/send", { ws: "demo-team", bot: "alpha", to: THAI, text: "Is it done?", replyTo: { session: LOGIN }, from: "Beta" })));
    await ended(x, before + 2);
    const said = async (id: string) => x.marks.json((((await x.get(S(id))).json as { role: string; blocks: { type?: string; text?: string }[] }[]).filter((m) => m.role === "user" && m.blocks[0]?.type === "text" && m.blocks[0].text).at(-1)?.blocks[0].text ?? "").split("\n"));
    return { sent, "what the asked session read": await said(THAI), "what came back to the one who asked": await said(LOGIN) };
  })
  .script("sync", ["POST /api/orchestra/sync", "GET /api/orchestra/sync/:id", "POST /api/orchestra/sync/:id/report"], async (x) => {
    const started = x.must(await x.post("/api/orchestra/sync", { ws: "demo-team", bot: "alpha", ask: "What is left?", minutes: 1 }));
    const { id } = started.json as { id: string };
    x.keep("sync", id);
    const early = x.brief(await x.post("/api/orchestra/sync/{sync}/report", { session: "a1000000-0000-4000-8000-000000000009", text: "x" }));
    // a person's own folder runs fenced in, which is another engine's business: left out
    const fenced = (r: { cwd: string }) => r.cwd.includes("/.purrbot-users/");
    const rows = (s: any) => ({ ...s, reports: s.reports.filter((r: { cwd: string }) => !fenced(r)) });
    const now = await x.wait<any>("/api/orchestra/sync/{sync}", (v) => Boolean(v.delivered));
    const [told] = await answered(x, LOGIN, `sync ${id}`);
    return {
      started: x.brief(started, { pick: rows }), "a report of a session it did not ask": early, "when all are in": x.marks.json(rows(now)),
      // a line on top, one part for each report, what to do with them
      "what main was told": x.marks.text(told.blocks.map((b) => b.text ?? "").join("\n")).split("\n\n").filter((_part, i) => !now.reports[i - 1] || !fenced(now.reports[i - 1])).map((p) => p.split("\n")),
    };
  }, "every worktree's session is asked, and main gets their answers as one message")
  .post("sync-unknown-bot", "/api/orchestra/sync", { ws: "demo-team", bot: "nobody" })
  .post("sync-wrong-type", "/api/orchestra/sync", { ws: "demo-team", bot: "alpha", minutes: "six" })
  .get("sync-unknown", "/api/orchestra/sync/abc123")
  .get("sync-bad-id", "/api/orchestra/sync/ABC")
  .post("sync-report-unknown", "/api/orchestra/sync/abc123/report", { session: "a1", text: "x" })
  .post("sync-report-wrong-type", "/api/orchestra/sync/abc123/report", { session: "a1" })
  .script("reply", ["POST /api/orchestra/reply"], async (x) => {
    const queued = x.brief(x.must(await x.post("/api/orchestra/reply", { session: OMP, text: "[reply from beta] It is done." })));
    return { queued, "the session's last words": x.marks.json((await answered(x, OMP, "[reply from beta]")).map((m) => ({ role: m.role, blocks: m.blocks }))) };
  })
  .post("reply-bad-session", "/api/orchestra/reply", { session: "nope", text: "x" })
  .post("reply-nothing", "/api/orchestra/reply", { session: LOGIN, text: " " })
  .post("reply-wrong-type", "/api/orchestra/reply", { session: LOGIN });

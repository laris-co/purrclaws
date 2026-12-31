// The contract's own tools: marks, differences, what counts as wanted or missing, the command line, servers that misbehave.
// (The recorded answers are checked by `bun scripts/contract check`; no real server is started here.)
import { describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { groups } from "../../scripts/contract/cases/index";
import { compare, lines } from "../../scripts/contract/diff";
import { allowed, fits, recordedCase, results, valueAt } from "../../scripts/contract/golden";
import { contentType, Marks, mask, tidy } from "../../scripts/contract/marks";
import { startModel } from "../../scripts/contract/model";
import { ROOT } from "../../scripts/contract/paths";
import { markdown, parity, same, summary, type GroupResult } from "../../scripts/contract/report";
import { routeOf, routes } from "../../scripts/contract/routes";
import type { Case, Ran } from "../../scripts/contract/runner";

setDefaultTimeout(60_000); // some start programs, and the first one on a machine makes the test home
const at = { home: "/tmp/w/home", dir: "/tmp/w", port: 4790 };
const plain = { was: (s: string) => s, now: (s: string) => s, at: (s: string) => s };

const ran = (id: string, answer: unknown): Ran => ({ case: { kind: "one", name: id.split("/")[1] } as Case, route: ["GET /x"], recorded: { case: id, answer }, ms: 1, leaks: [] });
const state = (id: string, answer: unknown) => results(ran(id, answer))[0].state;
const was = (id: string) => structuredClone(recordedCase(id)!.answer) as Record<string, any>;

describe("marks", () => {
  const m = () => { const x = new Marks(at); x.begin("new"); return x; };
  test("paths, in each way they are written", () => {
    expect(m().text("/tmp/w/home/Code")).toBe("<home>/Code");
    expect(m().text("-tmp-w-home-Code")).toBe("<home->-Code");
    expect(m().text("/tmp/w/homeless, /tmp/w/home.")).toBe("<world>/homeless, <home>.");
    expect(m().text(`?folder=${encodeURIComponent("/tmp/w/home/x")}`)).toBe("?folder=<home%>%2Fx");
    expect(m().text("http://127.0.0.1:4790/x and 4790")).toBe("http://127.0.0.1:<port>/x and 4790");
  });
  test("a checkout with a short path, as in a container, is not found inside other paths", () => {
    const x = new Marks({ ...at, app: "/src" });
    expect(x.text('"/src/plugins", /tmp/w/home/Code/beta-app/src/a.ts, /tmp/w/home/src, ../src, /srcs')).toBe('"<app>/plugins", <home>/Code/beta-app/src/a.ts, <home>/src, ../src, /srcs');
  });
  test("this run's times are marks, the seed's are not; a week ahead says so", () => {
    const now = Date.now();
    expect(m().json({ at: now, until: now + 7 * 864e5, was: 1796522400000 })).toEqual({ at: "<now>", until: "<now + 7 days>", was: 1796522400000 });
    expect(m().text(`at ${new Date(now).toISOString()} not 2026-12-06T02:00:00Z`)).toBe("at <now, ISO> not 2026-12-06T02:00:00Z");
  });
  test("how long something took counts only beside a time of this run", () => {
    expect(m().json({ at: Date.now(), ms: 12, waitMs: null })).toEqual({ at: "<now>", ms: "<ms>", waitMs: null });
    expect(m().json({ at: 1796522400000, ms: 12 })).toEqual({ at: 1796522400000, ms: 12 });
  });
  test("an id gets its mark where it is first seen and keeps it; the seed's ids stay", () => {
    const x = m(), id = crypto.randomUUID();
    expect(x.json({ id })).toEqual({ id: "<uuid new.1>" });
    x.begin("list");
    expect(x.json([crypto.randomUUID(), id, "a1000000-0000-4000-8000-000000000001"])).toEqual(["<uuid list.1>", "<uuid new.1>", "a1000000-0000-4000-8000-000000000001"]);
    // eight hex digits are an id where a key says so; once it is one, it is one everywhere
    expect(x.json({ commit: "deadbeef" })).toEqual({ commit: "deadbeef" });
    expect(x.json({ id: "deadbeef", link: "/rooms/deadbeef" })).toEqual({ id: "<id list.2>", link: "/rooms/<id list.2>" });
  });
  test("a kept value goes by its name", () => {
    const x = m();
    x.name("deadbeef", "room");
    expect(x.json({ id: "deadbeef", link: "/rooms/deadbeef" })).toEqual({ id: "<room>", link: "/rooms/<room>" });
  });
  test("a parser's words are its own, whoever wrote it", () => {
    const say = "<what the JSON parser says>";
    for (const s of ['JSON Parse error: Expected "}"', "Unexpected end of JSON input", "expected value at line 1 column 1"]) expect(m().text(s)).toBe(say);
    expect(m().text("YAML does not parse: did not find expected key at line 2 column 1")).toBe("YAML does not parse: <what the parser says>");
    expect(m().text("no such room")).toBe("no such room");
  });
  test("headers: one spelling of a type, a cookie's shape and not its value", () => {
    expect([contentType("application/json;charset=utf-8"), contentType("text/html;charset=UTF-8")]).toEqual(["application/json", "text/html; charset=utf-8"]);
    const h = new Headers({ "content-type": "application/json", "x-other": "1", etag: '"1-2-r0"' });
    h.append("set-cookie", "purrbot_user=abc; Path=/; HttpOnly");
    expect(m().headers(h)).toEqual({ "content-type": "application/json", etag: "<etag new.1>", "set-cookie": ["purrbot_user=<purrbot_user>; HttpOnly; Path=/"] });
  });
  test("mask names a place in the answer", () => {
    expect(mask({ rows: [{ a: 1, b: 2 }, { a: null }, { a: "1" }], top: [1] }, { "rows[].a": "n", top: "x" })).toEqual({ rows: [{ a: "<n: a number>", b: 2 }, { a: null }, { a: "<n>" }], top: "<x: a list>" });
  });
  test("a stream: pieces of a kind are one, a card stands behind its call", () => {
    const call = { type: "assistant", blocks: [{ type: "tool_use", id: "c1" }] }, card = { type: "approval", toolUseId: "c1" };
    expect(tidy([{ type: "delta", text: "a" }, { type: "delta", text: "b" }, card, { type: "phase" }, call])).toEqual([{ type: "delta", text: "ab" }, { type: "phase" }, call, card]);
  });
});

describe("differences", () => {
  test("the order of keys does not count, the order of a list does", () => {
    expect(compare({ a: 1, b: [1, 2] }, { b: [1, 2], a: 1 })).toEqual([]);
    expect(compare([1, 2], [2, 1]).map((d) => d.at)).toEqual(["[0]", "[1]"]);
  });
  test("a time is exact to the millisecond, a fraction to its last digits", () => {
    expect([compare(1796436001000, 1796436001001).length, compare(1796436001000, 1796436001000.5).length, compare(0.3, 0.1 + 0.2).length, compare(0.3, 0.30001).length]).toEqual([1, 1, 0, 1]);
  });
  test("rows are matched by what they are: one that is gone is one difference", () => {
    const row = (id: string, n = 0) => ({ id, n });
    expect(compare([row("a"), row("b"), row("c")], [row("b"), row("c", 1)])).toEqual([{ at: "[id=a]", was: row("a") }, { at: "[id=c].n", was: 0, now: 1 }]);
    expect(compare([row("a"), row("b")], [row("b"), row("a")])[0].say).toBe("another order: b, a");
  });
  test("a row more or less in a list without ids does not move the others", () => {
    const e = (type: string, n = 0) => ({ type, n }), was = [e("init"), e("delta"), e("delta", 1), e("result")];
    expect(compare(was, [e("recall"), ...was], "events")).toEqual([{ at: "events[0]", now: e("recall") }]);
    expect(compare(was, [was[0], was[2], was[3]], "events")).toEqual([{ at: "events[1]", was: e("delta") }]);
    expect(compare(was, was.slice(0, 2))).toEqual([{ at: "[2]", was: was[2] }, { at: "[3]", was: was[3] }]);
    expect(compare(was, [was[0], e("delta", 7), was[2], was[3]])).toEqual([{ at: "[1].n", was: 0, now: 7 }]);
    expect(compare([1, 1], [1])).toEqual([{ at: "[1]", was: 1 }]);
    // another event at the start, one that became an error, and the same end: three lines
    expect(compare([...was.slice(0, 2), was[3]], [e("recall"), e("init", 5), e("error"), was[3]]).map((d) => [d.at, "was" in d, "now" in d])).toEqual([["[0]", false, true], ["[0].n", true, true], ["[1]", true, false], ["[2]", false, true]]);
    expect(compare(["a", "b", "c", "d"], ["a", "x", "c", "d"])).toEqual([{ at: "[1]", was: "b", now: "x" }]);
    expect(compare([], [1, 2, 3, 4], "x").map((d) => d.say ?? d.at)).toEqual(["0 in the list, 4 came", "x[0]", "x[1]", "x[2]", "x[3]"]);
    // however two lists differ, it is said
    for (let i = 0; i < 2000; i++) {
      const some = (k: number) => Math.floor(Math.random() * k), typed = i % 2, list = () => Array.from({ length: some(5) }, () => (typed ? e("ab"[some(2)], some(2)) : some(3)));
      const [a, b] = [list(), list()];
      expect([a, b, compare(a, b).length > 0]).toEqual([a, b, JSON.stringify(a) !== JSON.stringify(b)]);
    }
  });
  test("a long text is shown where it parts", () => {
    const long = "x".repeat(300);
    expect(lines({ at: "body.text", was: `${long}yes`, now: `${long}no` }, plain)).toEqual(["body.text", `- "…${"x".repeat(20)}yes"`, `+ "…${"x".repeat(20)}no"`]);
  });
});

describe("a result", () => {
  test("the recorded answer is ok, another one differs", () => {
    expect(state("rooms/one", was("rooms/one"))).toBe("ok");
    expect(state("rooms/one", { ...was("rooms/one"), status: 201 })).toBe("differs");
  });
  test("a route that is not there is missing; one that says no such room is not", () => {
    for (const a of [{ status: 501 }, { status: 404, body: { error: "not found" } }]) expect(state("rooms/one", a)).toBe("missing");
    expect(state("rooms/one", { status: 404, body: { error: "no such room" } })).toBe("differs");
  });
  test("nothing is at an unknown address: a 404 there is an answer, only a 501 is a route to come", () => {
    const id = "roles/a-cookie-that-is-over", key = "GET /api/nothing-here";
    const row = (answer: unknown) => {
      const now = { ...was(id), [key]: answer }, route = Object.keys(now).map((k) => routeOf(...(k.split(" ") as [string, string])));
      return results({ ...ran(id, now), case: { kind: "table", name: "x", rows: [], o: {} }, route }).find((r) => r.id === `${id}#${key}`)!;
    };
    expect([was(id)[key].status, row(was(id)[key]).state]).toEqual([401, "ok"]);
    expect([row({ status: 404, body: { error: "not found" } }).state, row({ status: 501 }).state]).toEqual(["differs", "missing"]);
  });
  test("another status says it in one line, wherever it stands", () => {
    const now = was("data/import");
    now["the new room"] = { status: 500, body: { error: "no" } };
    const [r] = results(ran("data/import", now));
    expect([r.state, r.differences]).toEqual(["differs", [{ at: '["the new room"]', say: 'status 200 was recorded, 500 came with {"error":"no"}' }]]);
  });
  test("a status inside a body is a word of that body", () => {
    const now = was("system/audit");
    now.body[0].status = 501;
    expect(results(ran("system/audit", now))[0].differences).toEqual([{ at: "body[0].status", was: 200, now: 501 }]);
  });
  test("a wanted difference is allowed, and only that one", () => {
    const right = { ...was("shell/origin-null"), status: 403, body: { error: "origin not allowed" } };
    expect(state("shell/origin-null", right)).toBe("allowed");
    expect(state("shell/origin-null", { ...right, status: 200 })).toBe("differs");
  });
  test("what is neither the old answer nor the wanted one is told against the wanted one", () => {
    const told = (id: string, now: unknown) => results(ran(id, now))[0].differences;
    const right = { ...was("shell/origin-null"), status: 403, body: { error: "origin not allowed" } };
    expect(told("shell/origin-null", { ...right, body: { error: "no" } })).toEqual([{ at: "body.error", was: "origin not allowed", now: "no" }]);
    expect(told("shell/origin-null", { ...right, status: 401 })[0].say).toStartWith("status 403 is wanted, 401 came with ");
  });
  test("many new rows are wanted one by one, and one more is not", () => {
    const at = allowed().flatMap((a) => (a.case === "shell/document" ? /^body\.operations\[(\d+)\]$/.exec(a.at ?? "")?.[1] ?? [] : [])).map(Number).sort((a, b) => a - b);
    const now = was("shell/document");
    now.body.title = "purrclaws API";
    for (const i of at) now.body.operations.splice(i, 0, `GET /api/new-${i}`);
    expect([at.length > 3, state("shell/document", now)]).toEqual([true, "allowed"]);
    now.body.operations.push("GET /api/one-more");
    expect(state("shell/document", now)).toBe("differs");
  });
  test("a place without \"instead\" is free, also inside an answer that is given whole", () => {
    const { instead } = allowed().find((a) => a.case === "system/info-as-user")! as { instead: { body: Record<string, unknown> } };
    const says = (o: object) => state("system/info-as-user", { ...instead, body: { ...instead.body, ...o } });
    expect([says({}), says({ claudeVersion: "thClaws 1.0" }), says({ terminals: { open: 0 } }), says({ configFile: "/x" })]).toEqual(["allowed", "allowed", "differs", "differs"]);
  });
});

describe("a server with its engines inside", () => {
  const turn = () => was("turns/a-turn-that-fails");
  test("a * in a place stands for every such place, and what is right there still counts", () => {
    const now = was("turns/new-chat-status");
    now.body.engine = "thClaws";
    now.body.creds = ["glm_key"];
    expect(state("turns/new-chat-status", now)).toBe("allowed");
    now.body.creds = ["another"];
    expect(state("turns/new-chat-status", now)).toBe("differs");
  });
  test("how an id looks is the server's own; that it is the same one again is not", () => {
    const now = JSON.parse(JSON.stringify(turn()).replaceAll("<uuid ", "<id "));
    expect(state("turns/a-turn-that-fails", now)).toBe("ok");
    now.timing.body[0].trace = "t-<id a-turn-that-fails.2>";
    expect(state("turns/a-turn-that-fails", now)).toBe("differs");
  });
  test("a version only the new server gives does not move the numbers of the ids behind it", () => {
    const x = new Marks(at), h = new Headers({ etag: '"1"' }), id = crypto.randomUUID();
    x.begin("kept");
    x.etagIsNew = true;
    expect([x.headers(h).etag, x.text(id)]).toEqual(["<etag>", "<uuid kept.1>"]);
  });
  test("the scripted model says the recorded words over both of Z.ai's APIs", async () => {
    const m = startModel();
    const ask = async (path: string, body: object) => {
      const r = await fetch(`${m.base}${path}`, { method: "POST", body: JSON.stringify({ model: "glm", stream: true, ...body }) });
      const said = (await r.text()).split("\n").filter((l) => l.startsWith("data: {")).map((l) => JSON.parse(l.slice(6)));
      return { status: r.status, said };
    };
    try {
      const user = (content: unknown) => ({ role: "user", content }), tools = [{ type: "function", function: { name: "Ls" } }];
      const system = { role: "system", content: "Be kind.\n\n# Working directory\n/home/ann/x\n\nMore." };
      const text = (r: { said: any[] }) => r.said.map((e) => e.choices?.[0].delta.content ?? e.delta?.text ?? "").join("");
      const first = await ask("/api/coding/paas/v4/chat/completions", { tools, messages: [system, user("Hello")] });
      expect(first.said[0].choices[0].delta.tool_calls[0].function).toEqual({ name: "Ls", arguments: '{"path":"/home/ann/x"}' });
      const call = [{ role: "assistant", content: null, tool_calls: [{}] }, { role: "tool", content: "a.txt" }];
      const second = await ask("/v4/chat/completions", { tools, messages: [system, user("Hello"), ...call] });
      expect(text(second)).toBe("สวัสดี first: Hello\n");
      const used = [first, second].map((r) => r.said.at(-1).usage);
      expect([used[0].prompt_tokens + used[1].prompt_tokens, used[0].completion_tokens + used[1].completion_tokens]).toEqual([2200, 40]);
      expect(text(await ask("/v4/chat/completions", { tools, messages: [system, user("Hello"), ...call, { role: "assistant", content: "x" }, user("More"), ...call] }))).toBe("สวัสดี again: More\n");
      expect((await ask("/v4/chat/completions", { tools, messages: [user("FAIL")] })).status).toBe(401);
      // omp: Anthropic's way
      expect(text(await ask("/anthropic/v1/messages", { messages: [user([{ type: "text", text: "<system-reminder>\nToday\n</system-reminder>\nHello omp" }])] }))).toBe("You said: Hello omp");
      const asked = [user("write a.txt please"), { role: "assistant", content: [{ type: "tool_use", id: "c", name: "write", input: {} }] }];
      const no = await ask("/v1/messages", { messages: [...asked, user([{ type: "tool_result", tool_use_id: "c", is_error: true, content: "no" }])] });
      expect(text(no)).toBe("I did not: the person said no.");
    } finally {
      m.stop();
    }
  });
  test("parity.md has a line for each wanted difference that was met", () => {
    const g: GroupResult = { name: "shell", title: "", ms: 1, results: [{ id: "shell/origin-null", route: "GET /x", also: [], state: "allowed", differences: [], leaks: [], ms: 1 }] };
    const text = parity([g], [{ case: "shell/origin-null", at: "status", instead: 403, why: "another site's page" }]);
    expect(text).toContain("| `shell` | 1 | 1 | 0 | 1 | 0 | 0 |");
    expect(text).toContain("### shell\n\n- `shell/origin-null` at `status`, right: `403`: another site's page");
  });
});

describe("the whole check", () => {
  const group = (state: "ok" | "allowed" | "differs" | "missing" | "new", o: Partial<GroupResult> = {}): GroupResult => ({ name: "rooms", title: "Rooms", ms: 1, results: [{ id: "rooms/one", route: "GET /x", also: [], state, differences: [], leaks: [], ms: 1 }], ...o });
  test("only what was asked, compared and found the same is the same", () => {
    expect([same([group("ok")]), same([group("ok"), group("allowed")])]).toEqual([true, true]);
    const secret = group("ok");
    secret.results[0].leaks = ["a password hash"];
    const not = { differs: [group("differs")], missing: [group("missing")], "nothing recorded": [group("ok"), group("new")], "did not run": [group("ok"), group("ok", { failed: "no server" })], "nothing asked": [group("ok", { results: [] })], "no group": [], "a secret": [secret] };
    for (const [why, groups] of Object.entries(not)) expect([why, same(groups), summary(groups, "x", 1).includes("not the same"), markdown(groups, "x").includes("**not the same**")]).toEqual([why, false, true, true]);
  });
});

const bun = async (args: string[], env: Record<string, string> = {}) => {
  const p = Bun.spawn([process.execPath, ...args], { cwd: ROOT, env: { ...process.env, FORCE_COLOR: "0", ...env }, stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
  return { code: await p.exited, out, err };
};
const run = (...args: string[]) => bun(["scripts/contract/index.ts", ...args]);
describe("the command line", () => {
  /** a stand-in for a server that runs already: what it says of its home, and everything it was asked */
  const running = async (info: unknown) => {
    const asked: string[] = [];
    const s = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: (r) => (asked.push(`${r.method} ${new URL(r.url).pathname}`), info === undefined ? new Response("<html>") : Response.json(info)) });
    const r = await run("check", `http://127.0.0.1:${s.port}`);
    await s.stop(true);
    return { ...r, asked };
  };
  test("somebody's own server is refused: the questions delete and reset, so it is asked only where it lives", async () => {
    for (const info of [{ configFile: "/home/somebody/.config/purrbot/config.json" }, { configFile: "/somewhere/else.json" }, {}, null, undefined]) {
      const r = await running(info);
      expect([r.code, r.asked]).toEqual([2, ["GET /api/info"]]);
      expect(r.err).toContain("nothing was asked of it");
    }
  });
  test("the homes' folder is named by its real path, also one that is not there yet; too long a path is refused", async () => {
    const dir = mkdtempSync(join(tmpdir(), "contract-"));
    try {
      mkdirSync(join(dir, "there"));
      symlinkSync(join(dir, "there"), join(dir, "link"));
      const { out } = await bun(["-e", 'console.log((await import("./scripts/contract/paths")).WORLDS)'], { CONTRACT_TMP: join(dir, "link", "a", "b") });
      expect(out.trim()).toBe(join(realpathSync(join(dir, "there")), "a", "b"));
      const long = await bun(["scripts/contract/index.ts", "check", "bun"], { CONTRACT_TMP: join(dir, "x".repeat(60)) });
      expect([long.code, long.out]).toEqual([2, ""]);
      expect(long.err).toContain("CONTRACT_TMP=/var/tmp/contract bun scripts/contract check bun");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
  test("no homes inside somebody's git repository: a turn in a plain folder would work, and write, at its root", async () => {
    const dir = mkdtempSync("/tmp/contract-");
    try {
      mkdirSync(join(dir, ".git"));
      const r = await bun(["scripts/contract/index.ts", "check", "bun"], { CONTRACT_TMP: join(dir, "a", "b") });
      expect([r.code, r.out, readdirSync(dir)]).toEqual([2, "", [".git"]]);
      expect(r.err).toContain(`inside a git repository (${realpathSync(dir)})`);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
  test("our options may stand behind the command, which keeps its own; a server that does not start is told once", async () => {
    const dies = [process.execPath, "-e", "console.error('no such luck'); process.exit(3)"];
    const some = await run("check", ...dies, "--smol", "--group", "rooms", "--json");
    const said = JSON.parse(some.out) as { target: string; same: boolean; groups: { name: string; failed: string }[] };
    expect([some.code, said.same, said.groups.map((g) => g.name), said.target.endsWith("process.exit(3) --smol")]).toEqual([1, false, ["rooms"], true]);
    expect(said.groups[0].failed).toContain("ended with 3 before it answered:\nno such luck");
    const all = await run("check", ...dies);
    expect([all.code, all.out.split("no such luck\n").length - 1, all.out]).toEqual([1, 1, expect.stringContaining(`${groups.length} groups did not run`)]);
    const own = JSON.parse((await run("check", "--group", "rooms", "--json", "--", ...dies, "--brief")).out) as typeof said;
    expect(own.target.endsWith("--brief")).toBe(true);
  });
  test("a name that fits nothing is an error, not a check that passed", async () => {
    for (const args of [["--only", "rooms/no-such-case"], ["--only", "no-such-case"], ["--group", "no-such-group"], ["--group", "rooms,no-such-group"]]) {
      const r = await run("check", "bun", ...args);
      expect([args, r.code, r.out]).toEqual([args, 2, ""]);
      expect(r.err).toContain("bun scripts/contract list");
    }
  });
});

describe("servers that misbehave", () => {
  /** a server that starts, and does this when it is asked for the room 0a0b0c01 (the fourth question of the group) */
  const stub = (does: string) => [process.execPath, "-e", `Bun.serve({ hostname: "127.0.0.1", port: Number(process.env.PURRBOT_PORT), idleTimeout: 0, fetch: (r) => (r.url.endsWith("/0a0b0c01") ? (${does}) : Response.json({})) })`];
  test("one that dies: how it ended, its last words, and what was asked before", async () => {
    const r = await run("check", "--group", "rooms", "--", ...stub('console.error("made-up panic"), process.exit(101)'));
    expect(r.code).toBe(1);
    for (const say of ["the server ended with exit code 101: GET /api/rooms/0a0b0c01 got no answer", "the server's log: made-up panic", "1 group did not finish · 3 cases"]) expect(r.out).toContain(say);
  });
  test("one that hangs is not asked for hours: three questions, then the rest is left", async () => {
    const hangs = stub("new Promise(() => {})").map((x) => x.replace('.endsWith("/0a0b0c01")', '.includes("/api/rooms")'));
    const r = await bun(["scripts/contract/index.ts", "check", "--group", "rooms", "--", ...hangs], { CONTRACT_ANSWER_MS: "200" });
    // the whole output when it is not so: once on a CI runner this was false after 89 ms, and nothing said why
    expect([r.code, r.out]).toEqual([1, expect.stringContaining("1 group did not finish · 2 cases")]);
    expect(r.out).toContain("GET /api/rooms?workspace=nobody got no answer: The operation timed out.");
  });
  test("one that starts and never answers: its own words, not a missing file's", async () => {
    const r = await bun(["scripts/contract/index.ts", "check", "--group", "rooms", "--", process.execPath, "-e", "console.log('still thinking'); setInterval(() => {}, 1000)"], { CONTRACT_START_MS: "700" });
    expect([r.code, /does not answer on http:\/\/127\.0\.0\.1:\d+ after 0\.7 s \(the port is in PURRBOT_PORT\):\n +still thinking\n/.test(r.out), r.out.includes("1 group did not run")]).toEqual([1, true, true]);
  });
  test("serve, stopped while its server is still starting, leaves none behind", async () => {
    const dir = mkdtempSync("/tmp/contract-"), file = join(dir, "pid");
    const p = Bun.spawn([process.execPath, "scripts/contract/index.ts", "serve", "--env", `PID_FILE=${file}`, "--", process.execPath, "-e", "await Bun.write(process.env.PID_FILE, String(process.pid)); setInterval(() => {}, 1000)"], { cwd: ROOT, stdout: "ignore", stderr: "ignore" });
    try {
      while (!existsSync(file) || !readFileSync(file, "utf8")) await Bun.sleep(20);
      p.kill("SIGTERM");
      expect(await p.exited).toBe(143);
      await Bun.sleep(200);
      expect(() => process.kill(Number(readFileSync(file, "utf8")), 0)).toThrow("ESRCH");
    } finally {
      p.kill("SIGKILL");
      rmSync(dir, { recursive: true, force: true });
    }
  });
  test("an address that serve gave: one check at a time, and the next one when it is done", async () => {
    const p = Bun.spawn([process.execPath, "scripts/contract/index.ts", "serve", "--", ...stub("Bun.sleep(1500).then(() => Response.json({}))")], { cwd: ROOT, stdout: "pipe", stderr: "ignore" });
    try {
      const [base] = new TextDecoder().decode((await p.stdout.getReader().read()).value).split("\n");
      const first = run("check", base, "--group", "rooms");
      await Bun.sleep(900);
      const second = await run("check", base, "--group", "rooms");
      expect([second.code, /another check \(process \d+\) is asking this server/.test(second.out)]).toEqual([1, true]);
      expect((await first).out).toContain("22 cases in");
      expect((await run("check", base, "--only", "rooms/list")).out).toContain("4 cases in");
    } finally {
      p.kill("SIGTERM");
      await p.exited;
    }
  });
});

describe("the files", () => {
  const cases = groups.flatMap((g) => g.cases.map((c) => `${g.name}/${c.name}`));
  test("every case has its answer, under a name of its own", () => {
    expect(new Set(cases).size).toBe(cases.length);
    expect(cases.filter((id) => !recordedCase(id))).toEqual([]);
  });
  test("no 500 of the old backend is recorded without what is right instead", () => {
    const told = (id: string) => allowed().some((a) => "instead" in a && new RegExp(`^${a.case.split("*").map((x) => x.replace(/[.+?^${}()|[\]\\/]/g, "\\$&")).join(".*")}$`).test(id));
    const answers = cases.flatMap((id) => {
      const a = recordedCase(id)!.answer as Record<string, any>;
      return typeof a.status === "number" ? [[id, a.status] as const] : Object.entries(a).map(([k, v]) => [`${id}#${k}`, v?.status] as const);
    });
    expect(answers.filter(([, s]) => s === 500).length).toBeGreaterThan(15);
    expect(answers.filter(([id, s]) => s === 500 && !told(id) && !told(id.split("#")[0])).map(([id]) => id)).toEqual([]);
  });
  test("every wanted difference is about a case that is there, and says why", () => {
    for (const a of allowed()) {
      const re = new RegExp(`^${a.case.split("#")[0].split("*").map((x) => x.replace(/[/]/g, "\\/")).join(".*")}$`);
      expect([a.case, cases.some((c) => re.test(c)), a.why.length > 20]).toEqual([a.case, true, true]);
    }
  });
  test("no difference is wanted that is recorded by now: the row would hide the next one", () => {
    // a case, or each row of a table, with what is recorded for it
    const answers = cases.flatMap((id) => { const a = recordedCase(id)!.answer as Record<string, any>; return [[id, a] as const, ...(a.status === undefined ? Object.entries(a).map(([k, v]) => [`${id}#${k}`, v] as const) : [])]; });
    const over = allowed().filter((a) => {
      const was = "instead" in a && !a.at?.includes("*") ? answers.filter(([id]) => id.includes("#") === a.case.includes("#") && fits(a.case, id)).map(([, v]) => valueAt(v, a.at ?? "")) : [];
      return was.length && was.every((v) => !compare(v, a.instead).length);
    });
    expect(over.map((a) => `${a.case} ${a.at ?? ""}`)).toEqual([]);
  });
  test("a request finds its route", () => {
    expect(routeOf("GET", "/api/sessions/table?limit=1")).toBe("GET /api/sessions/table");
    expect(routeOf("HEAD", "/api/sessions/{chat}")).toBe("GET /api/sessions/:id");
    expect(routeOf("POST", "/api/workspaces/demo/bots/a/wake")).toBe("* /api/workspaces/:ws/bots/:bot/:act");
    expect(routeOf("PUT", "/api/info")).toBe("* /api/*");
    expect(routes().length).toBeGreaterThan(150);
  });
});

// The contract's own tools: marks, differences, what counts as wanted or missing. (The recorded answers are checked by
// `bun scripts/contract check`, which starts servers; nothing here does.)
import { describe, expect, test } from "bun:test";
import { groups } from "../../scripts/contract/cases/index";
import { compare, lines } from "../../scripts/contract/diff";
import { allowed, recordedCase, results } from "../../scripts/contract/golden";
import { contentType, Marks, mask, tidy } from "../../scripts/contract/marks";
import { routeOf, routes } from "../../scripts/contract/routes";
import type { Case, Ran } from "../../scripts/contract/runner";

const at = { home: "/tmp/w/home", dir: "/tmp/w", port: 4790 };
const plain = { was: (s: string) => s, now: (s: string) => s, at: (s: string) => s };

describe("marks", () => {
  const m = () => { const x = new Marks(at); x.begin("new"); return x; };
  test("paths, in each way they are written", () => {
    expect(m().text("/tmp/w/home/Code")).toBe("<home>/Code");
    expect(m().text("-tmp-w-home-Code")).toBe("<home->-Code");
    expect(m().text("/tmp/w/homeless, /tmp/w/home.")).toBe("<world>/homeless, <home>.");
    expect(m().text(`?folder=${encodeURIComponent("/tmp/w/home/x")}`)).toBe("?folder=<home%>%2Fx");
    expect(m().text("http://127.0.0.1:4790/x and 4790")).toBe("http://127.0.0.1:<port>/x and 4790");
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
  test("a JSON parser's words are its own, whoever wrote it", () => {
    const say = "<what the JSON parser says>";
    for (const s of ['JSON Parse error: Expected "}"', "Unexpected end of JSON input", "expected value at line 1 column 1"]) expect(m().text(s)).toBe(say);
    expect(m().text("no such room")).toBe("no such room");
  });
  test("headers: one spelling of a type, a cookie's shape and not its value", () => {
    expect([contentType("application/json;charset=utf-8"), contentType("text/html;charset=UTF-8")]).toEqual(["application/json", "text/html; charset=utf-8"]);
    const h = new Headers({ "content-type": "application/json", "x-other": "1", etag: '"1-2-r0"' });
    h.append("set-cookie", "purrbot_user=abc; Path=/; HttpOnly");
    expect(m().headers(h)).toEqual({ "content-type": "application/json", etag: "<etag new.1>", "set-cookie": ["purrbot_user=<purrbot_user>; HttpOnly; Path=/"] });
  });
  test("mask names a place in the answer", () => {
    expect(mask({ rows: [{ a: 1, b: 2 }, { a: null }], top: [1] }, { "rows[].a": "n", top: "x" })).toEqual({ rows: [{ a: "<n>", b: 2 }, { a: null }], top: "<x>" });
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
  test("rows are matched by what they are: one that is gone is one difference", () => {
    const row = (id: string, n = 0) => ({ id, n });
    expect(compare([row("a"), row("b"), row("c")], [row("b"), row("c", 1)])).toEqual([{ at: "[id=a]", was: row("a") }, { at: "[id=c].n", was: 0, now: 1 }]);
    expect(compare([row("a"), row("b")], [row("b"), row("a")])[0].say).toBe("another order: b, a");
  });
  test("a long text is shown where it parts", () => {
    const long = "x".repeat(300);
    expect(lines({ at: "body.text", was: `${long}yes`, now: `${long}no` }, plain)).toEqual(["body.text", `- "…${"x".repeat(20)}yes"`, `+ "…${"x".repeat(20)}no"`]);
  });
});

describe("a result", () => {
  const ran = (id: string, answer: unknown): Ran => ({ case: { kind: "one", name: id.split("/")[1] } as Case, route: ["GET /x"], recorded: { case: id, answer }, ms: 1, leaks: [] });
  const state = (id: string, answer: unknown) => results(ran(id, answer))[0].state;
  const was = (id: string) => structuredClone(recordedCase(id)!.answer) as Record<string, any>;
  test("the recorded answer is ok, another one differs", () => {
    expect(state("rooms/one", was("rooms/one"))).toBe("ok");
    expect(state("rooms/one", { ...was("rooms/one"), status: 201 })).toBe("differs");
  });
  test("a route that is not there is missing; one that says no such room is not", () => {
    for (const a of [{ status: 501 }, { status: 404, body: { error: "not found" } }]) expect(state("rooms/one", a)).toBe("missing");
    expect(state("rooms/one", { status: 404, body: { error: "no such room" } })).toBe("differs");
  });
  test("another status says it in one line, wherever it stands", () => {
    const now = was("data/import");
    now["the new room"] = { status: 500, body: { error: "no" } };
    const [r] = results(ran("data/import", now));
    expect([r.state, r.differences]).toEqual(["differs", [{ at: '["the new room"]', say: 'status 200 was recorded, 500 came with {"error":"no"}' }]]);
  });
  test("a wanted difference is allowed, and only that one", () => {
    const right = { ...was("shell/origin-null"), status: 403, body: { error: "origin not allowed" } };
    expect(state("shell/origin-null", right)).toBe("allowed");
    expect(state("shell/origin-null", { ...right, status: 200 })).toBe("differs");
  });
});

describe("the files", () => {
  const cases = groups.flatMap((g) => g.cases.map((c) => `${g.name}/${c.name}`));
  test("every case has its answer, under a name of its own", () => {
    expect(new Set(cases).size).toBe(cases.length);
    expect(cases.filter((id) => !recordedCase(id))).toEqual([]);
  });
  test("every wanted difference is about a case that is there, and says why", () => {
    for (const a of allowed()) {
      const re = new RegExp(`^${a.case.split("#")[0].split("*").map((x) => x.replace(/[/]/g, "\\/")).join(".*")}$`);
      expect([a.case, cases.some((c) => re.test(c)), a.why.length > 20]).toEqual([a.case, true, true]);
    }
  });
  test("a request finds its route", () => {
    expect(routeOf("GET", "/api/sessions/table?limit=1")).toBe("GET /api/sessions/table");
    expect(routeOf("HEAD", "/api/sessions/{chat}")).toBe("GET /api/sessions/:id");
    expect(routeOf("POST", "/api/workspaces/demo/bots/a/wake")).toBe("* /api/workspaces/:ws/bots/:bot/:act");
    expect(routeOf("PUT", "/api/info")).toBe("* /api/*");
    expect(routes().length).toBeGreaterThan(150);
  });
});

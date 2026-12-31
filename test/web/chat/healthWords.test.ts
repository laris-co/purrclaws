import { expect, test } from "bun:test";
import type { SessionHealth } from "../../../web/src/lib/api";
import { healthRows, turnFailed, whyOf } from "../../../web/src/chat/healthWords";

const c = (key: string, level: string, text = "", vars?: Record<string, string>) => ({ key, level, text, vars, from: "transcript", proof: "the line" });
const rows = (...checks: SessionHealth["checks"]) => healthRows({ level: "bad", checks, at: "" });

test("what is wrong stands first, the worst before the rest", () => {
  const r = rows(c("quota", "ok"), c("login", "ok"), c("context", "warn", "", { pct: "78" }), c("menu", "bad", "", { question: "Run rm -r build?" }));
  expect(r.map((x) => [x.key, x.level])).toEqual([["menu", "bad"], ["context", "warn"], ["quota", "ok"], ["login", "ok"]]);
  expect(r[0]).toMatchObject({ name: "It asks you something", say: "Run rm -r build?" });
  expect(r[1].say).toBe("78% of what the model can read is used.");
  expect(r[2].todo).toBeUndefined();
});

test("a used up plan says when it opens again", () => {
  const say = (kind: string) => rows(c("quota", "bad", "", { kind, resets: "2026-12-31 01:14:35" }))[0].say;
  expect(say("5-hour")).toBe("The key reached the limit for 5 hours. It opens again at 2026-12-31 01:14:35.");
  expect(say("7-day")).toContain("the limit for 7 days");
  expect(say("weekly/monthly")).toContain("the limit of the week or the month");
  expect(say("something new")).toContain("its limit (something new)");
});

test("every other reason has words and a way out", () => {
  for (const [key, vars] of [["quota", { kind: "balance" }], ["quota", { kind: "plan" }], ["quota", { kind: "rate" }], ["quota", {}], ["login", {}], ["model", {}], ["context", {}], ["stalled", { min: "7" }]] as [string, Record<string, string>][]) {
    const [r] = rows(c(key, "bad", "as the server says it", vars));
    expect(r.name && r.say && r.todo, `${key} ${JSON.stringify(vars)}`).toBeTruthy();
    expect(r.name).not.toBe(key);
  }
  // a check this page does not know yet keeps the server's words
  expect(rows(c("new-one", "bad", "as the server says it"))[0]).toMatchObject({ name: "new-one", say: "as the server says it" });
});

test("a failed last turn is what asks why, and the worst reason is said under it", () => {
  expect(turnFailed({ messages: [{}, { failed: true }] })).toBe(true);
  expect(turnFailed({ messages: [{ failed: true }, {}] })).toBe(false); // answered since
  expect(turnFailed({ messages: [] })).toBe(false);
  expect(turnFailed(null)).toBe(false);
  expect(whyOf(rows(c("quota", "ok"), c("context", "warn", "", { pct: "78" }), c("login", "bad")))?.key).toBe("login");
  expect(whyOf(rows(c("quota", "ok")))).toBeUndefined();
});

// Stop of a turn the page reads: asked again while the server does not know the turn yet, and never of the turn that came
// after it in the same session.
import { afterEach, expect, test } from "bun:test";
import { stopReading } from "../../../web/src/lib/api";

const real = globalThis.fetch;
afterEach(() => void (globalThis.fetch = real));

const server = (answers: boolean[]) => {
  const asked: unknown[] = [];
  globalThis.fetch = (async (_: unknown, init?: RequestInit) => {
    asked.push(JSON.parse(String(init?.body)));
    return Response.json({ stopped: answers[asked.length - 1] ?? false });
  }) as typeof fetch;
  return asked;
};

test("asked again by the turn's id alone: the session may be another turn's by then", async () => {
  const asked = server([false, false, true]);
  await stopReading({ turnId: "t1", sessionId: "s1" }, null);
  expect(asked).toEqual([{ turnId: "t1", sessionId: "s1" }, { turnId: "t1" }, { turnId: "t1" }]);
});

test("without a turn id the session is asked once", async () => {
  const asked = server([false]);
  await stopReading({ sessionId: "s1" }, null);
  expect(asked).toEqual([{ sessionId: "s1" }]);
});

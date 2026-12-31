import { expect, test } from "bun:test";
import { type Item, waitsFor } from "../../../web/src/lib/transcript";

const card = (state: "waiting" | "allowed", forAdmin?: boolean): Item => ({ kind: "approval", id: "a", tool: "Write", input: {}, state, forAdmin });
const running = { label: "Running Write", since: 5 };

test("a turn that waits for a person does not say it is running", () => {
  expect(waitsFor([card("waiting")], running)).toEqual({ label: "Waiting for your OK", since: 5 });
  expect(waitsFor([card("waiting", true)], running)?.label).toBe("Waiting for an admin's OK");
  expect(waitsFor([card("allowed")], running)).toBe(running);
});

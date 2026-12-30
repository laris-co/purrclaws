// A permission card is not in the transcript: it is put beside it, and must come and go when nothing else changes.
import { describe, expect, test } from "bun:test";
import { type Item, withCards } from "../../../web/src/lib/transcript";

const card = (id: string, state: "waiting" | "allowed" = "waiting") => ({ kind: "approval" as const, id, tool: "Write", input: {}, state });
const talk: Item[] = [{ kind: "user", id: "u", text: "write it" }, { kind: "tool", id: "t", name: "Write", input: {} }];

describe("cards beside a transcript", () => {
  test("a card that came after the last line is shown", () => {
    expect(withCards(talk, [card("a")]).map((x) => x.id)).toEqual(["u", "t", "a"]);
  });
  test("one that is shown already is not shown twice, and nothing is drawn again", () => {
    const shown = withCards(talk, [card("a")]);
    expect(withCards(shown, [card("a")])).toBe(shown);
  });
  test("one that was answered in another window goes; one answered here stays as it is", () => {
    const shown = [...talk, card("a"), card("b", "allowed")];
    expect(withCards(shown, [card("c")]).map((x) => x.id)).toEqual(["u", "t", "b", "c"]);
  });
});

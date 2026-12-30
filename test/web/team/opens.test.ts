// Which members get the herdr buttons on the Team page (team/shared.tsx opens): the server's word, and before its first
// answer the member's engine, so a page that was just loaded never offers to open a thClaws or omp member.
import { expect, test } from "bun:test";
import { opens } from "../../../web/src/team/shared";

const live = (canOpen: boolean) => ({ canOpen }) as Parameters<typeof opens>[1];
test("only Claude Code lives in a pane", () => {
  expect(opens({ engine: "thclaws" })).toBe(false);
  expect(opens({ engine: "omp" })).toBe(false);
  expect(opens({ engine: "cli" })).toBe(true);
  expect(opens({})).toBe(true);
  expect(opens({}, live(false))).toBe(false);
  expect(opens({ engine: "omp" }, live(true))).toBe(true); // it lives on another machine, whose server decides
});

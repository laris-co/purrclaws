// What a chat shows of omp's own session file (engines/omp.ts ompToSdk): an answer that failed is empty there but for its reason
import { expect, test } from "bun:test";
import { ompToSdk } from "../../../server/engines/omp";

test("an answer that failed says why; one with words, or none and no reason, stays as it is", () => {
  const said = (m: object) => ompToSdk({ role: "assistant", ...m })?.message.content;
  expect(said({ content: [], errorMessage: "401 token expired or incorrect" })).toEqual([{ type: "text", text: "401 token expired or incorrect" }]);
  expect(said({ content: [{ type: "text", text: "half an answer" }], errorMessage: "connection lost" })).toEqual([{ type: "text", text: "half an answer" }]);
  expect(said({ content: [] })).toEqual([]);
});

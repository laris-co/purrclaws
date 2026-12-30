// What a member's card says: its job in two languages on two lines, and its model as short as a chip has room for.
import { expect, test } from "bun:test";
import { shortModel } from "../../../web/src/lib/engines";
import { jobLines } from "../../../web/src/team/shared";

test("a role in two languages is two lines, English first on an English page", () => {
  expect(jobLines("Reviews the work · ตรวจงาน")).toEqual(["Reviews the work", "ตรวจงาน"]);
  expect(jobLines("Fact checker")).toEqual(["Fact checker"]);
  expect(jobLines(" · ")).toEqual([]);
  expect(jobLines(undefined)).toEqual([]);
});

test("a model without its provider and its thinking level", () => {
  expect(shortModel("zai/glm-5.4:high")).toBe("glm-5.4");
  expect(shortModel("sonnet")).toBe("sonnet");
});

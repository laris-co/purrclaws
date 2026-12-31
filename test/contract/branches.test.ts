import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { instrument, report } from "../../scripts/contract/branches";

test("the counted copy does the same, and says which branches ran", async () => {
  const dir = mkdtempSync(join(tmpdir(), "branches-test-"));
  const source = `export function f(a: number) {
  if (a > 1) return "big";
  else if (a < 0) return "negative";
  const word = a ? "one" : "none";
  switch (word) {
    case "one":
      return word;
  }
  try { if (a === 0) throw new Error("x"); } catch { return ({ word }).word; }
  return [1].map((n) => ({ n }))[0];
}`;
  const spots: Parameters<typeof report>[0] = [];
  writeFileSync(join(dir, "f.ts"), instrument("f.ts", source, spots, join(dir, "hits")));
  const { f } = await import(join(dir, "f.ts"));
  expect([f(2), f(1), f(0)]).toEqual(["big", "one", "none"]);
  const hit = new Set(readFileSync(join(dir, "hits"), "utf8").trim().split("\n").map(Number));
  const never = spots.filter((_, i) => !hit.has(i)).map((s) => `${s.line} ${s.kind}`);
  // nothing asked for a negative number, and the map at the end was never reached
  expect(never).toEqual(["3 if", "10 function"]);
  expect(report(spots, hit)).toContain(`**2 of ${spots.length} branches have no case**`);
});

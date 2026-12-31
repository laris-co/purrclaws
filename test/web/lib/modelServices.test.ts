import { describe, expect, test } from "bun:test";
import { modelInALine, saysTheSame } from "../../../web/src/lib/engines";
import { idFor, MAKERS, size } from "../../../web/src/lib/modelServices";

describe("a model service", () => {
  test("gets a short name that nobody has yet", () => {
    expect(idFor("The box upstairs", [])).toBe("the-box-upstairs");
    expect(idFor("Ollama", ["ollama", "ollama-2"])).toBe("ollama-3");
    // a name without a letter the server takes, and one that means something else already
    expect([idFor("เครื่องชั้นบน", []), idFor("  ", []), idFor("Claude", ["claude"])]).toEqual(["own", "own", "claude-2"]);
    for (const name of ["x".repeat(80), "a-".repeat(30), "Größe & Co."]) expect(idFor(name, [])).toMatch(/^[a-z0-9][a-z0-9-]{0,30}$/);
  });
  test("of a known maker needs its key only", () => {
    expect(MAKERS.map((m) => new URL(m.baseUrl).host)).toEqual(["api.anthropic.com", "api.openai.com"]);
  });
  test("says a model's size as people do", () => {
    expect([size(1_000_000), size(262_144), size(8192)]).toEqual(["1M", "262k", "8k"]);
  });
  test("has models whose whole name is told once", () => {
    expect([saysTheSame("up/qwen3-8b", "qwen3-8b"), saysTheSame("up/Qwen/Qwen3-8B", "Qwen/Qwen3-8B"), saysTheSame("zai/glm-5.4", "GLM-5.4")]).toEqual([true, true, false]);
    expect([modelInALine({ value: "up/qwen3-8b", displayName: "qwen3-8b" }), modelInALine({ value: "zai/glm-5.4", displayName: "GLM-5.4" })]).toEqual(["up/qwen3-8b", "GLM-5.4 · zai/glm-5.4"]);
  });
});

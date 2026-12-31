// What the page says of an engine (web/src/lib/engines.ts): its name, its state in words, the program behind "resume".
import { expect, test } from "bun:test";
import { defaultEngine, engineChoices, engineLabel, engineModelKey, engineProgram, engineStatus, goesTo } from "../../../web/src/lib/engines";
import type { EngineView } from "../../../web/src/lib/api";

const e = (over: Partial<EngineView>): EngineView => ({ id: "x", label: "X", kind: "builtin", ready: true, ownModel: true, ...over });

test("a state in words: ready, or the engine's own sentence about what it lacks", () => {
  expect(engineStatus(e({}))).toBe("ready");
  expect(engineStatus(e({ kind: "plugin", status: "on" }))).toBe("ready");
  expect(engineStatus(e({ status: "thclaws 0.162.0" }))).toBe("thclaws 0.162.0");
  expect(engineStatus(e({ ready: false, status: "no GLM key" }))).toBe("no GLM key");
  expect(engineStatus(e({ ready: false, status: "starting", on: true }))).toBe("starting…");
  expect(engineStatus(e({ ready: false, status: "off", on: false }))).toBe("off: turn it on in Settings → Engines");
  expect(engineStatus(e({ ready: false }))).toBe("not ready");
});

test("names, before the server's list is here too", () => {
  expect(engineLabel([], "thclaws")).toBe("thClaws");
  expect(engineLabel([e({ id: "omp", label: "omp" })], "omp")).toBe("omp");
  expect(defaultEngine([])).toBe("thclaws");
  expect(defaultEngine([e({ id: "omp", default: true })])).toBe("omp");
  expect(defaultEngine([e({ id: "omp", default: true })], "thclaws")).toBe("thclaws");
});

test("a picker keeps the folder's own choice when that plugin is off", () => {
  const off = e({ id: "gem", kind: "plugin", on: false, ready: false });
  expect(engineChoices([e({}), off])).toHaveLength(1);
  expect(engineChoices([e({}), off], "gem")).toHaveLength(2);
  // one of ours that is switched off is not offered either
  expect(engineChoices([e({}), e({ id: "omp", on: false, ready: false })])).toHaveLength(1);
});

test("where a model is kept, and what resumes a session", () => {
  expect([engineModelKey("thclaws"), engineModelKey("omp", "oracle:neo-oracle")]).toEqual(["thclaws:*", "omp:oracle:neo-oracle"]);
  expect(["thclaws", "omp", "gem"].map(engineProgram)).toEqual(["thclaws", "omp", null]);
});

test("where a turn went: a host, or nothing when the server could not tell", () => {
  expect(goesTo("api.z.ai (Z.ai)")).toBe("api.z.ai");
  expect(goesTo("groq (the engine's own provider)")).toBe("groq");
  expect([goesTo("?"), goesTo("the engine's own provider"), goesTo(null)]).toEqual([null, null, null]);
});

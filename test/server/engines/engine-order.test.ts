// Which engine and which model a turn gets when several places name one (engines/registry.ts): the turn, its session, the
// team member, the folder, Settings. Its own data folder; a stand-in Claude Code that is never run.
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { engineOf, engineProblem, memberEngine, memberModel } from "../../../server/engines/registry";
import { writeConfig } from "../../../server/workspaces/config";

const had = { data: process.env.PURRBOT_DATA_DIR, claude: process.env.PURRBOT_CLAUDE, dirs: process.env.PURRBOT_PLUGIN_DIRS, engine: process.env.PURRBOT_ENGINE };
const back = (k: string, v: string | undefined) => (v === undefined ? delete process.env[k] : (process.env[k] = v));
beforeAll(() => {
  process.env.PURRBOT_DATA_DIR = mkdtempSync(join(tmpdir(), "purr-order-"));
  process.env.PURRBOT_CLAUDE = process.execPath;
  delete process.env.PURRBOT_PLUGIN_DIRS;
  delete process.env.PURRBOT_ENGINE;
});
afterAll(() => (back("PURRBOT_DATA_DIR", had.data), back("PURRBOT_CLAUDE", had.claude), back("PURRBOT_PLUGIN_DIRS", had.dirs), back("PURRBOT_ENGINE", had.engine)));

describe("the engine of a turn", () => {
  test("the turn, then its session, the member, the folder, Settings, and thClaws when nobody says", () => {
    writeConfig({ engine: "pool" });
    const all = { turn: "a", session: "b", member: "c", folder: "d" };
    expect(engineOf(all)).toBe("a");
    expect(engineOf({ ...all, turn: undefined })).toBe("b");
    expect(engineOf({ ...all, turn: null, session: undefined })).toBe("c");
    expect(engineOf({ member: "c", folder: "d" })).toBe("c");
    expect(engineOf({ turn: "", folder: "d" })).toBe("d");
    expect(engineOf({})).toBe("pool");
    writeConfig({});
    expect(engineOf({})).toBe("thclaws");
  });

  test("a member's engine goes before its sleep:, and sleep: means Claude Code only where there is one", () => {
    expect(memberEngine({ engine: "omp", sleep: "adhoc" })).toBe("omp");
    expect(memberEngine({ sleep: "adhoc" })).toBe("cli");
    expect(memberEngine({ sleep: "short" })).toBe("pool");
    expect(memberEngine({})).toBeUndefined();
    expect(memberEngine(null)).toBeUndefined();
    const path = process.env.PATH;
    delete process.env.PURRBOT_CLAUDE;
    process.env.PATH = tmpdir(); // no claude in here
    expect(memberEngine({ sleep: "adhoc" })).toBeUndefined();
    Object.assign(process.env, { PURRBOT_CLAUDE: process.execPath, PATH: path });
  });

  test("a member's model goes with its own engine only, and only when it is a name that engine knows", () => {
    const m = { engine: "omp", model: "zai/glm-test" };
    expect(memberModel(m, "omp")).toBe("zai/glm-test");
    expect(memberModel(m, "cli")).toBeUndefined();
    expect(memberModel({ model: "zai/glm-test" }, "omp")).toBe("zai/glm-test");
    expect(memberModel({ model: "sonnet" }, "omp")).toBeUndefined();
    expect(memberModel({ model: "sonnet" }, "pool")).toBe("sonnet");
    expect(memberModel({ engine: "omp" }, "omp")).toBeUndefined();
    expect(memberModel(undefined, "omp")).toBeUndefined();
  });

  test("a name nobody knows is said with the list of the ones this server has", () => {
    expect(engineProblem("thclaws")).toBeNull();
    expect(engineProblem("omp")).toBeNull();
    expect(engineProblem(undefined)).toBeNull();
    expect(engineProblem("")).toBeNull();
    expect(engineProblem("gpt")).toBe('engine "gpt" is not one of: thclaws, omp, cli, pool, oneshot');
    expect(engineProblem(7)).toStartWith('engine "7" is not one of: ');
  });
});

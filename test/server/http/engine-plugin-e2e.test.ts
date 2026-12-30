// An engine plugin end to end, on a whole test server (test-server.ts: own port and data): purrbot's own thClaws
// plugin (plugins/thclaws) with a stand-in thclaws (test/fixtures/fake-thclaws.ts). The plugin is on from the start;
// turned off it stays listed and a turn on it is refused, and on again a turn runs on it, is kept by purrbot (sessions list, history),
// continues on the same engine with thclaws's own session, and stays out of Claude-only places (herdr, terminal, fork).
import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { startServer } from "./test-server";
// 20 s a test, set here at the top: see test-server.ts for why a file that starts a test server needs it
setDefaultTimeout(20_000);

const ROOT = join(import.meta.dir, "..", "..", "..");
let s: Awaited<ReturnType<typeof startServer>>;
// the folder the turns run in, and the stand-in's log of what it was given
const tmp = realpathSync(mkdtempSync(join(tmpdir(), "purr-engine-e2e-")));
const cwd = join(tmp, "thc");
const log = join(tmp, "thclaws.log");
mkdirSync(cwd);
type Ev = { type: string; [k: string]: any };
const events = (text: string): Ev[] =>
  text
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l));
const runs = () =>
  readFileSync(log, "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l) as { args: string[]; prompt: string; cwd: string; zai: string | null });

beforeAll(async () => {
  s = await startServer({
    PURRBOT_PLUGIN_DIRS: join(ROOT, "plugins"),
    THCLAWS_BIN: join(ROOT, "test", "fixtures", "fake-thclaws.ts"),
    FAKE_THCLAWS_LOG: log,
  });
}, 30_000);
afterAll(async () => {
  await s?.stop();
});

describe("an engine plugin", () => {
  const thclaws = async () => (await s.call("GET", "/api/engines")).body.find((e: { id: string }) => e.id === "thclaws");
  test("GET /api/engines: the default first, then thClaws, omp and the rest; a plugin that is off stays listed", async () => {
    const r = await s.call("GET", "/api/engines");
    expect(r.status).toBe(200);
    expect(r.body.map((e: { id: string }) => e.id)).toEqual(["cli", "thclaws", "omp", "pool", "oneshot"]);
    expect((await s.call("PUT", "/api/plugin-library/thclaws", { on: false })).status).toBe(200);
    expect(await thclaws()).toMatchObject({ id: "thclaws", label: "thClaws", kind: "plugin", ready: false, ownModel: true, on: false });
  });

  test("a turn on it while it is off is refused, never answered by Claude", async () => {
    const r = await s.call("POST", "/api/turn", { prompt: "hi", cwd, engine: "thclaws" });
    expect(r.status).toBe(409);
    expect(r.body.error).toContain("engine thClaws is off");
  });

  test("on: ready, with its models from the plugin", async () => {
    expect((await s.call("PUT", "/api/plugin-library/thclaws", { on: true })).status).toBe(200);
    let ready = false;
    for (let i = 0; i < 80 && !ready; i++) {
      ready = (await thclaws())?.ready === true;
      if (!ready) await Bun.sleep(100);
    }
    expect(ready).toBe(true);
    const e = await thclaws();
    expect(e.status).toContain("thclaws 0.0.0-fake");
    // no catalogue in the test HOME: the one model a turn runs on anyway, not an error and not an empty picker
    const m = await s.call("GET", "/api/engines/thclaws/models");
    expect(m.status).toBe(200);
    expect(m.body).toEqual([{ value: "zai/glm-5.4", displayName: "GLM-5.4", description: "Z.ai" }]);
    expect((await s.call("GET", "/api/engines/nope/models")).status).toBe(404);
  }, 20_000);

  let session = "";
  let firstModel = "";
  test("a turn runs on it: init, the tool, the answer, a result", async () => {
    const r = await s.call("POST", "/api/turn", { prompt: "hello thclaws", cwd, engine: "thclaws", permissionMode: "acceptEdits" });
    expect(r.status).toBe(200);
    const ev = events(r.text);
    const init = ev.find((e) => e.type === "init")!;
    session = init.sessionId;
    firstModel = init.model;
    expect(session).toMatch(/^[0-9a-f-]{36}$/);
    // the model the agent named when the session opened, never the engine's label
    expect(firstModel).toBeTruthy();
    expect(firstModel).not.toBe("thClaws");
    expect(init.claudeCode).toBe("thClaws acp");
    expect(ev.filter((e) => e.type === "delta").map((e) => e.text).join("")).toBe("สวัสดี first: hello thclaws\n");
    const tool = ev.find((e) => e.type === "assistant" && e.blocks.some((b: Ev) => b.type === "tool_use"));
    expect(tool?.blocks.find((b: Ev) => b.type === "tool_use")).toMatchObject({ name: "Ls" });
    expect(ev.at(-1)).toMatchObject({ type: "result", isError: false, sessionId: session });
    const [run] = runs();
    expect(run.prompt).toContain("hello thclaws");
    expect(run.cwd).toBe(cwd);
    // Accept edits: read and edit tools only
    expect(run.args).toEqual(["-p", "--prompt-file", "-", "--permission-mode", "auto", "--allowed-tools", "Read,Ls,Glob,Grep,TodoWrite,Write,Edit"]);
  }, 30_000);

  test("purrbot keeps it: the sessions list and the history", async () => {
    const list = await s.call("GET", `/api/sessions?dir=${encodeURIComponent(cwd)}`);
    expect(list.status).toBe(200);
    const row = list.body.find((r: { sessionId: string }) => r.sessionId === session);
    expect(row).toMatchObject({ engine: "thclaws", cwd });
    const h = await s.call("GET", `/api/sessions/${session}`);
    expect(h.status).toBe(200);
    const text = JSON.stringify(h.body);
    expect(text).toContain("hello thclaws");
    expect(text).toContain("first: hello thclaws");
  });

  test("the next turn stays on thClaws (no engine named) and continues thclaws's own session", async () => {
    const r = await s.call("POST", "/api/turn", { prompt: "and again", cwd, sessionId: session });
    expect(r.status).toBe(200);
    const ev = events(r.text);
    expect(ev.find((e) => e.type === "init")?.sessionId).toBe(session);
    expect(ev.filter((e) => e.type === "delta").map((e) => e.text).join("")).toContain("again (sess-fake0001): ");
    expect(runs().at(-1)!.args).toContain("--resume");
  }, 30_000);

  // m5, 12 Dec: the second turn of a live session said "thClaws" where the first said zai/glm-5.4. The warm process
  // already had the session open, so it skipped session/resume, and nothing named the model.
  test("a warm session keeps naming its model: the one it opened with, then one a turn set", async () => {
    const modelOf = async (body: Record<string, unknown>) => {
      const r = await s.call("POST", "/api/turn", { cwd, sessionId: session, ...body });
      expect(r.status).toBe(200);
      return events(r.text).find((e) => e.type === "init")?.model;
    };
    expect(await modelOf({ prompt: "which model?" })).toBe(firstModel);
    expect(await modelOf({ prompt: "switch", model: "zai/glm-test" })).toBe("zai/glm-test");
    expect(await modelOf({ prompt: "still that one?" })).toBe("zai/glm-test");
    // and thClaws ran on it, with no model in the turn
    expect(runs().at(-1)!.args).toEqual(expect.arrayContaining(["-m", "zai/glm-test"]));
  }, 30_000);

  test("a turn that failed says why when the chat is opened again, too", async () => {
    const r = await s.call("POST", "/api/turn", { prompt: "FAIL like a missing key", cwd, engine: "thclaws" });
    const ev = events(r.text);
    const why = ev.at(-2)!.message as string;
    expect(why).toContain("no API key found for provider 'zai'");
    const failed = ev.at(-1)!.sessionId;
    expect((await s.call("GET", `/api/sessions/${failed}`)).body.map((m: Ev) => [m.role, m.blocks[0].text])).toEqual([["user", "FAIL like a missing key"], ["assistant", why]]);
    // and it is in the list, under what was asked
    const list = await s.call("GET", `/api/sessions?dir=${encodeURIComponent(cwd)}`);
    expect(list.body.find((x: { sessionId: string }) => x.sessionId === failed)?.summary).toBe("FAIL like a missing key");
  }, 30_000);

  test("Claude-only places refuse it: fork, herdr", async () => {
    const f = await s.call("POST", `/api/sessions/${session}/fork`, {});
    expect(f.status).toBe(409);
    expect(f.body.error).toContain("a thclaws session");
    const h = await s.call("POST", `/api/sessions/${session}/summon`, {});
    expect(h.status).toBe(409);
    expect(h.body.error).toContain("only Claude Code sessions run in herdr");
  });

  test("off again: the folder's next turn is refused, the session stays listed", async () => {
    expect((await s.call("PUT", "/api/plugin-library/thclaws", { on: false })).status).toBe(200);
    const r = await s.call("POST", "/api/turn", { prompt: "still there?", cwd, sessionId: session });
    expect(r.status).toBe(409);
    expect(r.body.error).toContain("engine thClaws is off");
    const list = await s.call("GET", `/api/sessions?dir=${encodeURIComponent(cwd)}`);
    expect(list.body.some((x: { sessionId: string }) => x.sessionId === session)).toBe(true);
  }, 20_000);
});

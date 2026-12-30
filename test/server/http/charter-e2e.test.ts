// A fresh install with the charter that ships (charter/), on a whole test server with a home folder of its own: the team
// is there with no click, each member answers on the engine its charter names, the page's charter calls work on the
// copy the first start made, and a restart shows a changed charter. thClaws and omp are stand-ins (test/fixtures).
import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { startServer } from "./test-server";
setDefaultTimeout(20_000); // at the top: see test-server.ts

const ROOT = join(import.meta.dir, "..", "..", "..");
const tmp = realpathSync(mkdtempSync(join(tmpdir(), "purr-charter-e2e-")));
const home = join(tmp, "home"), bin = join(tmp, "bin");
const logs = { thclaws: join(tmp, "thclaws.log"), omp: join(tmp, "omp.log") };
let s: Awaited<ReturnType<typeof startServer>>;
const boot = async () => {
  s = await startServer({
    HOME: home,
    PATH: [bin, dirname(process.execPath), "/usr/bin", "/bin"].join(":"),
    PURRBOT_DATA_DIR: join(tmp, "config"),
    PURRBOT_HOME: join(tmp, "purrbot-home"),
    PURRBOT_ENGINE: "", // purrclaws' own default: thClaws
    PURRBOT_CHARTER: join(ROOT, "charter"),
    PURRBOT_PLUGIN_DIRS: join(ROOT, "plugins"),
    THCLAWS_BIN: join(ROOT, "test", "fixtures", "fake-thclaws.ts"),
    FAKE_THCLAWS_LOG: logs.thclaws,
    FAKE_OMP_LOG: logs.omp,
  });
  for (let i = 0; i < 100; i++) {
    if ((await s.call("GET", "/api/engines")).body.find((e: { id: string }) => e.id === "thclaws")?.ready) return;
    await Bun.sleep(100);
  }
  throw new Error(`thClaws did not come up: ${s.log()}`);
};
const git = (...args: string[]) => Bun.spawnSync(["git", "-C", join(home, "charter"), ...args], { stdout: "pipe" }).stdout.toString().trim();
const last = (f: string) => JSON.parse(readFileSync(f, "utf8").trim().split("\n").at(-1)!) as { cwd: string; prompt: string; model?: string | null; args?: string[] };
type Ev = { type: string; [k: string]: any };
const turn = async (body: Record<string, unknown>) => {
  const r = await s.call("POST", "/api/turn", { prompt: "who are you?", ...body });
  expect(r.status).toBe(200);
  const ev = r.text.split("\n").filter(Boolean).map((l) => JSON.parse(l) as Ev);
  expect(ev.at(-1)).toMatchObject({ type: "result", isError: false });
  return { init: ev.find((e) => e.type === "init")!, said: ev.filter((e) => e.type === "delta").map((e) => e.text).join("") };
};
const siam = { workspace: "clowder", bot: "clowder-siam" }, supha = { workspace: "clowder", bot: "clowder-supha" };
const at = (name: string) => join(home, "team", name);

beforeAll(async () => {
  for (const d of [home, bin]) mkdirSync(d, { recursive: true });
  symlinkSync(join(ROOT, "test", "fixtures", "fake-omp.ts"), join(bin, "omp"));
  await boot();
}, 40_000);
afterAll(async () => await s?.stop());

describe("a fresh install", () => {
  test("opens with the team: five members with their jobs and engines, each in a home with its soul", async () => {
    expect((await s.call("GET", "/api/workspaces")).body).toMatchObject([{ id: "local" }, { id: "clowder", name: "Clowder", bots: 5, source: { type: "charter", path: join(home, "charter") } }]);
    const ws = (await s.call("GET", "/api/workspaces/clowder")).body;
    expect(ws.bots.map((b: { name: string; engine: string }) => `${b.name} ${b.engine}`)).toEqual(["Siam thclaws", "Supha omp", "Korat thclaws", "Manee thclaws", "Konja omp"]);
    expect(ws.imported).toBeUndefined();
    for (const n of ["siam", "supha", "korat", "manee", "konja"]) expect(readFileSync(join(at(n), "CLAUDE.md"), "utf8")).toContain("You never");
    expect((await s.call("GET", "/api/info")).body.charter).toBe(join(home, "charter"));
    // nobody lives in a herdr pane: they wake for each message, and the page offers no Open
    const live = (await s.call("GET", "/api/workspaces/clowder/live")).body;
    expect(live.map((l: Ev) => l.canOpen)).toEqual([false, false, false, false, false]);
    expect((await s.call("POST", "/api/workspaces/clowder/bots/clowder-siam/wake")).body.did).toContain("answers on thClaws, one message at a time");
  });

  test("the page shows the charter's own files, with its commit and no complaint", async () => {
    const c = (await s.call("GET", "/api/workspaces/clowder/charter")).body;
    expect(c.files.map((f: { path: string }) => f.path)).toEqual(["teams/clowder.yaml", ...["siam", "supha", "korat", "manee", "konja"].map((n) => `oracles/${n}/config.yaml`)]);
    expect(c.head).toBe(`${git("log", "-1", "--format=%h %ad %s", "--date=format:%Y-%m-%d %H:%M")}`);
    expect(c.head).toContain("The team charter that came with purrclaws");
    expect(c.check).toEqual([]);
  });

  test("each member answers on its own engine, in its own folder", async () => {
    const a = await turn(siam), b = await turn(supha);
    expect([a.init.engine, b.init.engine]).toEqual(["thclaws", "omp"]);
    expect(last(logs.thclaws).cwd).toBe(at("siam"));
    expect(last(logs.omp).cwd).toBe(at("supha"));
    expect(b.said).toStartWith("omp: # Supha · Builds it");
    // its team lists the chats of both
    const rows = (await s.call("GET", "/api/sessions?limit=50")).body as Ev[];
    expect(rows.find((r) => r.sessionId === a.init.sessionId)).toMatchObject({ engine: "thclaws", tag: "purrbot:clowder:clowder-siam" });
    expect(rows.find((r) => r.sessionId === b.init.sessionId)).toMatchObject({ engine: "omp", tag: "purrbot:clowder:clowder-supha" });
  });
});

describe("the order: the turn, its session, the member, the folder, Settings", () => {
  test("a turn in a member's folder that names nobody is still that member's", async () => {
    expect((await turn({ cwd: at("supha") })).init.engine).toBe("omp");
    mkdirSync(join(home, "elsewhere"));
    expect((await turn({ cwd: join(home, "elsewhere") })).init.engine).toBe("thclaws"); // the default
  });

  test("the folder's choice does not move a member; the turn's own does; a session stays where it began", async () => {
    await s.call("PUT", "/api/prefs", { engine: { [at("siam")]: "omp", [join(home, "elsewhere")]: "omp" } });
    expect((await turn(siam)).init.engine).toBe("thclaws");
    expect((await turn({ cwd: join(home, "elsewhere") })).init.engine).toBe("omp");
    const on = await turn({ ...siam, engine: "omp" });
    expect(on.init.engine).toBe("omp");
    expect((await turn({ ...siam, sessionId: on.init.sessionId })).init.engine).toBe("omp");
  });

  test("a member changed in the app: its engine and model go into its next chat; an engine nobody has is refused", async () => {
    const put = (b: object) => s.call("PUT", "/api/workspaces/clowder/bots/clowder-manee", b);
    expect(await put({ engine: "gpt" })).toMatchObject({ status: 400, body: { error: expect.stringContaining('engine "gpt" is not one of: thclaws, omp') } });
    expect((await put({ engine: "omp", model: "zai/glm-other" })).body).toMatchObject({ engine: "omp", model: "zai/glm-other" });
    expect((await turn({ workspace: "clowder", bot: "clowder-manee" })).init.engine).toBe("omp");
    expect(last(logs.omp)).toMatchObject({ cwd: at("manee"), model: "zai/glm-other" });
    // the member's model belongs to its engine: not to a turn somebody moved to another one
    await turn({ workspace: "clowder", bot: "clowder-manee", engine: "thclaws" });
    expect(last(logs.thclaws).args).not.toContain("zai/glm-other");
  });
});

test("a room: both engines answer one question, and each answer says where it came from", async () => {
  const room = (await s.call("POST", "/api/rooms", { workspace: "clowder", members: [siam.bot, supha.bot] })).body;
  await s.call("POST", `/api/rooms/${room.id}/messages`, { text: "Who are you?" });
  let r: Ev = {} as Ev;
  for (let i = 0; i < 100; i++) {
    r = (await s.call("GET", `/api/rooms/${room.id}`)).body;
    if (r.messages.length === 3 && !r.busy) break;
    await Bun.sleep(100);
  }
  expect(r.messages.map((m: Ev) => [m.name, m.engine])).toEqual([["you", undefined], ["Siam", "thclaws"], ["Supha", "omp"]]);
});

test("Add a member: a commit on a branch of the charter, and in the team at once, in a home of its own", async () => {
  const add = (b: object) => s.call("POST", "/api/workspaces/clowder/charter/members", b);
  expect(await add({ name: "mee", engine: "gpt" })).toMatchObject({ status: 400, body: { error: expect.stringContaining("is not one of: thclaws, omp") } });
  const r = await add({ name: "mee", role: "Answers the phone", engine: "omp", soul: "You are Mee.\n\nYou never shout." });
  expect(r).toMatchObject({ status: 200, body: { inWorkspace: true, files: ["teams/clowder.yaml", "oracles/mee/config.yaml"] } });
  expect(git("show", `${r.body.branch}:oracles/mee/config.yaml`)).toEndWith("engine: omp\nenabled: true\nsoul: |\n  You are Mee.\n\n  You never shout.");
  expect(git("status", "--porcelain")).toBe(""); // the charter in use is as it was, until somebody merges the branch
  expect((await turn({ workspace: "clowder", bot: "clowder-mee" })).said).toBe("omp: # mee · Answers the phone");
  expect((await add({ name: "mee" })).status).toBe(400);
});

test("a restart shows a changed charter; what was changed in the app stays; the merged member is the same one", async () => {
  await s.stop();
  git("-c", "user.name=t", "-c", "user.email=t@example.invalid", "merge", "-q", git("branch", "--list", "purrbot/add-mee-*", "--format=%(refname:short)"));
  const file = (n: string) => join(home, "charter", "oracles", n, "config.yaml");
  const edit = (n: string, a: string, b: string) => writeFileSync(file(n), readFileSync(file(n), "utf8").replace(a, b));
  edit("korat", "engine: thclaws", "engine: omp");
  edit("korat", "with very good ears.\n\n", "with very good ears, and a new trick.\n\n");
  edit("manee", "engine: thclaws", "engine: omp\nmodel: zai/glm-charter");
  await boot();
  expect(s.log()).toContain("team charter: Clowder: 6 members on thclaws, omp; ");
  const ws = (await s.call("GET", "/api/workspaces/clowder")).body;
  const of = (id: string) => ws.bots.find((b: Ev) => b.id === `clowder-${id}`);
  expect(ws.bots).toHaveLength(6);
  expect(of("korat")).toMatchObject({ engine: "omp", soul: expect.stringContaining("a new trick") });
  expect(readFileSync(join(at("korat"), "AGENTS.md"), "utf8")).toContain("a new trick");
  expect((await turn({ workspace: "clowder", bot: "clowder-korat" })).init.engine).toBe("omp");
  expect(of("manee").model).toBe("zai/glm-other");
  expect(of("mee")).toMatchObject({ member: "mee", soul: "You are Mee.\n\nYou never shout." });
  // a mistake: the team stays, and the page says where it is
  await s.stop();
  edit("korat", "engine: omp", "engine: gpt");
  await boot();
  expect(s.log()).toContain("Clowder: not read, so the team is as it was. oracles/korat/config.yaml engine: engine \"gpt\" is not one of: ");
  expect((await s.call("GET", "/api/workspaces/clowder")).body.bots).toHaveLength(6);
  expect((await s.call("GET", "/api/workspaces/clowder/charter")).body.check).toMatchObject([{ level: "error", where: "oracles/korat/config.yaml engine" }]);
  expect(existsSync(join(home, "team", "mee", "AGENTS.md"))).toBe(true);
}, 60_000);

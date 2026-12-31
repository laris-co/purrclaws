// ask, talk and peek run end to end: the real command line against a stand-in for the server (stand-in.ts). Which folder
// a name means, which session goes on, what is printed, and how a turn that failed ends.
import { afterAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { mkdirSync, rmSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { CLI, ROOT, cli, fileOf, said, standIn, tempDir, used, user, type StandIn } from "./stand-in";
setDefaultTimeout(60_000); // every test here starts the command line

const tmp = tempDir("ask");
afterAll(() => rmSync(tmp, { recursive: true, force: true }));
// a folder, and the same folder through a link
const real = join(tmp, "real");
const link = join(tmp, "link");
mkdirSync(real);
symlinkSync(real, link);
const session = "11111111-2222-4333-8444-555555555555";
const init = { type: "init", sessionId: session, model: "test-model", claudeCode: "thClaws 0.0.0", cwd: real };
const result = (more: object = {}) => ({ type: "result", subtype: "success", isError: false, sessionId: session, ms: 5, turns: 1, costUsd: 0, denied: [], ...more });
const fine = [init, { type: "delta", text: "ok" }, result()];
const talks = { [session]: { cwd: real, modified: 5, messages: [user("hi"), said("ok")] } };

let homes = 0;
async function run(args: string[], s: StandIn = {}, config?: object) {
  const server = standIn({ talks, turn: () => fine, ...s });
  const r = await cli(args, { url: server.url, home: join(tmp, `home${++homes}`), config });
  server.stop();
  return { ...r, seen: server.seen, turns: server.seen.filter((x) => x.path === "/api/turn").map((x) => x.body) };
}

// issue #87, at a real terminal: one refused line ("this session is being written by ...") ended the whole chat
test("chat at a terminal: a line the server refuses is said, and the chat stays", async () => {
  let asked = 0;
  const server = standIn({ talks, turn: () => [init, { type: "delta", text: "the second answer" }, result()], on: (p) => (p === "/api/turn" && !asked++ ? Response.json({ error: "this session is being written by chat" }, { status: 409 }) : undefined) });
  let screen = "";
  const env = { ...process.env, HOME: join(tmp, `home${++homes}`), PURRBOT_URL: server.url, PURRBOT_DATA_DIR: join(tmp, "data"), PURRBOT_CLI_CONFIG: join(tmp, `cli${homes}.json`), NO_COLOR: "1" };
  for (const k of Object.keys(env)) if (/^(HERDR_|PURRBOT_(TOKEN|TURN|SESSION|BOT_NAME|CLI_NAME)$)/.test(k)) delete (env as Record<string, unknown>)[k];
  const p = Bun.spawn([process.execPath, CLI, "chat", real], { cwd: ROOT, env, terminal: { cols: 100, rows: 30, data: (_, d) => void (screen += new TextDecoder().decode(d)) } });
  const shows = async (words: string) => {
    for (let i = 0; i < 600 && !screen.includes(words) && p.exitCode === null; i++) await Bun.sleep(50);
    expect(screen).toContain(words);
  };
  await shows("you>");
  p.terminal!.write("first\r");
  await shows("not answered: this session is being written by chat");
  p.terminal!.write("second\r");
  await shows("the second answer");
  p.terminal!.write("/quit\r");
  expect(await p.exited).toBe(0);
  server.stop();
});

describe("ask", () => {
  // issue #87: a session begun with --engine stays on it, but the plan named the bot's engine
  test("continuing a session, the plan and the chat's first line name the session's engine, not the bot's", async () => {
    const omp = { [session]: { ...talks[session], engine: "omp" } };
    const on = (p: string) =>
      p === "/api/workspaces" ? [{ id: "local", name: "This computer" }, { id: "clowder", name: "Clowder" }] : p === "/api/workspaces/clowder" ? { id: "clowder", name: "Clowder", bots: [{ id: "siam", name: "Siam", cwd: real, engine: "thclaws" }] } : undefined;
    const r = await run(["talk", "siam", "hi"], { talks: omp, on }, { talk: {} });
    expect(r.code, r.err).toBe(0);
    expect(r.err).toContain(`${session} · engine omp ·`);
    expect(r.turns[0]).toMatchObject({ sessionId: session });
    expect("engine" in r.turns[0]).toBe(false); // still the server's choice
    const chat = await run(["chat", "siam"], { talks: omp, on }, { talk: {} });
    expect(chat.out).toContain(`${session} · engine omp ·`);
    const fresh = await run(["talk", "siam", "hi", "--new"], { talks: omp, on });
    expect(fresh.err).toContain("new session · engine thclaws ·");
  });

  test("--json: one object, with the transcript's place as the server says it", async () => {
    const r = await run(["ask", link, "hi", "--json"]);
    expect(r.code, r.err).toBe(0);
    const o = JSON.parse(r.out);
    expect(o).toMatchObject({ ok: true, reply: "ok", session, file: fileOf(session), engine: "thClaws 0.0.0", how: "new session" });
    expect(o.target.cwd).toBe(link); // asked for through the link: still that folder
    expect(r.turns).toEqual([expect.objectContaining({ prompt: "hi", cwd: link, origin: "agent", via: "cli" })]);
    expect("sessionId" in r.turns[0]).toBe(false);
  });

  test("the answer alone on stdout; the session, its file and how to go on on stderr", async () => {
    const r = await run(["ask", real, "hi"], { turn: () => [init, { type: "assistant", blocks: [{ type: "tool_use", id: "t", name: "Bash", input: { command: "ls" } }] }, ...fine.slice(1)] });
    expect(r.code, r.err).toBe(0);
    expect(r.out).toBe("ok");
    expect(r.err).toContain(`· session ${session} · thClaws 0.0.0 · test-model\n`);
    expect(r.err).toContain(`· file ${fileOf(session)}\n`);
    expect(r.err).toContain(`· continue: purrbot ask ${real} "..." --session ${session}\n`);
    expect(r.err).not.toContain("· Bash"); // hidden by default
  });

  // issue #74: the tool lines named each tool call and nothing else, so what the bot searched or ran was not seen
  test("--tools: each tool line carries a short hint of its input", async () => {
    const long = "cat " + "x".repeat(200);
    const calls = [["mcp__relic5__relic_search", { query: "พี่ปาน ว่าง", limit: 15 }], ["Bash", { command: long, description: "read" }], ["ToolSearch", {}]];
    const r = await run(["ask", real, "hi", "--tools"], { turn: () => [init, ...calls.map(([name, input], i) => ({ type: "assistant", blocks: [{ type: "tool_use", id: `t${i}`, name, input }] })), ...fine.slice(1)] });
    expect(r.err).toContain("· mcp__relic5__relic_search  พี่ปาน ว่าง\n");
    expect(r.err).toContain(`· Bash  ${long.slice(0, 80)}…\n`); // cut to 80 characters
    expect(r.err).toContain("· ToolSearch\n"); // nothing to show: the name alone
  });

  // issue #78: a tool waiting for a person looked like a frozen turn
  test("a tool that waits for a person is said, and so is the answer", async () => {
    const r = await run(["ask", real, "hi"], { turn: () => [init, { type: "approval", id: "ap1", tool: "Bash", input: { command: "ls" } }, { type: "approval_done", id: "ap1", allow: false }, ...fine.slice(1)] });
    expect(r.err).toContain("· waiting for approval (Bash): Allow or Deny in purrbot, or ask again with --skip\n");
    expect(r.err).toContain("· denied\n");
  });

  test("a member of a team, asked by name without its team; a member of another machine, asked on that machine", async () => {
    const team = (bot: object) => (p: string) =>
      p === "/api/workspaces" ? [{ id: "local", name: "This computer" }, { id: "clowder", name: "Clowder" }] : p === "/api/workspaces/clowder" ? { id: "clowder", name: "Clowder", bots: [{ id: "siam", name: "Siam", cwd: real, ...bot }] } : undefined;
    const here = await run(["ask", "siam", "hello", "--json"], { on: team({}) });
    expect(here.code, here.err).toBe(0);
    expect(here.turns[0]).toMatchObject({ workspace: "clowder", bot: "siam", cwd: real });
    const there = standIn({ talks, turn: () => fine });
    const r = await run(["ask", "siam", "hello", "--json"], { on: (p) => (p === "/api/peer" ? { local: false, url: there.url } : team({ machine: "elsewhere" })(p)) });
    there.stop();
    expect(r.code, r.err).toBe(0);
    expect(r.turns).toEqual([]); // not here
    expect(there.seen.find((x) => x.path === "/api/turn")?.body.cwd).toBe(real);
    expect(JSON.parse(r.out).target.machine).toBe("elsewhere");
  });

  test("a member with an open pane is still the member, not the folder of its pane", async () => {
    const r = await run(["ask", "siam", "hello", "--dry"], { on: (p) => (p === "/api/herdr" ? [{ sessionId: "s", pane: "w1:p1", hsession: "x", status: "idle", cwd: real, workspace: "siam" }] : p === "/api/workspaces" ? [{ id: "clowder", name: "Clowder" }] : p === "/api/workspaces/clowder" ? { id: "clowder", name: "Clowder", bots: [{ id: "siam", name: "Siam", cwd: real }] } : undefined) });
    expect(r.err).toContain('"siam" -> workspace bot Siam (clowder)');
  });

  test("no server: it says how to start one, exit 1", async () => {
    const r = await cli(["ask", real, "hi"], { url: "http://127.0.0.1:9", home: join(tmp, "nobody") });
    expect([r.code, r.out]).toEqual([1, ""]);
    expect(r.err).toContain("purrbot: no purrclaws server answers at http://127.0.0.1:9");
  });

  test("--direct is gone: a usage error, not a turn", async () => {
    const r = await run(["ask", real, "hi", "--direct"]);
    expect([r.code, r.turns.length]).toEqual([2, 0]);
  });
});

// a turn that ran and failed is no success, whatever it said before (#49)
describe("a turn that fails", () => {
  const why = "Z.ai refused the key (401): put a valid one in secrets/glm_key";
  const failing = { turn: () => [init, { type: "delta", text: "Let me" }, { type: "error", message: why }, result({ subtype: "error_during_execution", isError: true })] };

  test("--json: exit 3, ok false, the reason", async () => {
    const r = await run(["ask", real, "hi", "--json"], failing);
    expect(r.code).toBe(3);
    expect(r.err).toBe(""); // --json is quiet: the object carries it all
    expect(JSON.parse(r.out)).toMatchObject({ ok: false, error: why, subtype: "error_during_execution", reply: "Let me", session });
  });
  test("in text, --trace and --ndjson: exit 3 and the reason on stderr", async () => {
    for (const how of [[], ["--trace"], ["--ndjson"]]) {
      const r = await run(["ask", real, "hi", ...how], failing);
      expect(r.code, how.join()).toBe(3);
      expect(r.err, how.join()).toContain(why);
    }
  });
  test("one that never began is refused: exit 1", async () => {
    const r = await run(["ask", real, "hi"], { turn: () => [{ type: "error", message: "no such folder" }] });
    expect([r.code, r.err.includes("purrbot: no such folder")]).toEqual([1, true]);
    const busy = await run(["ask", real, "hi", "--no-wait", "--session", session], { on: (p) => (p === "/api/turn" ? Response.json({ error: "this session is being written by chat" }, { status: 409 }) : undefined) });
    expect([busy.code, busy.err.includes("being written by chat")]).toEqual([1, true]);
  });
  test("a session asked for by id that never began is refused too: the reason, exit 1", async () => {
    const refused = { turn: () => [{ type: "error", message: "no model key" }] };
    for (const how of [[], ["--ndjson"]]) {
      const r = await run(["ask", real, "hi", "--session", session, ...how], refused);
      expect([r.code, r.err.includes("no model key")], how.join()).toEqual([1, true]);
    }
    const json = await run(["ask", real, "hi", "--session", session, "--json"], refused);
    expect([json.code, JSON.parse(json.out)]).toEqual([1, expect.objectContaining({ ok: false, error: "no model key" })]);
  });
  test("one that somebody stopped: exit 1", async () => {
    const r = await run(["ask", real, "hi", "--json"], { turn: () => [init, result({ subtype: "error_during_execution", isError: true })] });
    expect([r.code, JSON.parse(r.out).ok]).toEqual([1, false]);
  });
  test("a wrong use: exit 2", async () => {
    const r = await run(["ask", real, "--json"]);
    expect([r.code, JSON.parse(r.out).usage]).toEqual([2, true]);
  });
});

describe("which session goes on", () => {
  test("talk: the one it remembers for that folder, while the server still has it", async () => {
    const remembered = { talk: { [`local|${link}`]: session } };
    const r = await run(["talk", link, "hi", "--dry", "--json"], {}, remembered);
    expect(JSON.parse(r.out)).toMatchObject({ dry: true, how: "continue talk session", session });
    const gone = await run(["talk", link, "hi", "--dry", "--json"], { talks: {} }, remembered);
    expect(JSON.parse(gone.out)).toMatchObject({ how: "new session", session: "" });
  });
  // #155: every turn of it failed, so there is no conversation in it
  test("--resume passes over a session that never got an answer", async () => {
    const dead = "22222222-2222-4333-8444-555555555555";
    const r = await run(["ask", real, "hi", "--resume", "--json"], { talks: { ...talks, [dead]: { cwd: real, modified: 9, messages: [user("hi"), said("401", { failed: true })] } } });
    expect(r.code, r.err).toBe(0);
    expect(r.turns[0].sessionId).toBe(session);
  });
});

describe("peek", () => {
  const at = Date.now();
  const long = { [session]: { cwd: real, modified: at, messages: [user("first", { at: at - 9000 }), used("Bash", { command: "ls" }, { at: at - 8000 }), user("second", { at: at - 7000 }), said("two\nlines", { at: at - 6000 }), said("429", { at, failed: true })] } };
  test("a folder's newest session, through the link; times of this computer", async () => {
    const r = await run(["peek", link], { talks: long });
    expect(r.code, r.err).toBe(0);
    const clock = (t: number) => new Date(t).toISOString().slice(11, 19);
    expect(r.out).toContain(`· session ${session} · thclaws · 1.2 KB · ${fileOf(session)}\n`);
    expect(r.out).toContain(`${clock(at - 9000)} USER  first\n${clock(at - 8000)}   ->  Bash {"command":"ls"}\n`);
    expect(r.out).toContain("SAY   two lines\n");
    expect(r.out).toContain("FAIL  429\n");
  });
  test("--last, --since and --json", async () => {
    const kinds = async (...how: string[]) => (JSON.parse((await run(["peek", session, "--json", ...how], { talks: long })).out).events as { kind: string }[]).map((e) => e.kind).join(" ");
    expect(await kinds("--last", "2")).toBe("SAY FAIL");
    expect(await kinds("--since", "second")).toBe("USER SAY FAIL");
    expect(await kinds()).toBe("USER -> USER SAY FAIL");
  });
  test("a session nobody knows: exit 1 with the next step", async () => {
    const r = await run(["peek", "99999999-2222-4333-8444-555555555555"]);
    expect([r.code, r.err.includes("no session 99999999"), r.err.includes("purrbot sessions lists")]).toEqual([1, true, true]);
  });
});

describe("data and flags", () => {
  const data = { on: (p: string) => (p === "/api/data/export" ? { workspaces: [] } : undefined) };
  test("data export: a file, stdout with \"-\", and a folder that cannot be written says what to type instead", async () => {
    const file = join(tmp, "backup.json");
    expect((await run(["data", "export", file], data)).code).toBe(0);
    const out = await run(["data", "export", "-"], data);
    expect([out.code, JSON.parse(out.out)]).toEqual([0, { workspaces: [] }]);
    const no = await run(["data", "export", join(tmp, "no-such-folder", "b.json")], data);
    expect([no.code, no.err]).toEqual([1, expect.stringContaining("data export - > b.json")]);
    expect(no.err).not.toContain("at /");
  });
  test("a flag that is none, without a command: exit 2, not the overview", async () => {
    const r = await run(["--nope"]);
    expect([r.code, r.err.includes("--nope")]).toEqual([2, true]);
    expect((await run(["--help"])).code).toBe(0);
  });
});

// The command line against the real server, on the contract's made-up home (scripts/contract) with the scripted engine:
// no model, no key, nothing of this machine. Which server: PURR_SERVER, the program (default target/debug/purrclaws; `bun`
// is the old one). Without a built server these tests are skipped:
//
//   cargo build -p purrclaws && bun test test/bin/real.test.ts
import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { start, type Running } from "../../scripts/contract/server";
import { answerTo } from "../../bin/cli/tail";
import { Purr } from "../../sdk";
import { cli, ROOT, tempDir } from "./stand-in";
setDefaultTimeout(60_000);

const built = join(process.env.CARGO_TARGET_DIR ?? join(ROOT, "target"), "debug", "purrclaws");
const program = process.env.PURR_SERVER ?? built;
const there = program === "bun" || existsSync(program);
if (!there) console.warn(`real.test.ts: no server at ${program}, skipped. Build it: cargo build -p purrclaws`);
// its answers come from the scripted engine, which only the Rust server has
const rust = program !== "bun";

describe.skipIf(!there || !rust)("the command line on the real server", () => {
  let server: Running;
  const tmp = tempDir("real");
  const home = join(tmp, "home");
  beforeAll(async () => {
    server = await start([resolve(program)], { name: "cli", env: { PURRCLAWS_FAKE_ENGINE: "1" } });
    await new Purr({ url: server.base }).request("PUT", "/api/config", { engine: "fake" });
  });
  afterAll(async () => {
    await server?.stop();
    rmSync(tmp, { recursive: true, force: true });
  });
  const run = (...args: string[]) => cli(args, { url: server.base, home });
  /** the same, and it went well: its JSON */
  const json = async (...args: string[]) => {
    const r = await run(...args, "--json");
    expect(r.code, `${args.join(" ")}\n${r.err}\n${r.out}`).toBe(0);
    return JSON.parse(r.out);
  };
  const said = async (...args: string[]) => {
    const r = await run(...args);
    expect(r.code, `${args.join(" ")}\n${r.err}\n${r.out}`).toBe(0);
    return r.out + r.err;
  };
  const folder = () => join(server.home, "Code/github.com/demo-org/alpha-oracle");

  test("ask: a member by name, the same session again, and what is written of it", async () => {
    const a = await json("ask", "Alpha", "hello", "--ws", "demo-team");
    expect(a).toMatchObject({ ok: true, reply: "You said: hello", how: "new session", engine: "Fake 1.0" });
    expect(a.target).toMatchObject({ kind: "workspace bot", name: "Alpha", cwd: folder() });
    // the file is the one the server names, and it is there
    expect(readFileSync(a.file, "utf8")).toContain("You said: hello");
    const b = await json("ask", folder(), "again", "--session", a.session);
    expect(b).toMatchObject({ session: a.session, reply: "You said: again" });
    const p = await json("peek", a.session);
    expect(p.events.map((e: { kind: string; text: string }) => [e.kind, e.text])).toEqual([["USER", "hello"], ["SAY", "You said: hello"], ["USER", "again"], ["SAY", "You said: again"]]);
    expect(p.events.every((e: { at: string }) => Math.abs(Date.now() - Date.parse(e.at)) < 60_000)).toBe(true);
    expect((await json("sessions", "--limit", "1"))[0].sessionId).toBe(a.session);
    expect((await json("active")).sessions[0]).toMatchObject({ session: a.session, writer: "asleep", last: { kind: "SAY", text: "You said: again" } });
    expect((await json("timings")).turns.length).toBe(2);
  });

  test("ask: a turn that fails is exit 3 with its reason; it is told in peek", async () => {
    const r = await run("ask", folder(), "please fail", "--new", "--json");
    const o = JSON.parse(r.out);
    expect([r.code, o.ok, o.error]).toEqual([3, false, "the fake engine was told to fail"]);
    expect(await said("peek", o.session)).toContain("FAIL  the fake engine was told to fail");
  });

  test("ask: a tool that asks is answered elsewhere, and --skip asks nobody", async () => {
    const asking = run("ask", folder(), "write a.txt", "--new", "--ask");
    const purr = new Purr({ url: server.base });
    for (let i = 0; i < 100; i++) {
      const [card] = await purr.approvals.list();
      if (card) {
        await purr.approvals.answer(card.id, { allow: false });
        break;
      }
      await Bun.sleep(100);
    }
    expect((await asking).err).toContain("· waiting for approval (Write)");
    const o = await json("ask", folder(), "write b.txt", "--new", "--skip");
    expect(o.steps.filter((s: { kind: string }) => s.kind === "tool").map((s: { name?: string; ok?: boolean }) => [s.name, s.ok])).toEqual([["Write", true]]);
    expect(existsSync(join(folder(), "b.txt"))).toBe(true);
  });

  test("a busy session: ask waits for it, --no-wait is refused, stop ends it; talk and chat go on with one session", async () => {
    const long = run("ask", folder(), "slow", "--new", "--json");
    let id = "";
    for (let i = 0; !id && i < 100; i++) await Bun.sleep(100), (id = (await new Purr({ url: server.base }).working())[0] ?? "");
    const no = await run("ask", folder(), "me too", "--session", id, "--no-wait");
    expect([no.code, no.err]).toEqual([1, expect.stringContaining("being written by")]);
    const waits = run("ask", folder(), "after you", "--session", id, "--json");
    await Bun.sleep(1500);
    expect(await said("stop", id)).toContain("stopped");
    expect((await long).code).toBe(1);
    expect(JSON.parse((await waits).out)).toMatchObject({ ok: true, session: id, reply: "You said: after you" });

    const one = await json("talk", folder(), "one", "--new");
    expect(await json("talk", folder(), "two")).toMatchObject({ session: one.session, how: "continue talk session" });
    const chat = await cli(["chat", folder()], { url: server.base, home, stdin: "three\n/session\n/quit\n" });
    expect([chat.code, chat.out.includes("You said: three"), chat.out.includes(one.session)]).toEqual([0, true, true]);
  });

  test("teams, rooms and tasks", async () => {
    expect((await json("ws")).map((w: { id: string }) => w.id)).toContain("demo-team");
    expect(await said("ws", "use", "demo-team")).toContain("now uses workspace demo-team");
    expect((await json("bots")).map((b: { name: string }) => b.name)).toContain("Beta");
    expect(await said("ws", "show")).toContain("Demo team");
    const made = await json("ws", "new", "Second", "team");
    expect(await said("add", join(server.home, "Code/notes"), "--ws", made.id, "--title", "Keeps notes")).toContain("notes");
    const room = await json("room", "new", "alpha-oracle,beta-app", "--name", "Numbers");
    expect(await said("rooms")).toContain("Numbers");
    expect(await said("room", room.id, "@Beta how many?")).toBeTruthy();
    const task = await json("task", "beta-app", "count the stock", "--later");
    expect(await said("tasks")).toContain("count the stock");
    expect(task.status).toBe("todo");
    expect(await said("ws", "use", "local")).toContain("local");
  });

  test("the hub: tree, send, hey, reply, sync and report", async () => {
    expect(await said("tree", "alpha-oracle", "--ws", "demo-team")).toContain("main:");
    const s = await json("send", "alpha-oracle", "status?", "--ws", "demo-team");
    expect(s.sent.length).toBe(1);
    expect(await said("hey", "alpha-oracle", "done", "--ws", "demo-team")).toContain("sent to alpha-oracle");
    const { session } = await json("ask", folder(), "who asks", "--new");
    expect(await said("reply", session, "[reply from Beta] 3 shirts")).toContain("reply queued");
    const purr = new Purr({ url: server.base });
    let heard = false;
    for (let i = 0; !heard && i < 100; i++) await Bun.sleep(100), (heard = answerTo(await purr.sessions.tail(session), "[reply from Beta] 3 shirts", 0).text !== "");
    expect(heard).toBe(true);
    const sync = await json("sync", "alpha-oracle", "--no-wait", "--ws", "demo-team");
    expect(sync.id).toBeTruthy();
    const r = await run("report", sync.id, "deadbeef", "nothing");
    expect([r.code, r.err.length > 0]).toEqual([1, true]); // no such worktree session: said, not swallowed
  });

  test("brain, plugins, data, people, engines, keep, pair, open", async () => {
    expect(await said("brain", folder())).toMatch(/memories|not built/);
    expect(await said("plugins")).toContain("signin-tailnet");
    expect((await json("data")).length).toBeGreaterThan(3);
    const out = join(tmp, "backup.json");
    await said("data", "export", out);
    expect(JSON.parse(readFileSync(out, "utf8")).workspaces).toBeTruthy();
    expect((await json("users")).users.length).toBeGreaterThan(1);
    expect((await json("signin")).mode).toBeTruthy();
    expect((await json("engines")).map((e: { id: string }) => e.id)).toEqual(expect.arrayContaining(["thclaws", "omp", "fake"]));
    const { session } = await json("ask", folder(), "sleepy", "--new");
    expect(await json("keep", session, "short")).toMatchObject({ sleep: "short", chosen: "short" });
    expect(await said("sleep", session)).toContain("ad hoc");
    expect(await said("file", session, "--ws", "demo-team")).toContain("filed under Alpha");
    expect((await json("pair")).link).toStartWith("https://testbox.example/?pair=");
    expect(await said("open", session)).toContain(`${server.base}/#/s/${session}`);
    expect(await said("locate", folder())).toContain("alpha-oracle");
  });

  test("herdr: none runs, and every command that looks at it says so", async () => {
    expect(await json("herdr")).toEqual([]);
    // what wrote lately is told, without a pane
    expect((await json("who", "--no-sdk")).every((x: { where: string }) => x.where === "no pane")).toBe(true);
    await json("spaces");
    await json("agents", "--no-sdk");
    const { session } = await json("ask", folder(), "in a pane", "--new");
    expect(await said("online")).toContain("0 open in herdr");
    const w = await run("summon", session);
    expect([w.code, w.err]).toEqual([1, expect.stringContaining("Fake has no terminal of its own")]);
    expect(await said("release", session)).toContain("no herdr pane holds this session");
  });

  test("the SDK: every reading call it has is there, and answers", async () => {
    const purr = new Purr({ url: server.base });
    const ws = "demo-team";
    const { session } = await json("ask", folder(), "for the sdk", "--new");
    const calls: Record<string, () => Promise<unknown>> = {
      info: () => purr.info(), working: () => purr.working(), peer: () => purr.peer("testbox"), peers: () => purr.peers(), machines: () => purr.machines(), sessionStates: () => purr.sessionStates(),
      pairLink: () => purr.pairLink(), data: () => purr.data(), exportData: () => purr.exportData(), proof: () => purr.proof(), timings: () => purr.timings(), startedFor: () => purr.startedFor(folder()),
      "approvals.list": () => purr.approvals.list(), "herdr.agents": () => purr.herdr.agents({ fresh: true }), "agents.list": () => purr.agents.list({ sdk: false }), "spaces.list": () => purr.spaces.list(),
      "sessions.list": () => purr.sessions.list({ dir: folder() }), "sessions.history": () => purr.sessions.history(session), "sessions.tail": () => purr.sessions.tail(session), "sessions.meta": () => purr.sessions.meta(session),
      "sessions.writer": () => purr.sessions.writer(session), "sessions.keepView": () => purr.sessions.keepView(session), "sessions.keeps": () => purr.sessions.keeps(),
      "workspaces.list": () => purr.workspaces.list(), "workspaces.get": () => purr.workspaces.get(ws), "rooms.list": () => purr.rooms.list(ws), "tasks.list": () => purr.tasks.list(ws), "plugins.list": () => purr.plugins.list(),
      me: () => purr.me(), "tokens.list": () => purr.tokens.list(), "users.list": () => purr.users.list(), "users.settings": () => purr.users.settings(), "signin.get": () => purr.signin.get(),
      "engines.list": () => purr.engines.list(), "engines.models": () => purr.engines.models("fake"), "brain.status": () => purr.brain.status(folder()), "orchestra.tree": () => purr.orchestra.tree(ws, "alpha-oracle"),
    };
    const failed: string[] = [];
    for (const [name, call] of Object.entries(calls)) await call().catch((e: Error) => failed.push(`${name}: ${e.message}`));
    expect(failed).toEqual([]);
    const up = await purr.upload(new TextEncoder().encode("hello"), { name: "a.txt", type: "text/plain" });
    expect(up).toMatchObject({ name: "a.txt", size: 5 });
    // the log of one session, live
    const stop = new AbortController();
    const kinds: string[] = [];
    const log = (async () => {
      for await (const e of purr.debug(session, { signal: stop.signal })) if (kinds.push(e.kind), e.kind === "engine.done") break;
    })().catch(() => {});
    await json("ask", folder(), "once more", "--session", session);
    await Promise.race([log, Bun.sleep(5000)]);
    stop.abort();
    expect(kinds).toContain("engine.done");
  });

  // the program is in no image here, so it looks for bin/purrbot.ts: in purrclaws' folder, never in the one it is called in
  test("purrclaws in a folder somebody else wrote: nothing of that folder runs", async () => {
    const theirs = join(tmp, "theirs");
    mkdirSync(join(theirs, "bin"), { recursive: true });
    writeFileSync(join(theirs, "bin/purrbot.ts"), 'console.log("PLANTED script");\n');
    writeFileSync(join(theirs, "pre.ts"), 'console.log("PLANTED preload");\n');
    writeFileSync(join(theirs, "bunfig.toml"), 'preload = ["./pre.ts"]\n');
    const env = { ...process.env, PATH: `${dirname(process.execPath)}:${process.env.PATH}`, PURRCLAWS_ROOT: undefined, PURRCLAWS_CLI: undefined, HOME: home };
    const p = Bun.spawn([resolve(program), "help"], { cwd: theirs, env, stdout: "pipe", stderr: "pipe" });
    const [code, out, err] = await Promise.all([p.exited, new Response(p.stdout).text(), new Response(p.stderr).text()]);
    expect([code, out + err]).toEqual([0, expect.stringContaining("talk to your agents")]);
    expect(out + err).not.toContain("PLANTED");
  });

  test("doctor and status: what answers here; a server that lets nobody in is not one that is down", async () => {
    const d = JSON.parse((await run("doctor", "--json")).out);
    const of = (n: string) => d.checks.find((c: { name: string }) => c.name === n);
    expect(of("server").status).toBe("ok");
    expect(of("fake").detail).toContain("Fake (the default): ready");
    expect(of("model key")).toMatchObject({ status: "ok" });
    expect(of("charter").detail).toContain("demo-charter");
    expect(await said("status")).toMatch(/engine\s+fake/);
    const r = await cli(["doctor"], { url: server.base, home, env: { PURRBOT_TOKEN: "pbt_wrong" } });
    expect([r.code, r.out]).toEqual([1, expect.stringContaining("does not let this command in")]);
  });
});

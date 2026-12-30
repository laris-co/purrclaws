// purrbot online (issue #79) and active: every agent open in herdr, idle ones too, then the chat turns that run and the
// sessions written lately, each with its newest line. The real command line against a stand-in for the server.
import { afterAll, expect, setDefaultTimeout, test } from "bun:test";
import { rmSync } from "node:fs";
import { join } from "node:path";
import { cli, said, standIn, tempDir, used, user, type Talk } from "./stand-in";
setDefaultTimeout(60_000);

const tmp = tempDir("online");
afterAll(() => rmSync(tmp, { recursive: true, force: true }));
const ids = {
  idle: "aaaaaaaa-1111-4111-8111-111111111111", // open in herdr, quiet for an hour
  work: "bbbbbbbb-2222-4222-8222-222222222222", // open in herdr, working
  turn: "cccccccc-3333-4333-8333-333333333333", // a chat turn, no pane
  done: "dddddddd-4444-4444-8444-444444444444", // written a minute ago, asleep again
  old: "eeeeeeee-5555-4555-8555-555555555555", // written two hours ago: not online
  empty: "ffffffff-6666-4666-8666-666666666666", // began just now, nothing in it
};
const ago = (min: number) => Date.now() - min * 60_000;
const talks: Record<string, Talk> = {
  [ids.idle]: { cwd: "/w/oracle-a", modified: ago(60), messages: [said("The tests pass.")] },
  [ids.work]: { cwd: "/w/oracle-b", engine: "omp", modified: ago(0), messages: [used("Bash", { command: "bun test" })] },
  [ids.turn]: { cwd: "/w/oracle-c", modified: ago(1), messages: [user("what changed today?")] },
  [ids.done]: { cwd: "/w/oracle-d", modified: ago(1), messages: [said("401", { failed: true })] },
  [ids.old]: { cwd: "/w/oracle-e", modified: ago(120), messages: [said("long ago")] },
  [ids.empty]: { cwd: "/w/oracle-f", modified: ago(0), messages: [] },
};
async function run(...args: string[]) {
  const server = standIn({
    talks,
    on: (p) =>
      p === "/api/herdr"
        ? [{ sessionId: ids.idle, pane: "w1:p1", hsession: "team-a", status: "idle", cwd: "/w/oracle-a" }, { sessionId: ids.work, pane: "w2:p1", hsession: "team-b", status: "working", cwd: "/w/oracle-b" }]
        : p === "/api/working"
          ? [ids.turn]
          : undefined,
  });
  const r = await cli(args, { url: server.url, home: join(tmp, "home") });
  server.stop();
  expect(r.code, r.err).toBe(0);
  return r.out;
}

test("online: herdr's agents (idle too), a chat turn, a session written lately, each with its newest line", async () => {
  const out = await run("online");
  expect(out).toContain("· 2 open in herdr (team-a 1 · team-b 1) · 3 other sessions written in the last 15 min");
  expect(out).toMatch(/team-a w1:p1\s+idle\s+60m\s+aaaaaaaa/); // quiet for an hour, still listed
  expect(out).toContain("SAY  The tests pass.");
  expect(out).toMatch(/team-b w2:p1\s+working\s+\S+\s+bbbbbbbb/);
  expect(out).toContain('->   Bash {"command":"bun test"}');
  expect(out).toMatch(/chat turn\s+working\s+\S+\s+cccccccc/);
  expect(out).toContain("USER what changed today?");
  expect(out).toMatch(/asleep\s+-\s+\S+\s+dddddddd/);
  expect(out).toContain("FAIL 401");
  expect(out).not.toContain("eeeeeeee"); // two hours ago: not online
});

test("online --session, --status and --json", async () => {
  const s = await run("online", "--session", "team-a");
  expect(s).toContain("aaaaaaaa");
  expect(s).not.toContain("bbbbbbbb");
  const j = JSON.parse(await run("online", "--status", "working", "--json"));
  expect(j.agents.map((a: { session: string }) => a.session.slice(0, 8)).sort()).toEqual(["bbbbbbbb", "cccccccc"]);
  expect(j.agents.find((a: { how: string }) => a.how === "chat turn").last).toEqual({ kind: "USER", text: "what changed today?" });
});

test("active: what was written lately, who writes it; empty ones only with --all; cards with --cols", async () => {
  const j = JSON.parse(await run("active", "--json"));
  expect(j.sessions.map((x: { session: string }) => x.session.slice(0, 1)).sort().join("")).toBe("bcd");
  const by = (id: string) => j.sessions.find((x: { session: string }) => x.session === id);
  expect([by(ids.work).writer, by(ids.turn).writer, by(ids.done).writer]).toEqual(["herdr team-b w2:p1 working", "turn working", "asleep"]);
  expect(await run("active")).toContain("· 3 sessions written in the last 15 min (+1 empty, --all)");
  expect(await run("active", "--all")).toContain("ffffffff");
  const cards = await run("active", "--cols", "2");
  expect(cards).toContain("┌");
  expect(cards).toContain("oracle-d");
});

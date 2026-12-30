// The talk loop, run end to end: the real command line against a stand-in for the server (stand-in.ts).
// - #85: a folder asked for through a link (macOS /tmp is /private/tmp) finds the pane open in its real path
// - #84: a pane that closed between the look and the send: talk asks ad hoc and resumes that session, exit 0
// - #86: one oracle listed twice in maw's registry (its org in two cases) is found, not "matches 2 oracles"
// - #68: a subfolder of a repo continues its own session, which runs (and is listed) at the repo's root
// - --wait: the answer to our message, and nothing else, out of what the server says was said in the pane
import { afterAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { chmodSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { answerTo } from "../../bin/cli/tail";
import { cli, said, standIn, tempDir, used, user, type Talk } from "./stand-in";
setDefaultTimeout(60_000); // every test here starts the command line

const tmp = tempDir("talkloop");
afterAll(() => rmSync(tmp, { recursive: true, force: true }));
const real = join(tmp, "demo-oracle");
const link = join(tmp, "link-to-demo");
mkdirSync(real);
symlinkSync(real, link);
const session = "80e01ad2-0000-4000-8000-000000000001";
const pane = (status = "idle") => ({ sessionId: session, pane: "w1:p1", hsession: "talkloop-demo", status, cwd: real, workspace: "demo-oracle" });

type Stand = {
  panes: () => ReturnType<typeof pane>[];
  send?: (text: string) => Response;
  sessions?: { sessionId: string; cwd: string; lastModified: number }[];
  /** what the server says was said in a session; it may grow while a test runs */
  talks?: Record<string, Talk>;
  /** the server's answer to "which sessions were started for this folder" (/api/proof/started); null: it has no such route */
  started?: Record<string, string[]> | null;
  /** talk's memory in the CLI config: "<machine>|<folder>" -> the session talk used last there */
  talk?: Record<string, string>;
};
const sent = () => Response.json({ sent: true, to: "herdr w1:p1" });

let homes = 0;
async function purr(args: string[], s: Stand, path?: string) {
  const talks = { ...Object.fromEntries((s.sessions ?? []).map((x) => [x.sessionId, { cwd: x.cwd, modified: x.lastModified, messages: [user("hi"), said("yes")] }])), ...s.talks };
  const server = standIn({
    talks: s.talks ?? talks,
    on: (p, { url, body }) => {
      if (p === "/api/herdr") return s.panes();
      if (p === "/api/sessions") return s.sessions ?? [];
      if (p === `/api/sessions/${session}/send`) return s.send ? s.send(body.text) : sent();
      if (p === "/api/proof/started" && s.started !== null) return { sessions: s.started?.[url.searchParams.get("dir") ?? ""] ?? [] };
    },
    turn: (b) => [
      { type: "init", sessionId: b.sessionId ?? session, model: "test-model", claudeCode: "thClaws 0.0.0", cwd: real },
      { type: "delta", text: "kiwi" },
      { type: "result", subtype: "success", isError: false, sessionId: b.sessionId ?? session, ms: 5, turns: 1, denied: [] },
    ],
  });
  const r = await cli(args, { url: server.url, home: join(tmp, `home${++homes}`), config: { talk: s.talk ?? {} }, ...(path ? { env: { PATH: path } } : {}) });
  server.stop();
  return { ...r, seen: server.seen.map((x) => `${x.method} ${x.path}`) };
}

test("#85: talk through a link finds the pane open in the folder's real path, with a fresh look at herdr", async () => {
  const r = await purr(["talk", link, "hi", "--dry", "--json"], { panes: () => [pane()] });
  expect(r.code, r.err).toBe(0);
  const o = JSON.parse(r.out);
  expect(o.mode).toBe("live");
  expect(o.pane).toBe("w1:p1");
  expect(o.session).toBe(session);
  expect(r.err).not.toContain("no agent open");
  // the decision is not taken from the server's cache
  expect(r.seen[0]).toBe("GET /api/herdr?fresh=1");
}, 60_000);

test("#85: with no pane, talk through a link resumes the folder's newest session, not a new one", async () => {
  const r = await purr(["talk", link, "hi", "--dry", "--json"], { panes: () => [], sessions: [{ sessionId: session, cwd: real, lastModified: Date.now() }] });
  expect(r.code, r.err).toBe(0);
  const o = JSON.parse(r.out);
  expect(o.mode).toBe("adhoc");
  expect(o.how).toBe("resume newest session in folder");
  expect(o.session).toBe(session);
}, 60_000);

test("#84: the pane closed before the send: talk says so, asks ad hoc and resumes that session", async () => {
  const stand = (): Stand => {
    let closed = false;
    return {
      panes: () => (closed ? [] : [pane()]),
      // the server looks again, fresh, finds no writer, and refuses: nothing was typed anywhere
      send: () => ((closed = true), Response.json({ error: "not live" }, { status: 409 })),
      sessions: [{ sessionId: session, cwd: real, lastModified: Date.now() }],
    };
  };
  const r = await purr(["talk", real, "hi", "--json"], stand());
  expect(r.code, r.err).toBe(0);
  const o = JSON.parse(r.out);
  expect(o.mode).toBe("adhoc");
  expect(o.session).toBe(session);
  expect(o.how).toBe("resume newest session in folder");
  expect(o.reply).toBe("kiwi");
  // the text mode says what happened (notes are not printed with --json)
  const t = await purr(["talk", real, "hi"], stand());
  expect(t.code, t.err).toBe(0);
  expect(t.out).toBe("kiwi");
  expect(t.err).toContain("w1:p1 closed before the message went in: asking ad hoc instead");
  expect(t.err).not.toContain("purrbot: not live");
}, 60_000);

describe("talk --wait", () => {
  // the server adds what was said in the pane once the agent there pauses: a moment after the send
  const answering = (talks: Record<string, Talk>, into: string, ...answer: Talk["messages"] & object) => (text: string) => {
    setTimeout(() => talks[into].messages!.push(user(text.replace(/\n/g, " ")), ...answer), 2500);
    return sent();
  };

  test("prints the answer to our message, exit 0", async () => {
    // the same words said an hour ago, and their answer
    const hourAgo = { at: Date.now() - 3_600_000 };
    const talks: Record<string, Talk> = { [session]: { cwd: real, messages: [user("[from purrbot CLI] hi", hourAgo), said("Word: old", hourAgo)] } };
    const r = await purr(["talk", real, "hi", "--wait"], { panes: () => [pane()], talks, send: answering(talks, session, used("Bash", {}), said("Word: kiwi")) });
    expect(r.code, r.err).toBe(0);
    expect(r.out.trim().split("\n").at(-1)).toBe("Word: kiwi");
  });

  test("no answer in time: exit 1, and a pane that waits at a question says so", async () => {
    const talks: Record<string, Talk> = { [session]: { cwd: real, messages: [] } };
    let status = "idle";
    const send = (t: string) => ((status = "blocked"), answering(talks, session)(t));
    const r = await purr(["talk", real, "hi", "--wait", "--minutes", "0.12"], { panes: () => [pane(status)], talks, send });
    expect(r.code).toBe(1);
    expect(r.err).toContain("talkloop-demo w1:p1 waits at a question: answer it in the pane");
    expect(r.out).toContain("it waits at a question)");
  });

  // 2026-12-10, pigment: herdr named the session the pane started with, but the pane had moved on to another
  test("a pane that went on to another session: its answer is read there", async () => {
    const moved = "80e01ad2-0000-4000-8000-0000000000f0";
    const talks: Record<string, Talk> = { [session]: { cwd: real, messages: [] }, [moved]: { cwd: real, messages: [] } };
    let now = session;
    const send = (t: string) => ((now = moved), answering(talks, moved, said("Word: plum"))(t));
    const r = await purr(["talk", real, "hi", "--wait", "--json"], { panes: () => [{ ...pane(), sessionId: now }], talks, send });
    expect(r.code, r.err).toBe(0);
    expect(JSON.parse(r.out)).toMatchObject({ ok: true, session: moved, herdrSession: session, reply: "Word: plum" });
  });

  test("what counts as the answer", () => {
    const t0 = 1_000_000;
    const at = { at: t0 + 1000 };
    const of = (...messages: NonNullable<Talk["messages"]>) => answerTo({ messages }, "do  it\nnow", t0);
    expect(of(user("do it now", { at: t0 - 60_000 }), said("old", at))).toMatchObject({ heard: false, text: "" });
    expect(of(user("[from x] do it now --- more", at), used("Bash", {}, at), said("one", at), said("two", at))).toMatchObject({ heard: true, text: "two", over: false });
    // the next message of somebody else ends it; what a tool gives back is no message
    expect(of(user("do it now", at), said("one", at), { ...user(""), blocks: [{ type: "tool_result", text: "x" }] }, said("two", at), user("and you?", at), said("three", at))).toMatchObject({ text: "two", over: true });
  });
});

test("#86: an oracle listed twice in maw's registry, its org in two cases, is found by name", async () => {
  // a stand-in maw: purrbot loads the registry reader and resolver next to the maw binary (maw-cli's mod.*.ts), so
  // these two files are what it runs. The fleet row (capital org, no checkout) comes first, as on the machine it was seen.
  const bin = join(tmp, "maw-bin");
  const acme = join(tmp, "acmeproject", "acme-erp-oracle");
  mkdirSync(bin, { recursive: true });
  mkdirSync(acme, { recursive: true });
  writeFileSync(join(bin, "maw"), "#!/bin/sh\nexit 1\n");
  chmodSync(join(bin, "maw"), 0o755);
  writeFileSync(
    join(bin, "mod.readOracleRegistry.ts"),
    `export function readOracleRegistry() {
  return [
    { name: "acme-erp", org: "Acmeproject", repo: "acme-erp-oracle", localPath: "" },
    { name: "acme-erp", org: "acmeproject", repo: "acme-erp-oracle", localPath: ${JSON.stringify(acme)} },
  ];
}
`,
  );
  writeFileSync(
    join(bin, "mod.resolveOracle.ts"),
    `export function resolveOracle(all, target) {
  const hit = all.filter((o) => o.name === target);
  if (hit.length > 1) return { kind: "ambiguous", candidates: hit };
  return hit.length ? { kind: "found", oracle: hit[0], how: "name" } : { kind: "none" };
}
`,
  );
  const r = await purr(["locate", "acme-erp", "--json"], { panes: () => [] }, `${bin}:/usr/bin:/bin`);
  expect(r.code, r.err).toBe(0);
  const o = JSON.parse(r.out);
  expect(o.cwd).toBe(acme);
  expect(o.oracle.org).toBe("acmeproject");
  expect(r.err).not.toContain("matches 2 oracles");
}, 60_000);

// #68: since #53 a new session asked for a subfolder starts at the repo's root, so its transcript and its row in the
// session list sit with the root's. The server's proof row for each of its turns names the folder it was asked for.
const repo = join(tmp, "sub-oracle");
const sub = join(repo, "docs");
mkdirSync(sub, { recursive: true });
mkdirSync(join(repo, "other"));
expect(Bun.spawnSync(["git", "init", "-q", repo]).exitCode).toBe(0);
const subSession = "68000000-0000-4000-8000-000000000001"; // started from docs/
const rootSession = "68000000-0000-4000-8000-000000000002"; // the root's own
const otherSession = "68000000-0000-4000-8000-000000000003"; // started from other/
const now = Date.now();
const atRoot = {
  sessions: [
    { sessionId: subSession, cwd: repo, lastModified: now - 3000 },
    { sessionId: rootSession, cwd: repo, lastModified: now - 2000 },
    { sessionId: otherSession, cwd: repo, lastModified: now - 1000 },
  ],
  started: { [sub]: [subSession], [join(repo, "other")]: [otherSession] },
};

test("#68: talk on a subfolder continues the session it used last, which is filed under the repo's root", async () => {
  const r = await purr(["talk", sub, "hi", "--dry", "--json"], { panes: () => [], talks: { [subSession]: { cwd: repo } }, talk: { [`local|${sub}`]: subSession } });
  expect(r.code, r.err).toBe(0);
  const o = JSON.parse(r.out);
  expect(o.how).toBe("continue talk session");
  expect(o.session).toBe(subSession);
}, 60_000);

test("#68: with nothing remembered, talk on a subfolder resumes that folder's newest session, not the root's or a sibling's", async () => {
  const r = await purr(["talk", sub, "hi", "--dry", "--json"], { panes: () => [], ...atRoot });
  expect(r.code, r.err).toBe(0);
  const o = JSON.parse(r.out);
  expect(o.how).toBe("resume newest session in folder");
  expect(o.session).toBe(subSession);
}, 60_000);

test("#68: ask --resume on a subfolder finds the session started from it", async () => {
  const r = await purr(["ask", sub, "hi", "--resume", "--dry", "--json"], { panes: () => [], ...atRoot });
  expect(r.code, r.err).toBe(0);
  const o = JSON.parse(r.out);
  expect(o.how).toBe("resume newest (--resume)");
  expect(o.session).toBe(subSession);
}, 60_000);

test("#68: a sibling subfolder's session is never taken: ask --resume still says there is none", async () => {
  const r = await purr(["ask", sub, "hi", "--resume", "--dry", "--json"], {
    panes: () => [],
    sessions: [{ sessionId: otherSession, cwd: repo, lastModified: now }],
    started: { [join(repo, "other")]: [otherSession] },
  });
  expect(r.code).toBe(1);
  expect(r.err).toContain(`no session yet in ${sub}`);
}, 60_000);

test("#68: a server from before the fix (no /api/proof/started): a subfolder starts a new session, as it did", async () => {
  const r = await purr(["talk", sub, "hi", "--dry", "--json"], { panes: () => [], sessions: atRoot.sessions, started: null });
  expect(r.code, r.err).toBe(0);
  expect(JSON.parse(r.out).how).toBe("new session");
}, 60_000);

// 2026-12-10, sleep round 2: two agents open in one folder (nexus quiet-stone wE:p1 and wE:p2). talk by folder always
// took the first idle one, and --session for the second died "two writers would split it". --session now names the pane.
test("talk --session <id>: of two panes open in one folder, the one holding that session gets the message", async () => {
  const second = "5ec0d000-0000-4000-8000-0000000000aa";
  const two = () => [pane(), { ...pane(), sessionId: second, pane: "w1:p2" }];
  const pick = await purr(["talk", real, "hi", "--session", second, "--dry"], { panes: two });
  expect(pick.code, pick.err).toBe(0);
  expect(pick.err).toContain(`open + idle in herdr talkloop-demo w1:p2 (session ${second}) -> would type into that pane`);
  const first = await purr(["talk", real, "hi", "--dry"], { panes: two }); // no --session: the first, and the other is named
  expect(first.err).toContain("talkloop-demo w1:p1");
  expect(first.err).toContain(`also open in this folder: talkloop-demo w1:p2 (session ${second}): --session <id> picks one`);
  const gone = await purr(["talk", real, "hi", "--session", second, "--dry"], { panes: () => [pane()] }); // not open: ad hoc resume, as before
  expect(gone.err).not.toContain("would type into");
}, 60_000);

// A member on thClaws or omp in a herdr pane (herdr/team-control.ts), on a whole test server with the charter that ships and
// a stand-in herdr. A member wakes for each message, so its page has nothing to open; woken by name it sits in a pane with
// its engine's own screen, is awake there, and can be closed. A new container gives the pane back as an empty shell.
import { afterAll, beforeAll, expect, setDefaultTimeout, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { startServer } from "./test-server";
setDefaultTimeout(20_000);

const ROOT = join(import.meta.dir, "..", "..", "..");
const tmp = realpathSync(mkdtempSync(join(tmpdir(), "purr-open-")));
const home = join(tmp, "home"), bin = join(tmp, "bin"), file = join(tmp, "panes.json");
// no session runs until one is started, as in a container; its panes are rows in a file: { id, cwd, ran } (ran: the last
// line typed into its shell)
type Pane = { id: string; cwd: string; ran?: string };
const HERDR = `#!/usr/bin/env bun
import { existsSync, readFileSync, writeFileSync } from "node:fs";
const file = ${JSON.stringify(file)}, panes = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : [];
const a = process.argv.slice(2), at = a[0] === "--session" ? a.splice(0, 2)[1] : "default";
const say = (result) => console.log(JSON.stringify({ result })), save = () => writeFileSync(file, JSON.stringify(panes));
const [what, verb, id] = a, p = panes.find((x) => x.id === id || a.includes(x.id));
const agent = (x) => (x.ran?.includes("thclaws") ? "thclaws" : x.ran?.includes("omp") ? "omp" : null);
if (what === "server") writeFileSync(file + ".up", at);
else if (what === "session") console.log("name status" + (existsSync(file + ".up") ? "\\n" + readFileSync(file + ".up", "utf8") + " running" : ""));
else if (what === "workspace" && verb === "list") say({ workspaces: [] });
else if (what === "workspace") { const n = panes.length + 1; panes.push({ id: "w" + n + ":p1", cwd: a[a.indexOf("--cwd") + 1] }); save(); say({ root_pane: { pane_id: "w" + n + ":p1" }, workspace: { workspace_id: "w" + n } }); }
else if (what === "agent") say({ agents: panes.filter(agent).map((x) => ({ agent: agent(x), agent_status: "idle", pane_id: x.id, cwd: x.cwd })) });
else if (what === "pane" && verb === "list") say({ panes: panes.map((x) => ({ pane_id: x.id, cwd: x.cwd })) });
else if (what === "pane" && verb === "process-info") say({ process_info: { shell_pid: 1, foreground_process_group_id: p?.ran ? 2 : 1 } });
else if (what === "pane" && verb === "run") { p.ran = a.at(-1); save(); }
else if (what === "pane" && verb === "close") { panes.splice(panes.indexOf(p), 1); save(); }
`;
const panes = () => JSON.parse(readFileSync(file, "utf8")) as Pane[];

let s: Awaited<ReturnType<typeof startServer>>;
beforeAll(async () => {
  for (const d of [home, bin]) mkdirSync(d, { recursive: true });
  for (const [name, text] of [["herdr", HERDR], ["omp", "#!/bin/sh\n"]]) (writeFileSync(join(bin, name), text), chmodSync(join(bin, name), 0o755));
  s = await startServer({ HOME: home, PATH: [bin, dirname(process.execPath), "/usr/bin", "/bin"].join(":"), PURRBOT_ENGINE: "", PURRBOT_CHARTER: join(ROOT, "charter"), PURRBOT_PLUGIN_DIRS: join(ROOT, "plugins"), THCLAWS_BIN: join(ROOT, "test", "fixtures", "fake-thclaws.ts") });
}, 40_000);
afterAll(async () => await s?.stop());

const team = "/api/workspaces/clowder";
const live = async () => Object.fromEntries((await s.call("GET", `${team}/live`)).body.map((r: { name: string; canOpen: boolean; awake: boolean; pane: string | null }) => [r.name, [r.canOpen, r.awake, r.pane]]));
const act = async (who: string, what: string) => (await s.call("POST", `${team}/bots/clowder-${who}/${what}`)).body.did as string;

test("nobody has anything to open; woken by name, a member sits in a pane with its own engine, in its team's session", async () => {
  expect(Object.values(await live())).toEqual(Array(5).fill([false, false, null]));
  expect(await act("siam", "wake")).toBe("started thClaws in clowder");
  expect(await act("supha", "wake")).toBe("started omp in clowder");
  const [siam, supha] = panes();
  expect([siam.cwd, supha.cwd]).toEqual([join(home, "team", "siam"), join(home, "team", "supha")]);
  expect(siam.ran).toContain("'--cli' '-m' 'zai/glm-5.4'");
  expect(supha.ran).toContain("'--model' 'zai/glm-5.4'");
  expect(await live()).toMatchObject({ Siam: [true, true, "w1:p1"], Supha: [true, true, "w2:p1"], Korat: [false, false, null] });
  expect(await act("siam", "wake")).toBe("already awake");
});

test("a pane that came back as an empty shell is used again; one with something else in it is left alone", async () => {
  writeFileSync(file, JSON.stringify([{ id: "w1:p1", cwd: join(home, "team", "siam") }, { id: "w2:p1", cwd: join(home, "team", "supha"), ran: "vi notes.md" }]));
  await Bun.sleep(3100); // the server looks at herdr every 3 s
  expect(await act("siam", "wake")).toBe("started thClaws in clowder");
  expect(await act("supha", "wake")).toBe("already open in clowder w2:p1: not started again");
  expect(panes().map((p) => p.id)).toEqual(["w1:p1", "w2:p1"]);
  expect(panes()[1].ran).toBe("vi notes.md");
});

test("sleep closes the pane, and there is nothing to open again", async () => {
  expect(await act("siam", "sleep")).toBe("asleep (pane closed, transcript kept)");
  expect(panes().map((p) => p.id)).toEqual(["w2:p1"]);
  expect(await act("siam", "sleep")).toBe("sleeps by itself after each answer");
  expect((await live()).Siam).toEqual([false, false, null]);
});

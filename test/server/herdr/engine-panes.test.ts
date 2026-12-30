// Panes with thClaws or omp in them (herdr.ts herdrEngines): apart from Claude Code's sessions, yet awake for a team.
import { afterAll, beforeAll, expect, test } from "bun:test";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { atPrompt, herdrAgents, herdrAgentsAsync, herdrEngines, herdrWaiting, invalidateHerdrCache } from "../../../server/herdr/herdr";

const dir = mkdtempSync(join(tmpdir(), "purr-panes-"));
const path = process.env.PATH;
const pane = (n: number, agent: string | null, more = {}) => ({ pane_id: `w${n}:p1`, agent, agent_status: "idle", cwd: `/home/you/${n}`, terminal_title_stripped: `t${n}`, ...more });
const agents = [
  pane(1, "claude", { agent_session: { kind: "id", value: "11111111-2222-3333-4444-555555555555" } }),
  pane(2, "claude"), // at its first-run prompt
  pane(3, "thclaws"),
  pane(4, "omp", { agent_status: "working", agent_session: { kind: "id", value: "01a2c699-d7a2-77e4-a854-8d51acd2fdf5" } }),
  pane(5, "codex"),
];
const info = (shell: number, group: number) => JSON.stringify({ result: { process_info: { shell_pid: shell, foreground_process_group_id: group } } });

beforeAll(() => {
  // the few answers of herdr these functions read
  const says: Record<string, string> = {
    "session list": "name status directory socket\ndemo running /d /d/herdr.sock",
    "--session demo agent list": JSON.stringify({ result: { agents } }),
    "--session demo workspace list": JSON.stringify({ result: { workspaces: [{ workspace_id: "w3", label: "Alpha" }] } }),
    "--session demo pane process-info --pane w1:p1": info(40, 40),
    "--session demo pane process-info --pane w2:p1": info(40, 77),
  };
  const cases = Object.entries(says).map(([k, v]) => `"${k}") cat <<'JSON'\n${v}\nJSON\n;;`);
  writeFileSync(join(dir, "herdr"), `#!/bin/sh\ncase "$*" in\n${cases.join("\n")}\n*) exit 1;;\nesac\n`);
  chmodSync(join(dir, "herdr"), 0o755);
  process.env.PATH = `${dir}:${path}`;
  invalidateHerdrCache();
});
afterAll(() => {
  process.env.PATH = path;
  invalidateHerdrCache();
  rmSync(dir, { recursive: true, force: true });
});

test("the two readers of herdr find the same: sessions, prompts, engines", async () => {
  for (const read of [async () => herdrAgents(true), herdrAgentsAsync]) {
    invalidateHerdrCache();
    expect((await read()).map((a) => a.pane)).toEqual(["w1:p1"]);
    expect(herdrWaiting().map((a) => a.pane)).toEqual(["w2:p1"]);
    expect(herdrEngines()).toEqual([
      { sessionId: "", pane: "w3:p1", hsession: "demo", status: "idle", title: "t3", name: undefined, cwd: "/home/you/3", workspace: "Alpha" },
      { sessionId: "", pane: "w4:p1", hsession: "demo", status: "working", title: "t4", name: undefined, cwd: "/home/you/4", workspace: undefined },
    ]);
  }
});

test("a pane stands at its shell's prompt, runs something, or is not known", () => {
  expect(atPrompt("demo", "w1:p1")).toBe(true);
  expect(atPrompt("demo", "w2:p1")).toBe(false);
  expect(atPrompt("demo", "w9:p1")).toBe(false);
});

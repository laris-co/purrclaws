// What a terminal or a herdr pane opens without Claude Code (engines/engine-screen.ts), and that a program that is not
// there ends as an exit code on the page, never as the end of the server (herdr/terminals.ts).
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { engineLine, engineScreen, hasScreen } from "../../../server/engines/engine-screen";
import { termHandlers, type TermSocketData } from "../../../server/herdr/terminals";

const dir = mkdtempSync(join(tmpdir(), "purr-screen-"));
const had = { file: process.env.PURRCLAWS_GLM_KEY_FILE, path: process.env.PATH };

beforeAll(() => {
  process.env.PURRCLAWS_GLM_KEY_FILE = join(dir, "it's a key");
  writeFileSync(join(dir, "it's a key"), "made-up-key\nnot this line\n");
  // stand-ins that say how they were called
  for (const name of ["thclaws", "omp", "herdr"]) {
    writeFileSync(join(dir, name), `#!/bin/sh\necho "${name} key=$ZAI_API_KEY pane=$HERDR_PANE_ID args=$*"\n`);
    chmodSync(join(dir, name), 0o755);
  }
});
afterAll(() => {
  if (had.file === undefined) delete process.env.PURRCLAWS_GLM_KEY_FILE;
  else process.env.PURRCLAWS_GLM_KEY_FILE = had.file;
  process.env.PATH = had.path;
  rmSync(dir, { recursive: true, force: true });
});

const args = (engine: string, model?: string) => engineScreen(engine, model).argv.slice(1);
// the line, in the shell a pane would run it in; the stand-ins answer also where the real programs are installed (the line
// names those by their whole path)
function inPane(line: string, env: Record<string, string> = {}) {
  const r = Bun.spawnSync(["/bin/sh", "-c", line.replace(/'[^']*\/(thclaws|omp)(-zai)?'/g, "'$1'")], { env: { PATH: `${dir}:/usr/bin:/bin`, HERDR_PANE_ID: "w1:p1", ...env }, stdout: "pipe", stderr: "pipe" });
  return r.stdout.toString().trim().split("\n");
}

describe("an engine's own screen", () => {
  test("omp's for omp, thClaws' for any other name, on the GLM model", () => {
    expect([engineScreen("thclaws").engine, engineScreen("omp").engine, engineScreen("cli").engine]).toEqual(["thclaws", "omp", "thclaws"]);
    expect(args("thclaws")).toEqual(["--cli", "-m", "zai/glm-5.4"]);
    expect(args("omp")).toEqual(["--model", "zai/glm-5.4"]);
  });

  test("a model picked as provider/id is used; Claude Code's own names are not theirs", () => {
    expect(args("thclaws", "zai/glm-5.3-flash")).toEqual(["--cli", "-m", "zai/glm-5.3-flash"]);
    expect(args("omp", "opus")).toEqual(["--model", "zai/glm-5.4"]);
  });

  test("a pane's line reads the key in the pane and tells herdr about thClaws", () => {
    const { line } = engineLine("thclaws");
    expect(line).not.toContain("made-up-key"); // it would stay in the pane's scrollback
    const [report, engine] = inPane(line);
    expect(report).toContain("args=pane report-agent w1:p1 --source purrclaws --agent thclaws --state idle");
    expect(report).toContain("key= "); // herdr has no use for the key
    expect(engine).toEndWith("key=made-up-key pane=w1:p1 args=--cli -m zai/glm-5.4");
  });

  test("omp needs no word to herdr, and a key the folder brings stays", () => {
    const out = inPane(engineLine("omp").line, { ZAI_API_KEY: "the-folders-own" });
    expect(out).toHaveLength(1);
    expect(out[0]).toEndWith("key=the-folders-own pane=w1:p1 args=--model zai/glm-5.4");
  });

  test("it can sit in a herdr pane only where there is a herdr", () => {
    process.env.PATH = "/nowhere";
    expect(hasScreen("thclaws")).toBe(false);
    process.env.PATH = `${dir}:${had.path}`;
    expect([hasScreen("thclaws"), hasScreen("omp"), hasScreen("cli"), hasScreen("another-plugin")]).toEqual([true, true, false, false]);
    process.env.PATH = had.path;
  });
});

test("a terminal whose program is not here says so and exits 127", () => {
  const sent: (string | Uint8Array)[] = [];
  const data: TermSocketData = { key: "new:/tmp", cwd: "/tmp", argv: ["no-such-program-here"], env: { PATH: "/usr/bin:/bin" }, label: "no-such-program-here", cols: 80, rows: 24 };
  const ws = { data, send: (m: string) => sent.push(m), sendBinary: (m: Uint8Array) => sent.push(m), close: () => {} };
  expect(() => termHandlers.open(ws as unknown as Parameters<typeof termHandlers.open>[0])).not.toThrow();
  expect(JSON.parse(sent[0] as string)).toMatchObject({ type: "attached", command: "no-such-program-here" });
  expect(new TextDecoder().decode(sent[1] as Uint8Array)).toContain("could not start no-such-program-here");
  expect(JSON.parse(sent[2] as string)).toEqual({ type: "exit", code: 127 });
});

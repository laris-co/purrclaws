// A turn on omp that fails, on a whole test server (test-server.ts) with a stand-in omp. Without a key omp writes nothing
// about the turn in its own session file, so the server keeps the reason: the page reads the chat again when a turn is over.
import { afterAll, beforeAll, expect, setDefaultTimeout, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { startServer } from "./test-server";
setDefaultTimeout(20_000);

// ACP on stdin and stdout, as far as a turn needs it. "omp" fails on a first prompt and answers the next one.
const FAKE = `#!/usr/bin/env bun
import { appendFileSync, mkdirSync } from "node:fs";
const dir = process.env.HOME + "/.omp/agent/sessions/-work";
let file = "", asked = 0;
const send = (o) => console.log(JSON.stringify({ jsonrpc: "2.0", ...o }));
for await (const line of console) {
  const m = JSON.parse(line);
  if (m.method === "session/new") {
    const id = crypto.randomUUID();
    mkdirSync(dir, { recursive: true });
    file = dir + "/2026-12-30T00-00-00-000Z_" + id + ".jsonl";
    appendFileSync(file, JSON.stringify({ type: "session", id, cwd: m.params.cwd, timestamp: "2026-12-30T00:00:00.000Z" }) + "\\n");
    send({ id: m.id, result: { sessionId: id } });
  } else if (m.method === "session/prompt" && !asked++) {
    send({ id: m.id, error: { code: -32603, message: "Internal error", data: { details: "No model selected.\\n\\nUse /login" } } });
  } else if (m.method === "session/prompt") {
    for (const [role, text] of [["user", m.params.prompt[0].text], ["assistant", "hello"]]) appendFileSync(file, JSON.stringify({ type: "message", id: role, message: { role, content: [{ type: "text", text }] } }) + "\\n");
    send({ id: m.id, result: { stopReason: "end_turn" } });
  } else send({ id: m.id, result: {} });
}
`;

let s: Awaited<ReturnType<typeof startServer>>;
const bin = mkdtempSync(join(tmpdir(), "purr-omp-bin-"));
beforeAll(async () => {
  for (const name of ["omp", "omp-zai"]) (writeFileSync(join(bin, name), FAKE), chmodSync(join(bin, name), 0o755));
  s = await startServer({ PATH: `${bin}:${process.env.PATH}`, PURRCLAWS_GLM_KEY_FILE: join(bin, "no-key-here"), PURRCLAWS_GLM_KEY_ON_HOST: "secrets/glm_key" });
  mkdirSync(join(s.dir, "home", "work"));
}, 30_000);
afterAll(() => s?.stop());

test("no key: the chat says why and what to do, until a turn goes through", async () => {
  const cwd = join(s.dir, "home", "work");
  const turn = async (body: object) => (await s.call("POST", "/api/turn", { cwd, engine: "omp", ...body })).text.split("\n").filter(Boolean).map((l) => JSON.parse(l));
  const chat = async (id: string) => (await s.call("GET", `/api/sessions/${id}`)).body.map((m: { role: string; blocks: { text: string }[] }) => [m.role, m.blocks[0].text]);

  const ev = await turn({ prompt: "hi" });
  const why = ev.at(-2).message as string;
  expect(ev.at(-2).type).toBe("error");
  expect(why).toStartWith("No model selected.");
  expect(why).toContain("cat > secrets/glm_key");
  const id = ev.at(-1).sessionId;
  expect(await chat(id)).toEqual([["assistant", why]]);

  expect((await turn({ prompt: "again", sessionId: id })).at(-1)).toMatchObject({ type: "result", isError: false });
  expect(await chat(id)).toEqual([["user", "again"], ["assistant", "hello"]]);
});

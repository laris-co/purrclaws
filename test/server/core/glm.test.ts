// Which GLM key a turn of thClaws or omp carries (server/core/glm.ts), and what the page is told about it.
import { afterAll, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { failure, glmState, withGlm } from "../../../server/core/glm";

const was = { file: process.env.PURRCLAWS_GLM_KEY_FILE, key: process.env.ZAI_API_KEY };
const put = (k: string, v: string | undefined) => (v === undefined ? delete process.env[k] : (process.env[k] = v));
afterAll(() => (put("PURRCLAWS_GLM_KEY_FILE", was.file), put("ZAI_API_KEY", was.key)));
const file = join(mkdtempSync(join(tmpdir(), "glm-")), "key");
put("PURRCLAWS_GLM_KEY_FILE", file);
put("ZAI_API_KEY", undefined);

test("no key, a key in the file, a key in the environment: said, never shown", () => {
  expect(glmState()).toEqual({ from: null, file });
  writeFileSync(file, "made-up-file-key\n");
  expect(glmState()).toEqual({ from: "file", file });
  put("ZAI_API_KEY", "made-up-env-key");
  expect(glmState()).toEqual({ from: "env", file });
  put("ZAI_API_KEY", undefined);
});

test("the file's key, unless the folder or the chosen key brings its own", () => {
  expect(withGlm({ A: "1" })).toEqual({ A: "1", ZAI_API_KEY: "made-up-file-key" });
  expect(withGlm({ ZAI_API_KEY: "folder" }).ZAI_API_KEY).toBe("folder");
  // auth provider:<id> as env.ts envFor writes it: that key, whatever else is there
  const door = { ANTHROPIC_BASE_URL: "https://api.z.ai/api/anthropic", ANTHROPIC_AUTH_TOKEN: "second", ZAI_API_KEY: "server" };
  expect(withGlm(door).ZAI_API_KEY).toBe("second");
  // another service's door is no GLM key
  expect(withGlm({ ANTHROPIC_BASE_URL: "https://api.example.com", ANTHROPIC_AUTH_TOKEN: "x" }).ZAI_API_KEY).toBe("made-up-file-key");
  expect(withGlm({ ANTHROPIC_BASE_URL: "https://z.ai.example.com", ANTHROPIC_AUTH_TOKEN: "x" }).ZAI_API_KEY).toBe("made-up-file-key");
});

test("only the first line is the key, an empty file is none, and nobody's environment is written into", () => {
  const env = { PATH: "/bin" };
  writeFileSync(file, "made-up-file-key\nnot this line\n");
  expect(withGlm(env)).toEqual({ PATH: "/bin", ZAI_API_KEY: "made-up-file-key" });
  expect(env).toEqual({ PATH: "/bin" });
  expect(process.env.ZAI_API_KEY).toBeUndefined();
  writeFileSync(file, "\n");
  expect(glmState()).toEqual({ from: null, file });
  expect(withGlm(env)).toEqual({ PATH: "/bin" });
});

test("a turn that failed for want of a key says which one, whatever the engine asks for", () => {
  writeFileSync(file, "");
  expect(failure("error: no API key found for provider 'anthropic' — set ANTHROPIC_API_KEY\n", {})).toBe(`error: no API key found for provider 'anthropic' — set ANTHROPIC_API_KEY\npurrclaws has no GLM key: ${file} is missing or empty. With the key in that file the next message works.`);
  expect(failure("No model selected.\n\nUse /login", {})).toContain("purrclaws has no GLM key");
  expect(failure("connection refused", {})).toBe("connection refused");
  expect(failure("no API key", { ZAI_API_KEY: "made-up-key" })).toBe("no API key");
});

test("in the container it says what to type on the computer around it, for no key and for a refused one", () => {
  const type = "On the computer that runs it, in purrclaws' folder:\n\n    (umask 077; cat > secrets/glm_key)    # paste the key, press Enter, then Ctrl-D\n    docker compose restart";
  const refused = 'provider error: http 401 Unauthorized: {"error":{"code":"401"}}';
  writeFileSync(file, "made-up-key\n");
  process.env.PURRCLAWS_GLM_KEY_ON_HOST = "secrets/glm_key";
  expect(failure("No model selected.", {})).toBe(`No model selected.\n\npurrclaws has no GLM key yet. ${type}`);
  expect(failure(refused, withGlm({}))).toBe(`${refused}\n\nZ.ai refused purrclaws' GLM key. ${type}`);
  delete process.env.PURRCLAWS_GLM_KEY_ON_HOST;
  expect(failure(refused, withGlm({}))).toBe(`${refused}\nZ.ai refused the GLM key in ${file}. With the right one in that file the next message works.`);
  // another key was refused, or something else went wrong: purrclaws' file is not it
  expect(failure(refused, { ZAI_API_KEY: "the-folders-own" })).toBe(refused);
  expect(failure("http 429 insufficient balance", withGlm({}))).toBe("http 429 insufficient balance");
});

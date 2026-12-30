import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { failure, glmKey, withGlm } from "../../../server/core/glm";

// The GLM key (core/glm.ts): from a file, only into the turn's own environment.
const dir = mkdtempSync(join(tmpdir(), "purr-glm-"));
const file = join(dir, "glm_key");
const had = process.env.PURRCLAWS_GLM_KEY_FILE;
process.env.PURRCLAWS_GLM_KEY_FILE = file;
afterAll(() => {
  if (had === undefined) delete process.env.PURRCLAWS_GLM_KEY_FILE;
  else process.env.PURRCLAWS_GLM_KEY_FILE = had;
  rmSync(dir, { recursive: true, force: true });
});

describe("the GLM key", () => {
  test("no file: no key, and the environment stays as it was", () => {
    expect(glmKey()).toBeNull();
    const env = { PATH: "/bin" };
    expect(withGlm(env)).toEqual({ PATH: "/bin" });
  });

  test("its first line is the key, for the turn's environment only", () => {
    writeFileSync(file, "made-up-key\nnot this line\n");
    const env = { PATH: "/bin" };
    expect(withGlm(env)).toEqual({ PATH: "/bin", ZAI_API_KEY: "made-up-key" });
    expect(env).toEqual({ PATH: "/bin" }); // the caller's own is not touched
    expect(process.env.ZAI_API_KEY).toBeUndefined();
  });

  test("a key the folder or the server brings wins over the file", () => {
    expect(withGlm({ ZAI_API_KEY: "the-folders-own" })).toEqual({ ZAI_API_KEY: "the-folders-own" });
  });

  test("a turn that failed for want of a key says which one, whatever the engine asks for", () => {
    expect(failure("error: no API key found for provider 'anthropic' — set ANTHROPIC_API_KEY\n", {})).toBe(`error: no API key found for provider 'anthropic' — set ANTHROPIC_API_KEY\npurrclaws has no GLM key: ${file} is missing or empty. With the key in that file the next message works.`);
    expect(failure("No model selected.\n\nUse /login", {})).toContain("purrclaws has no GLM key");
    expect(failure("connection refused", {})).toBe("connection refused");
    expect(failure("no API key", { ZAI_API_KEY: "made-up-key" })).toBe("no API key");
  });

  test("an empty file is no key", () => {
    writeFileSync(file, "\n");
    expect(glmKey()).toBeNull();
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
});

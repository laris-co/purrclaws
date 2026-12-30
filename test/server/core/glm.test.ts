import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { aboutKey, glmKey, withGlm } from "../../../server/core/glm";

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

  test("an empty file is no key", () => {
    writeFileSync(file, "\n");
    expect(glmKey()).toBeNull();
  });

  test("a failed turn says what to do when it is the key, and only then", () => {
    const none = "error: config error: no API key found for provider 'anthropic' — set ANTHROPIC_API_KEY";
    expect(aboutKey(none, {})).toBe(`${none}\n\npurrclaws has no Z.ai key yet. It belongs in ${file}`);
    expect(aboutKey("No model selected.", {})).toContain("no Z.ai key yet");
    expect(aboutKey("connection refused", {})).toBe("connection refused");
    writeFileSync(file, "made-up-key\n");
    const refused = 'provider error: http 401 Unauthorized: {"error":{"code":"401"}}';
    process.env.PURRCLAWS_GLM_KEY_ON_HOST = "secrets/glm_key"; // in the container
    expect(aboutKey(refused, withGlm({}))).toBe(
      `${refused}\n\nZ.ai refused purrclaws' key. On the computer that runs it, in purrclaws' folder:\n\n    (umask 077; cat > secrets/glm_key)    # paste the key, press Enter, then Ctrl-D\n    docker compose restart`,
    );
    delete process.env.PURRCLAWS_GLM_KEY_ON_HOST;
    // another key was refused, or something else went wrong: purrclaws' file is not it
    expect(aboutKey(refused, { ZAI_API_KEY: "the-folders-own" })).toBe(refused);
    expect(aboutKey("http 429 insufficient balance", withGlm({}))).toBe("http 429 insufficient balance");
    expect(aboutKey(refused, withGlm({}))).not.toContain("made-up-key");
  });
});

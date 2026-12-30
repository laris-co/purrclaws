import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { glmKey, withGlm } from "../../../server/core/glm";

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
});

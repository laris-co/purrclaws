// The one model key purrclaws needs: Z.ai's (GLM), for thClaws and omp. It comes from a file (compose mounts it as a
// secret), is read at each turn and goes only into that turn's engine process: never into config.json, a log or an API
// answer. A folder's .envrc or purrclaws' own environment may bring ZAI_API_KEY too; then that one is used.
import { readFileSync } from "node:fs";
import { dlog } from "./debug";

export const GLM_MODEL = process.env.PURRCLAWS_GLM_MODEL || "zai/glm-5.4";
export const glmKeyFile = () => process.env.PURRCLAWS_GLM_KEY_FILE || "/run/secrets/glm_key";

/** the key in the file, or null (no file, or an empty one) */
export function glmKey(): string | null {
  try {
    return readFileSync(glmKeyFile(), "utf8").split("\n")[0].trim() || null;
  } catch {
    return null;
  }
}

/** is there a key, and where it comes from (Settings > Engines shows it): never the key itself */
export const glmState = (): { from: "env" | "file" | null; file: string } => ({ from: process.env.ZAI_API_KEY ? "env" : glmKey() ? "file" : null, file: glmKeyFile() });

/** a turn's environment with the GLM key in it, for an engine that picks its own model (thClaws, omp) */
export function withGlm(env: Record<string, string>): Record<string, string> {
  // a turn told to run on another GLM key (Settings > Engines, More GLM keys) carries it as env.ts envFor writes a
  // provider: without this line the file's key was used and the choice did nothing
  const { ANTHROPIC_BASE_URL: door, ANTHROPIC_AUTH_TOKEN: own } = env;
  if (own && /^https:\/\/([\w-]+\.)*z\.ai(\/|$)/.test(door ?? "")) return { ...env, ZAI_API_KEY: own };
  if (env.ZAI_API_KEY) return env;
  const key = glmKey();
  dlog("glm.key", null, { from: key ? glmKeyFile() : "none" }); // where it came from, never what it is
  return key ? { ...env, ZAI_API_KEY: key } : env;
}

/**
 * Why a turn on thClaws or omp failed, in the engine's words. Without a key those lead astray ("set ANTHROPIC_API_KEY",
 * "Use /login"): then what purrclaws misses is said too.
 */
export const failure = (why: string, env: Record<string, string>): string =>
  !env.ZAI_API_KEY && /api key|no model/i.test(why) ? `${why.trim()}\npurrclaws has no GLM key: ${glmKeyFile()} is missing or empty. With the key in that file the next message works.` : why.trim();

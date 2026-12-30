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

/** a turn's environment with the GLM key in it, for an engine that picks its own model (thClaws, omp) */
export function withGlm(env: Record<string, string>): Record<string, string> {
  if (env.ZAI_API_KEY) return env;
  const key = glmKey();
  dlog("glm.key", null, { from: key ? glmKeyFile() : "none" }); // where it came from, never what it is
  return key ? { ...env, ZAI_API_KEY: key } : env;
}

/**
 * Why a turn failed, and what to do about it when it is the key: there is none, or Z.ai refused the one in the file. The
 * engines' own words lead elsewhere then ("set ANTHROPIC_API_KEY", "Use /login").
 */
export function aboutKey(why: string, env: Record<string, string>): string {
  const refused = Boolean(env.ZAI_API_KEY) && env.ZAI_API_KEY === glmKey() && /\b401\b/.test(why);
  const none = !env.ZAI_API_KEY && /api key|no model selected/i.test(why);
  if (!refused && !none) return why;
  // in the container only the computer around it can change the file: compose.yaml says where it is there
  const there = process.env.PURRCLAWS_GLM_KEY_ON_HOST;
  const how = there
    ? `On the computer that runs it, in purrclaws' folder:\n\n    (umask 077; cat > ${there})    # paste the key, press Enter, then Ctrl-D\n    docker compose restart`
    : `It belongs in ${glmKeyFile()}`;
  return `${why}\n\n${none ? "purrclaws has no Z.ai key yet." : "Z.ai refused purrclaws' key."} ${how}`;
}

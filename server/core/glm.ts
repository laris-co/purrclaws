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
 * Why a turn on thClaws or omp failed, in the engine's words. When it is the key those lead astray ("set
 * ANTHROPIC_API_KEY", "Use /login"): then it says too what is wrong with purrclaws' own, none or refused, and what to do.
 */
export function failure(why: string, env: Record<string, string>): string {
  const said = why.trim();
  const none = !env.ZAI_API_KEY && /api key|no model/i.test(said);
  const refused = Boolean(env.ZAI_API_KEY) && env.ZAI_API_KEY === glmKey() && /\b401\b/.test(said);
  if (!none && !refused) return said;
  // in a container only the computer around it can change the file: compose.yaml says where it is there
  const there = process.env.PURRCLAWS_GLM_KEY_ON_HOST;
  if (!there) return none ? `${said}\npurrclaws has no GLM key: ${glmKeyFile()} is missing or empty. With the key in that file the next message works.` : `${said}\nZ.ai refused the GLM key in ${glmKeyFile()}. With the right one in that file the next message works.`;
  return `${said}\n\n${none ? "purrclaws has no GLM key yet." : "Z.ai refused purrclaws' GLM key."} On the computer that runs it, in purrclaws' folder:\n\n    (umask 077; cat > ${there})    # paste the key, press Enter, then Ctrl-D\n    docker compose restart`;
}

// Where the CLI keeps its own few files, and what a folder is on this computer. Everything about sessions, teams and
// engines is the server's: the CLI asks it.
import { realpathSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

/** ~/.config/purrbot, or the folder PURRBOT_DATA_DIR names (a test, a second install) */
export const dataDir = (...parts: string[]) => join(process.env.PURRBOT_DATA_DIR || join(homedir(), ".config", "purrbot"), ...parts);

/** a folder with its links resolved (on macOS /tmp is /private/tmp): the name the engines and herdr know it by */
export function realCwd(cwd: string): string {
  try {
    return realpathSync(cwd);
  } catch {
    return cwd;
  }
}

/** the root of the git checkout that holds dir (a linked worktree's own), or null: not in git, or no git here */
export function gitRoot(dir: string): string | null {
  try {
    const p = Bun.spawnSync(["git", "-C", dir, "rev-parse", "--show-toplevel"], { stdout: "pipe", stderr: "ignore" });
    return (p.exitCode === 0 && p.stdout.toString().trim()) || null;
  } catch {
    return null;
  }
}

/** a path with the home folder as ~ */
export const tilde = (p: string) => {
  const home = homedir();
  return p === home || p.startsWith(`${home}/`) ? `~${p.slice(home.length)}` : p;
};

/** a link as a QR code for a terminal */
export function qrText(link: string): string {
  // loaded when a code is drawn: a checkout without node_modules (maw purr) runs every other command
  const { renderUnicodeCompact } = require("uqr") as typeof import("uqr");
  return renderUnicodeCompact(link, { ecc: "M", border: 2 });
}

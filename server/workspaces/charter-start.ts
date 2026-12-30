// The team that comes with the app (issue #4). PURRBOT_CHARTER points at a charter (teams.ts); it is read at every start,
// so a fresh install opens with a team, and a charter that was changed shows its change after a restart.
//
// Which folder is the charter: PURRBOT_CHARTER itself when it is a git repository of its own. When it is not (the one in
// the image is read-only and has no history), the first start copies it to ~/charter (PURRBOT_CHARTER_HOME), makes that
// a repository, and uses the copy from then on: people change it there, "Add a member" commits to it, and a newer image
// never writes over it.
//
// What a start does: with no workspace yet, every team of the charter is imported and its members' homes are made. Later
// starts read the teams again; what somebody changed in the app stays (imports.ts). A team whose workspace somebody
// deleted stays deleted, and a server that already has teams of its own is left alone. Nothing here may stop the server:
// a charter that cannot be read is said in the log and on the Team page, and the team stays as it was.
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { git, identity } from "../core/git";
import { listImports } from "./imports";
import { expandPath, readTeams, setCharterInUse } from "./teams";
import { getWorkspace, idFor, importWorkspace, listWorkspaces } from "./workspaces";

const isCharter = (dir: string) => existsSync(join(dir, "teams"));

// files and folders only, each with this person's own rights: a copy of read-only files must be one that can be edited
function copyTree(from: string, to: string) {
  mkdirSync(to, { recursive: true });
  for (const f of readdirSync(from)) {
    if (f === ".git") continue;
    const a = join(from, f), b = join(to, f);
    if (statSync(a).isDirectory()) copyTree(a, b);
    else writeFileSync(b, readFileSync(a));
  }
}

/** the charter folder this server uses for `from`: itself, or its copy, made when it is not there yet */
export function takeCharter(from: string, copy: string): { dir: string; made: boolean } {
  if (!isCharter(from)) throw new Error(`PURRBOT_CHARTER is ${from}, which has no teams/ folder: point it at a charter (charter/README.md)`);
  if (existsSync(join(from, ".git"))) return { dir: from, made: false };
  const empty = !existsSync(copy) || !readdirSync(copy).length;
  if (empty) copyTree(from, copy);
  else if (!isCharter(copy)) throw new Error(`${copy} is there already and is not a charter (no teams/ in it): move it away, or set PURRBOT_CHARTER_HOME to another folder`);
  if (!existsSync(join(copy, ".git"))) {
    git(copy, ["init", "-q", "-b", "main"]);
    git(copy, ["add", "-A"]);
    git(copy, [...identity(copy), "-c", "commit.gpgsign=false", "commit", "-q", "-m", "The team charter that came with purrclaws"]);
  }
  return { dir: copy, made: empty };
}

/** read the charter's teams into their workspaces, as a start does; what happened, one line each */
export function readCharter(dir: string): string[] {
  const teams = readTeams(dir).teams;
  const all = listImports();
  const mine = all.filter((r) => r.source.type === "charter" && r.source.path === dir);
  if (!mine.length && (all.length || listWorkspaces().length)) return [`${dir}: not read, this server has teams already (Workspaces > Import a team brings it in)`];
  const out: string[] = [];
  const bring = (team: string | undefined, name: string) => {
    try {
      const ws = importWorkspace({ type: "charter", path: dir, team, name, save: true });
      const engines = [...new Set(ws.bots.map((b) => b.engine).filter(Boolean))].join(", ");
      out.push(`${ws.name}: ${ws.bots.length} ${ws.bots.length === 1 ? "member" : "members"}${engines ? ` on ${engines}` : ""}${ws.changes ? (ws.changes.length ? `; ${ws.changes.join("; ")}` : ", nothing changed") : ", new here"}`);
    } catch (e) {
      out.push(`${name}: not read, so the team is as it was. ${(e as Error).message}`);
    }
  };
  for (const r of mine) {
    const ws = getWorkspace(r.workspace);
    if (!ws) out.push(`${r.team ?? r.workspace}: its workspace was deleted here, so it stays away`);
    else bring(r.team, ws.name);
  }
  // a team file that was not there before
  if (!mine.some((r) => !r.team))
    for (const t of teams) {
      if (mine.some((r) => r.team === t.name)) continue;
      let name = t.name;
      for (let n = 2; getWorkspace(idFor(name, dir)); n++) name = `${t.name} ${n}`;
      bring(t.name, name);
    }
  if (!out.length) out.push(`${dir}: no team in it that can be read (POST /api/workspaces/check says what is wrong)`);
  return out;
}

/** at the server's start (app.ts), before it listens: the first page a person opens has the team */
export function startCharter(env: Record<string, string | undefined> = process.env): string[] {
  if (!env.PURRBOT_CHARTER) return [];
  try {
    const from = expandPath(env.PURRBOT_CHARTER).replace(/\/+$/, "");
    const { dir, made } = takeCharter(from, expandPath(env.PURRBOT_CHARTER_HOME || join(homedir(), "charter")).replace(/\/+$/, ""));
    setCharterInUse(dir);
    return [...(made ? [`${dir}: made from ${from}, a git repository of its own`] : []), ...readCharter(dir)];
  } catch (e) {
    return [(e as Error).message];
  }
}

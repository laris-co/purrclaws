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
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { dataDir } from "../core/datadir";
import { git, hasCommit, identity } from "../core/git";
import { listImports, sameTeam } from "./imports";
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

// A server may be stopped in the middle of its first start, and half a charter must never be taken for the whole one. So
// the copy is made in PART, with its first commit; READY is the name it gets when it is complete; then it moves up. All
// of it inside the folder, which may be a disk of its own. The Rust server does the same with the same names: a start
// that one of them did not finish, the other one does.
const PART = ".purrclaws-part";
const READY = ".purrclaws-ready";
function makeCopy(from: string, to: string) {
  const part = join(to, PART), ready = join(to, READY);
  if (!existsSync(ready)) {
    rmSync(part, { recursive: true, force: true }); // ours, and half
    copyTree(from, part);
    commitAll(part);
    renameSync(part, ready);
  }
  for (const f of readdirSync(ready)) renameSync(join(ready, f), join(to, f));
  rmdirSync(ready);
}

// the folder's own repository with everything in it committed; null, or why there is none (a machine without git). A
// team can be read without it: what needs it says so when somebody asks (Add a member, the commit beside the files)
function commitAll(dir: string): string | null {
  // its own .git: a home folder can be a repository too, and git looks upwards
  if (existsSync(join(dir, ".git")) && hasCommit(dir)) return null;
  try {
    git(dir, ["init", "-q", "-b", "main"]);
    git(dir, ["add", "-A"]);
    git(dir, [...identity(dir), "-c", "commit.gpgsign=false", "commit", "-q", "-m", "The team charter that came with purrclaws"]);
    return null;
  } catch (e) {
    return (e as Error).message;
  }
}

/** the charter folder this server uses for `from`: itself, or its copy, made when it is not there yet; `trouble`: what is
 *  wrong with that folder, which does not keep its teams from being read */
export function takeCharter(from: string, copy: string): { dir: string; made: boolean; trouble: string | null } {
  if (!isCharter(from)) throw new Error(`PURRBOT_CHARTER is ${from}, which has no teams/ folder: point it at a charter (charter/README.md)`);
  if (existsSync(join(from, ".git"))) return { dir: from, made: false, trouble: null };
  const made = existsSync(join(copy, READY)) || !existsSync(copy) || readdirSync(copy).every((f) => f === PART);
  if (made) makeCopy(from, copy);
  else if (!isCharter(copy)) throw new Error(`${copy} is there already and is not a charter (no teams/ in it): move it away, or set PURRBOT_CHARTER_HOME to another folder`);
  const why = commitAll(copy);
  return { dir: copy, made, trouble: why && `${copy} has no history, so nobody can add a member on the page: ${why}` };
}

/** read the charter's teams into their workspaces, as a start does; what happened, one line each */
export function readCharter(dir: string): string[] {
  const teams = readTeams(dir).teams;
  const all = listImports();
  const mine = all.filter((r) => r.source.type === "charter" && r.source.path === dir);
  // a team of this charter without a record of its import: the start that brought it was cut off before it wrote one
  for (const w of listWorkspaces()) {
    if (w.source.type !== "charter" || w.source.path !== dir || all.some((r) => r.workspace === w.id)) continue;
    const its = getWorkspace(w.id)?.teams ?? [];
    mine.push({ workspace: w.id, team: its.length === 1 ? its[0].name : undefined, source: w.source, at: w.importedAt, members: {} });
  }
  if (!mine.length && (all.length || listWorkspaces().length)) return [`${dir}: not read, this server has teams already (Workspaces > Import a team brings it in)`];
  const out: string[] = [];
  const bring = (what: { workspace: string; team?: string } | { team: string; name: string }, called: string) => {
    try {
      const ws = importWorkspace({ type: "charter", path: dir, save: true, ...what });
      const engines = [...new Set(ws.bots.map((b) => b.engine).filter(Boolean))].join(", ");
      const news = ws.changes ?? [];
      out.push(`${ws.name}: ${ws.bots.length} ${ws.bots.length === 1 ? "member" : "members"}${engines ? ` on ${engines}` : ""}${"name" in what ? ", new here" : news.length ? "" : ", nothing changed"}${news.map((n) => `; ${n}`).join("")}`);
    } catch (e) {
      out.push(`${called}: not read, so the team is as it was. ${(e as Error).message}`);
    }
  };
  for (const r of mine) {
    const ws = getWorkspace(r.workspace);
    if (!ws) out.push(`${r.team ?? r.workspace}: its workspace was deleted here, so it stays away`);
    else bring({ workspace: ws.id, team: r.team }, ws.name);
  }
  // a team file that was not there before
  if (!mine.some((r) => !r.team)) {
    const known = new Set(mine.map((r) => sameTeam(teams, r)?.file));
    for (const t of teams) {
      if (known.has(t.file)) continue;
      let name = t.name;
      for (let n = 2; getWorkspace(idFor(name, dir)); n++) name = `${t.name} ${n}`;
      bring({ team: t.name, name }, name);
    }
  }
  if (!out.length) out.push(`${dir}: no team in it that can be read (POST /api/workspaces/check says what is wrong)`);
  return out;
}

// Two servers that start on one home at the same moment would make the copy into each other's hands: the second waits
// until the first is done (a tenth of a second). A server killed in between leaves its lock: older than this it is nobody's.
const LOCK_MS = 5000;
function oneAtATime<T>(work: () => T): T {
  const lock = dataDir("charter.lock");
  mkdirSync(dirname(lock), { recursive: true });
  for (const since = Date.now(); ; Bun.sleepSync(50)) {
    try {
      mkdirSync(lock);
      break;
    } catch (e) {
      if ((e as { code?: string }).code !== "EEXIST") throw e;
      const age = Date.now() - (statSync(lock, { throwIfNoEntry: false })?.mtimeMs ?? Date.now());
      if (age > LOCK_MS || Date.now() - since > LOCK_MS) rmSync(lock, { recursive: true, force: true });
    }
  }
  try {
    return work();
  } finally {
    rmSync(lock, { recursive: true, force: true });
  }
}

/** at the server's start (app.ts), before it listens: the first page a person opens has the team */
export function startCharter(env: Record<string, string | undefined> = process.env): string[] {
  if (!env.PURRBOT_CHARTER?.trim()) return [];
  const at = (s: string) => resolve(expandPath(s.trim()));
  try {
    const from = at(env.PURRBOT_CHARTER), copy = at(env.PURRBOT_CHARTER_HOME?.trim() || join(homedir(), "charter"));
    return oneAtATime(() => {
      const { dir, made, trouble } = takeCharter(from, copy);
      setCharterInUse(dir);
      return [...(made ? [`${dir}: made from ${from}${trouble ? "" : ", a git repository of its own"}`] : []), ...(trouble ? [trouble] : []), ...readCharter(dir)];
    });
  } catch (e) {
    return [(e as Error).message];
  }
}

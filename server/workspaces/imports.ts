// Reading a team again (its charter or team file changed) without losing what somebody changed in the app.
//
// Beside each imported workspace purrclaws keeps what the file said at the last import: workspaces/imports/<id>.json.
// With it, every field of every member has three values: what the file said then, what the app holds now, and what the
// file says now. The rule (charter/README.md tells it to people):
//   - nobody touched the field in the app            the file wins
//   - somebody changed it in the app                 the app wins; the file's new word waits and is named in the changes
//   - a member that left the file                    leaves the team too, unless somebody changed it in the app
//   - a member that was added in the app             stays; once the file has it too, they are one (found by its folder)
//   - the team got another name in the file          it is the same team, with its new name (sameTeam)
// Its folder, sessions and rooms are never touched: a member keeps its id for as long as it is in the team, and the
// workspace keeps its own.
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { dataDir } from "../core/datadir";
import type { Team } from "./teams";
import type { Workspace, WsBot } from "./workspaces";

/** what the source said at the last import, by bot id; `team`: the one team of a charter that was asked for, and the
 *  `file` in teams/ it stands in */
export type ImportRecord = { workspace: string; team?: string; file?: string; source: Workspace["source"]; at: string; members: Record<string, WsBot> };

const recordFile = (id: string) => dataDir("workspaces", "imports", `${id}.json`);
export function readImport(id: string): ImportRecord | null {
  try {
    return JSON.parse(readFileSync(recordFile(id), "utf8")) as ImportRecord;
  } catch {
    return null;
  }
}
/** every import this server remembers, also of a workspace somebody deleted since */
export function listImports(): ImportRecord[] {
  try {
    return readdirSync(dataDir("workspaces", "imports"))
      .filter((f) => f.endsWith(".json"))
      .sort()
      .flatMap((f) => readImport(f.replace(/\.json$/, "")) ?? []);
  } catch {
    return [];
  }
}
export function writeImport(r: ImportRecord) {
  const f = recordFile(r.workspace);
  mkdirSync(dirname(f), { recursive: true });
  writeFileSync(`${f}.tmp`, JSON.stringify(r, null, 2));
  renameSync(`${f}.tmp`, f);
}

/**
 * The team of a charter that an import was of, whatever it is called there now. A team is known by its file: people change
 * its name first of all. Without that file, by its name; and when somebody gave the file and the team new names in one go,
 * by who is in it, unless another workspace has that team.
 */
export function sameTeam(teams: Team[], r: Pick<ImportRecord, "workspace" | "team" | "file" | "source" | "members">): Team | undefined {
  const known = teams.find((t) => t.file === r.file) ?? teams.find((t) => t.name === r.team);
  // its file is still there and cannot be read now (a mistake in it): then it is that one, not somebody who looks like it
  if (known || (r.file && existsSync(join(r.source.path, "teams", r.file)))) return known;
  const homes = new Set(Object.values(r.members ?? {}).map((b) => folder(b.cwd)));
  const others = listImports().filter((o) => o.workspace !== r.workspace && o.source.path === r.source.path);
  return teams.find((t) => !others.some((o) => o.file === t.file || o.team === t.name) && t.members.some((m) => m.body && homes.has(folder(m.body))));
}

// the fields a file says something about; the rest of a bot (its id, its main session) is the app's own
const FIELDS = ["name", "title", "aliases", "team", "chief", "soul", "engine", "model", "cwd", "machine", "token", "session", "tokenRef", "stateDir", "discord", "sleep", "quietMin"] as const;
type Field = (typeof FIELDS)[number];
// nothing, "", false and an empty list are the same: "the file does not say"
const plain = (v: unknown) => (v === undefined || v === null || v === "" || v === false || (Array.isArray(v) && !v.length) ? null : v);
const same = (a: unknown, b: unknown) => JSON.stringify(plain(a)) === JSON.stringify(plain(b));
const folder = (p: string) => p.replace(/\/+$/, "");
const shown = (k: Field, v: unknown) => (plain(v) === null ? "nothing" : k === "soul" ? "another soul" : Array.isArray(v) ? v.join(", ") : `"${String(v)}"`);

/** `next` (the file, just read) into `prev` (the workspace as the app has it); `base` is what the file said last time */
export function mergeImport(prev: Workspace, next: Workspace, base: Record<string, WsBot>): { ws: Workspace; changes: string[]; members: Record<string, WsBot> } {
  const changes: string[] = [];
  const members: Record<string, WsBot> = {}; // the new base, by the ids the members keep
  const left = new Map(prev.bots.map((b) => [b.id, b]));
  const bots: WsBot[] = [];
  const [had, has] = [prev.teams, next.teams].map((t) => (t.length === 1 ? t[0] : null));
  if (had && has && had.name !== has.name) changes.push(`the team is called "${has.name}" now (it was "${had.name}")`);
  if (had && has && !same(had.brief, has.brief)) changes.push("a new purpose");
  // who is who: everybody by the name in the charter first, the others by their folder, and last by the id. The id says
  // nothing about two members of a charter: names without English letters are "cats" and "cats-2" by their place in the file
  const who = new Map<WsBot, WsBot>();
  const pair = (ok: (n: WsBot, b: WsBot) => boolean) => {
    for (const n of next.bots) {
      const p = who.has(n) ? undefined : [...left.values()].find((b) => ok(n, b));
      if (p) (who.set(n, p), left.delete(p.id));
    }
  };
  pair((n, b) => Boolean(n.member) && b.member === n.member && b.team === n.team);
  pair((n, b) => Boolean(n.member) && b.member === n.member); // the team has another name now
  pair((n, b) => folder(b.cwd) === folder(n.cwd));
  pair((n, b) => b.id === n.id && !(b.member && n.member));
  for (const n of next.bots) {
    const p = who.get(n);
    if (!p) {
      let id = n.id;
      while (prev.bots.some((b) => b.id === id) || bots.some((b) => b.id === id)) id += "-2";
      bots.push({ ...n, id });
      members[id] = { ...n, id };
      changes.push(`${n.name} joined`);
      continue;
    }
    members[p.id] = { ...n, id: p.id };
    const was = base[p.id];
    const b: WsBot = { ...p, member: n.member };
    for (const k of FIELDS) {
      if (same(p[k], n[k])) continue;
      // a member the file never named (added in the app) keeps what it has; what it has not comes from the file
      const mine = was ? !same(p[k], was[k]) : plain(p[k]) !== null;
      if (!mine) {
        (b as Record<string, unknown>)[k] = n[k];
        if (k !== "team" || !has) changes.push(k === "soul" ? `${b.name}: a new soul` : `${b.name}: ${k} ${shown(k, p[k])} → ${shown(k, n[k])}`);
      } else if (!was || !same(n[k], was[k])) changes.push(`${b.name}: ${k} stays as it was set in the app (the file says ${shown(k, n[k])})`);
    }
    bots.push(b);
  }
  for (const p of left.values()) {
    const was = base[p.id];
    if (was && FIELDS.every((k) => same(p[k], was[k]))) {
      changes.push(`${p.name} left the team (its folder ${p.cwd} stays)`);
      continue;
    }
    // said once: from now on it is a member of the app's own
    if (was) changes.push(`${p.name} is not in the file any more; it stays, because it was changed in the app`);
    bots.push(p);
  }
  return { ws: { ...next, id: prev.id, bots }, changes, members };
}

// Reading a team again (its charter or team file changed) without losing what somebody changed in the app.
//
// Beside each imported workspace purrclaws keeps what the file said at the last import: workspaces/imports/<id>.json.
// With it, every field of every member has three values: what the file said then, what the app holds now, and what the
// file says now. The rule (charter/README.md tells it to people):
//   - nobody touched the field in the app            the file wins
//   - somebody changed it in the app                 the app wins; the file's new word waits and is named in the changes
//   - a member that left the file                    leaves the team too, unless somebody changed it in the app
//   - a member that was added in the app             stays; once the file has it too, they are one (found by its folder)
// Its folder, sessions and rooms are never touched: a member keeps its id for as long as it is in the team.
import { mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { dataDir } from "../core/datadir";
import type { Workspace, WsBot } from "./workspaces";

/** what the source said at the last import, by bot id; `team`: the one team of a charter that was asked for */
export type ImportRecord = { workspace: string; team?: string; source: Workspace["source"]; at: string; members: Record<string, WsBot> };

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
  for (const n of next.bots) {
    const p = left.get(n.id) ?? [...left.values()].find((b) => folder(b.cwd) === folder(n.cwd));
    if (!p) {
      let id = n.id;
      while (prev.bots.some((b) => b.id === id) || bots.some((b) => b.id === id)) id += "-2";
      bots.push({ ...n, id });
      members[id] = { ...n, id };
      changes.push(`${n.name} joined`);
      continue;
    }
    left.delete(p.id);
    members[p.id] = { ...n, id: p.id };
    const was = base[p.id];
    const b: WsBot = { ...p, member: n.member };
    for (const k of FIELDS) {
      if (same(p[k], n[k])) continue;
      // a member the file never named (added in the app) keeps what it has; what it has not comes from the file
      const mine = was ? !same(p[k], was[k]) : plain(p[k]) !== null;
      if (!mine) {
        (b as Record<string, unknown>)[k] = n[k];
        changes.push(k === "soul" ? `${b.name}: a new soul` : `${b.name}: ${k} ${shown(k, p[k])} → ${shown(k, n[k])}`);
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
  return { ws: { ...next, id: prev.id, name: prev.name, bots }, changes, members };
}

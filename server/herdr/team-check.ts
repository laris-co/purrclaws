// Team check (Nat 2026-12-07: "drag ไฟล์ เป็น team เป็นไฟล์ zip อะไร เข้าไปแล้ว แล้วเรามี compiler ในการ compile check ได้ป่ะ?
// แล้วก็ import เลย"): before a dropped file becomes a workspace, say what kind it is and what is wrong with it, the way a
// compiler would: errors stop the import, warnings do not. Four shapes come in:
//   - a team file (YAML: defaults + teams + bots, workspaces.ts fromFleet)
//   - an OpenBot agent import (openbot-import.json, or a zip holding it)
//   - a zip holding ONE team file (a team folder zipped up): it is unpacked next to the upload and checked as YAML
//   - a charter: a folder with teams/<team>.yaml and oracles/<name>/config.yaml (teams.ts)
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { homedir } from "node:os";
import { engineProblem, engineViews, hasClaude, onClaudeCode } from "../engines/registry";
import { quietOf, sleepOf } from "../sessions/keep";
import { configPath, isMap, isTeam, nameOf, readTeams, stem, type Yaml } from "../workspaces/teams";

export type CheckLine = { level: "error" | "warning"; where: string; text: string };
export type TeamCheck = {
  type: "fleet" | "openbot" | "charter" | null; // what to import it as; null when nothing in it can be imported
  path: string; // the file to import (for a zip with a team file inside: the unpacked YAML)
  from?: string; // the zip it came out of
  bots: number;
  teams: number;
  lines: CheckLine[];
  ok: boolean; // no errors
};

const SOUL_MAX = 2000; // workspaces.ts cuts a soul here
// the keys workspaces.ts fromFleet reads; anything else is ignored on import, so it is a warning
const BOT_KEYS = new Set(["name", "title", "aliases", "team", "chief", "soul", "engine", "model", "cwd", "session", "sleep", "quiet"]);
const TOP_KEYS = new Set(["defaults", "teams", "bots", "version"]);
const DEFAULT_KEYS = new Set(["team", "session", "sleep", "quiet", "engine", "model"]);

const unzipList = (zip: string) =>
  Bun.spawnSync(["unzip", "-Z1", zip], { stdout: "pipe", stderr: "pipe" })
    .stdout.toString()
    .split("\n")
    .map((s) => s.trim())
    .filter((s) => s && !s.endsWith("/") && !s.startsWith("__MACOSX/") && !basename(s).startsWith("._"));

type Add = (where: string, text: string) => void;

// what one place in a file says about how somebody runs (`at` names a key there): a word it cannot be is an error
function checkWords(o: Yaml, at: (key: string) => string, err: Add) {
  const engine = engineProblem(o.engine);
  if (engine) err(at("engine"), engine);
  if (o.sleep !== undefined && !sleepOf(o.sleep)) err(at("sleep"), `"${o.sleep}" is not adhoc, short or longrun`);
  if (o.quiet !== undefined && !quietOf(o.quiet)) err(at("quiet"), `"${o.quiet}" is not minutes (240, "90m", "4h")`);
}
// a list or a number where a text belongs is read as nothing: the member would lose its soul or its model without a word
function checkTexts(o: Yaml, at: (key: string) => string, err: Add) {
  for (const k of ["soul", "model", "display", "body", "machine"]) if (o[k] !== undefined && o[k] !== null && typeof o[k] !== "string") err(at(k), "must be text");
}
// what a member ends up with, its team's defaults included: a model of the other kind of engine, and a long run on one
// that cannot live in a herdr pane, do not do what the file says
function checkFit(o: { engine?: unknown; model?: unknown; sleep?: unknown }, at: (key: string) => string, warn: Add) {
  if (engineProblem(o.engine)) return;
  const views = engineViews();
  const on = views.find((e) => (o.engine ? e.id === o.engine : e.default));
  const claude = on ? onClaudeCode(on.id) : hasClaude();
  const model = typeof o.model === "string" ? o.model : "";
  if (claude && /fable/i.test(model)) warn(at("model"), "Fable: a bot's own model counts as chosen, so this member runs on Fable (leave model out and it runs on the machine's model, else sonnet)");
  else if (claude && model.includes("/") && !model.startsWith("claude/")) warn(at("model"), `"${model}" is not a Claude model; it runs on the default`);
  else if (!claude && model && (!model.includes("/") || /^(claude|codex)\//.test(model))) warn(at("model"), `"${model}" is not a model of ${on?.label ?? "thClaws"}, which takes provider/id (zai/glm-5.4); it runs on the default`);
  if (!claude && sleepOf(o.sleep) === "longrun") warn(at("sleep"), `longrun keeps Claude Code open in a herdr pane; on ${on?.label ?? "thClaws"} a member wakes for each message`);
}

/** `team`: of a charter, only this one is checked */
export function checkTeamFile(input: string, team?: string): TeamCheck {
  const path = input.replace(/^~/, homedir());
  const out: TeamCheck = { type: null, path, bots: 0, teams: 0, lines: [], ok: false };
  const err = (where: string, text: string) => out.lines.push({ level: "error", where, text });
  const warn = (where: string, text: string) => out.lines.push({ level: "warning", where, text });
  const done = () => ({ ...out, ok: out.type !== null && !out.lines.some((l) => l.level === "error") });
  if (!existsSync(path)) return err("file", `not found: ${path}`), done();
  if (statSync(path).isDirectory()) return checkCharter(path, team, out, err, warn, done);
  const lower = path.toLowerCase();

  if (lower.endsWith(".zip")) {
    const names = unzipList(path);
    if (!names.length) return err("zip", "not a zip, or an empty one"), done();
    if (names.includes("openbot-import.json")) return checkOpenBot(path, out, err, warn, done);
    const yamls = names.filter((n) => /\.ya?ml$/i.test(n));
    if (!yamls.length) return err("zip", `no openbot-import.json and no team file (.yaml) inside: ${names.slice(0, 6).join(", ")}${names.length > 6 ? " …" : ""}`), done();
    // one team file per zip; with several, the one at the top (or named team.yaml) when that is clear
    const top = yamls.filter((n) => !n.includes("/"));
    const pick = yamls.length === 1 ? yamls[0] : (yamls.find((n) => /(^|\/)team\.ya?ml$/i.test(n)) ?? (top.length === 1 ? top[0] : null));
    if (!pick) return err("zip", `${yamls.length} team files inside (${yamls.join(", ")}); zip one, or name it team.yaml`), done();
    const dir = join(dirname(path), `${basename(path).replace(/\.zip$/i, "")}-unzipped`);
    mkdirSync(dir, { recursive: true });
    const text = Bun.spawnSync(["unzip", "-p", path, pick], { stdout: "pipe", stderr: "pipe" }).stdout.toString();
    const file = join(dir, basename(pick));
    writeFileSync(file, text);
    out.from = path;
    out.path = file;
    if (yamls.length > 1) warn("zip", `${yamls.length} YAML files inside; checked ${pick}`);
    return checkFleetText(text, pick, out, err, warn, done);
  }
  if (lower.endsWith(".json")) return checkOpenBot(path, out, err, warn, done);
  if (/\.ya?ml$/.test(lower)) return checkFleetText(readFileSync(path, "utf8"), basename(path), out, err, warn, done);
  return err("file", "not a team file: drop a .yaml team file, an OpenBot .zip / .json, or a zip with one team file"), done();
}

function checkCharter(dir: string, team: string | undefined, out: TeamCheck, err: Add, warn: Add, done: () => TeamCheck): TeamCheck {
  if (!existsSync(join(dir, "teams"))) return err("folder", `not a charter: no teams/ in ${dir}`), done();
  out.type = "charter";
  // one file's YAML, or why there is none (a link to a file this machine does not have is no mistake of the charter). A
  // file with nothing in it yet, or with comments only, says nothing: every key of a member is optional
  const parse = (rel: string): { doc: Yaml; problem?: undefined } | { doc?: undefined; problem: string; missing?: boolean } => {
    try {
      const d = Bun.YAML.parse(readFileSync(join(dir, rel), "utf8")) ?? {};
      return isMap(d) ? { doc: d } : { problem: "is not a YAML map" };
    } catch (e) {
      const missing = (e as { code?: string }).code === "ENOENT";
      return { problem: missing ? "is a link to a file that is not on this machine" : `YAML does not parse: ${(e as Error).message}`, missing };
    }
  };
  const read = readTeams(dir).teams;
  const folders = new Map<string, { name: string; file: string }>(); // two members in one folder would share their sessions
  const called = new Map<string, string>(); // two teams of one name (a copied file) would be read as one team
  const broken: [string, string][] = [];
  const nobody: [string, string][] = []; // the fleet's teams/ has a file that is no team, and a team with nobody in it yet
  for (const f of readdirSync(join(dir, "teams")).filter((x) => x.endsWith(".yaml")).sort()) {
    const file = `teams/${f}`;
    const got = parse(file);
    if (!got.doc) {
      if (got.missing) warn(file, got.problem);
      else broken.push([file, got.problem]);
      continue;
    }
    const doc = got.doc;
    if (team && !isTeam({ name: nameOf(doc), file: f }, team)) continue;
    if (!Array.isArray(doc.members) || !doc.members.length) {
      nobody.push([`${file} members`, doc.members === undefined ? "no members: list" : "must be a list with somebody in it"]);
      continue;
    }
    out.teams++;
    const title = nameOf(doc) || stem(f);
    if (called.has(title)) err(`${file} name`, `"${title}" is the name of ${called.get(title)} too: give one of them another`);
    else called.set(title, file);
    checkWords(doc, (k) => `${file} ${k}`, err);
    const names = new Set<string>();
    doc.members.forEach((m: unknown, i: number) => {
      const name = isMap(m) ? nameOf(m) : "";
      const line = `${file} members[${i}]${name ? ` ${name}` : ""}`;
      if (!isMap(m)) return err(line, "must be a map (name:, role:, ...)");
      if (!name) return err(line, "needs a name");
      if (names.has(name)) return err(line, "is in the list twice");
      if (/[/\\]/.test(name) || /^\.+$/.test(name)) return err(line, "a member's name is a folder's name too: no / in it, and not only dots");
      names.add(name);
      out.bots++;
      checkWords(m, (k) => `${line} ${k}`, err);
      checkTexts(m, (k) => `${line} ${k}`, err);
      const own = configPath(dir, doc, name);
      const config = own?.startsWith(`${dir}/`) ? own.slice(dir.length + 1) : null;
      const cfg = config ? parse(config) : null;
      if (cfg?.problem) return err(config!, cfg.problem);
      const at = config ?? line;
      if (cfg?.doc) (checkWords(cfg.doc, (k) => `${at} ${k}`, err), checkTexts(cfg.doc, (k) => `${at} ${k}`, err));
      const whole = read.find((t) => t.file === f)?.members.find((x) => x.name === name); // with everything that was said about it
      checkFit({ engine: whole?.engine ?? undefined, model: whole?.model ?? undefined, sleep: whole?.sleep ?? undefined }, (k) => `${at} ${k}`, warn);
      if ((whole?.soul?.length ?? 0) > SOUL_MAX) warn(`${at} soul`, `${whole!.soul!.length} characters; cut to ${SOUL_MAX}`);
      if (!whole?.body) return warn(line, "has no folder, so it is left out: give the team a rule (bodies: ~/team/{name}) or this member a body:");
      if (!whole.body.startsWith("/")) return err(line, `its folder "${whole.body}" is not an absolute path (/... or ~/...)`);
      const other = folders.get(whole.body);
      if (!other) folders.set(whole.body, { name, file });
      else if (other.file === file) err(line, `has the same folder as ${other.name}: ${whole.body}`);
      else if (other.name !== name) warn(line, `has the same folder as ${other.name} in ${other.file}, so they share their chats: ${whole.body}`); // the same name: one member of two teams
    });
    if (doc.lead && !names.has(String(doc.lead))) warn(`${file} lead`, `"${doc.lead}" is not a member`);
  }
  // a file that cannot be read stops the import of the whole charter, or of a team that is nowhere else in it; one that
  // gives no team is a mistake only when it is the team somebody asked for, or when there is no other
  for (const [file, why] of broken) (team && out.teams ? warn : err)(file, why);
  for (const [where, why] of nobody) (team || !out.teams ? err : warn)(where, why);
  if (!out.teams && !broken.length && !nobody.length) err("teams/", team ? `no team "${team}" in ${dir}` : "no team file (teams/<team>.yaml)");
  return done();
}

function checkFleetText(text: string, name: string, out: TeamCheck, err: Add, warn: Add, done: () => TeamCheck): TeamCheck {
  let d: unknown;
  try {
    d = Bun.YAML.parse(text);
  } catch (e) {
    return err(name, `YAML does not parse: ${(e as Error).message}`), done();
  }
  if (!d || typeof d !== "object" || Array.isArray(d)) return err(name, "the file is not a YAML map (expected defaults:, teams:, bots:)"), done();
  out.type = "fleet";
  const doc = d as Record<string, unknown>;
  for (const k of Object.keys(doc)) if (!TOP_KEYS.has(k)) warn(name, `unknown key "${k}" (purrbot reads defaults, teams, bots; ignored)`);
  const defaults = (doc.defaults ?? {}) as Record<string, unknown>;
  if (doc.defaults !== undefined && (typeof doc.defaults !== "object" || Array.isArray(doc.defaults))) err("defaults", "must be a map");
  else {
    for (const k of Object.keys(defaults)) if (!DEFAULT_KEYS.has(k)) warn("defaults", `unknown key "${k}" (ignored)`);
    checkWords(defaults, (k) => `defaults.${k}`, err);
  }
  const teams = Array.isArray(doc.teams) ? (doc.teams as Record<string, unknown>[]) : [];
  if (doc.teams !== undefined && !Array.isArray(doc.teams)) err("teams", "must be a list");
  const teamNames = new Set(teams.map((t) => String(t?.name ?? "")).filter(Boolean));
  teams.forEach((t, i) => !t?.name && err(`teams[${i}]`, "a team needs a name"));
  out.teams = teamNames.size;
  if (!Array.isArray(doc.bots)) return err("bots", doc.bots === undefined ? "no bots: list (nothing to import)" : "must be a list"), done();
  const bots = doc.bots as Record<string, unknown>[];
  out.bots = bots.length;
  if (!bots.length) err("bots", "the list is empty");
  const names = new Map<string, number>();
  const folders = new Map<string, number>();
  bots.forEach((b, i) => {
    const at = `bots[${i}]${b && typeof b === "object" && b.name ? ` ${b.name}` : ""}`;
    if (!b || typeof b !== "object" || Array.isArray(b)) return err(at, "must be a map (name:, soul:, ...)");
    for (const k of Object.keys(b)) if (!BOT_KEYS.has(k)) warn(at, `unknown key "${k}" (ignored)`);
    const nm = typeof b.name === "string" ? b.name.trim() : "";
    if (!nm) err(at, "needs a name");
    else if (names.has(nm)) err(at, `same name as bots[${names.get(nm)}]`);
    else names.set(nm, i);
    if (b.cwd !== undefined) {
      const c = String(b.cwd);
      if (folders.has(c)) err(at, `same folder (cwd) as bots[${folders.get(c)}]: two bots would share one session folder`);
      else folders.set(c, i);
      if (!c.startsWith("/") && !c.startsWith("~")) err(`${at}.cwd`, `"${c}" is not an absolute path (/... or ~/...)`);
    }
    checkWords(b, (k) => `${at}.${k}`, err);
    const engine = b.engine ?? defaults.engine;
    checkFit({ engine, model: b.model ?? (engine === defaults.engine ? defaults.model : undefined), sleep: b.sleep ?? defaults.sleep }, (k) => `${at}.${k}`, warn);
    if (b.quiet !== undefined && (sleepOf(b.sleep) ?? sleepOf(defaults.sleep)) !== "longrun") warn(`${at}.quiet`, "quiet only applies to a long-run member");
    if (typeof b.soul === "string" && b.soul.length > SOUL_MAX) warn(`${at}.soul`, `${b.soul.length} characters; cut to ${SOUL_MAX}`);
    if (b.soul !== undefined && typeof b.soul !== "string") err(`${at}.soul`, "must be text");
    if (!b.soul) warn(at, "no soul: it answers as the plain engine");
    const team = (b.team ?? defaults.team) as string | undefined;
    if (team && teamNames.size && !teamNames.has(team)) warn(`${at}.team`, `team "${team}" is not in teams:`);
    if (b.chief && !team) warn(at, "chief: true without a team");
  });
  return done();
}

function checkOpenBot(path: string, out: TeamCheck, err: Add, warn: Add, done: () => TeamCheck): TeamCheck {
  const text = path.toLowerCase().endsWith(".zip")
    ? Bun.spawnSync(["unzip", "-p", path, "openbot-import.json"], { stdout: "pipe", stderr: "pipe" }).stdout.toString()
    : readFileSync(path, "utf8");
  let m: { format?: string; version?: number; agents?: { key?: string; name?: string; description?: string }[]; channels?: { name?: string; members?: string[]; lead?: string }[] };
  try {
    m = JSON.parse(text);
  } catch (e) {
    return err("openbot-import.json", `JSON does not parse: ${(e as Error).message}`), done();
  }
  if (m.format !== "openbot-agent-import") return err("openbot-import.json", `format is ${m.format ?? "missing"}, expected openbot-agent-import`), done();
  out.type = "openbot";
  if (m.version !== 1) warn("openbot-import.json", `version ${m.version ?? "missing"}; purrbot reads version 1`);
  const agents = m.agents ?? [];
  out.bots = agents.length;
  out.teams = (m.channels ?? []).length;
  if (!agents.length) err("agents", "no agents (nothing to import)");
  const keys = new Map<string, number>();
  agents.forEach((a, i) => {
    const at = `agents[${i}]${a.name ? ` ${a.name}` : ""}`;
    if (!a.key) err(at, "needs a key");
    else if (keys.has(a.key)) err(at, `same key as agents[${keys.get(a.key)}]`);
    else keys.set(a.key, i);
    if (!a.name) err(at, "needs a name");
    if ((a.description?.length ?? 0) > SOUL_MAX) warn(`${at}.description`, `${a.description?.length} characters; cut to ${SOUL_MAX}`);
  });
  (m.channels ?? []).forEach((c, i) => {
    const at = `channels[${i}]${c.name ? ` ${c.name}` : ""}`;
    for (const k of c.members ?? []) if (!keys.has(k)) warn(at, `member "${k}" is not an agent`);
    if (c.lead && !keys.has(c.lead)) warn(at, `lead "${c.lead}" is not an agent`);
  });
  return done();
}

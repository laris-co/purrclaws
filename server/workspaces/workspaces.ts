// Workspaces: like signing in to a different account. "This computer" shows every Claude Code session here;
// an imported team is its own world of bots, each with its soul, model, folder and token, and only the
// sessions purrbot started for those bots (tagged purrbot:<workspace>:<bot>).
// Import sources, the way we moved the team into OpenBot:
//   fleet  — a team file in the OpenMausBot fleet format (teams[], bots[] with name, title, soul, model, cwd)
//   charter — the fleet charter repo (laris-team: teams/*.yaml + oracles/<o>/config.yaml)
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, hostname } from "node:os";
import { join } from "node:path";
import { locate, type LocateOptions } from "maw-cli/sdk";
import { dataDir } from "../core/datadir";
import { hasScreen } from "../engines/engine-screen";
import { defaultEngine, engineProblem, onClaudeCode } from "../engines/registry";
import { checkTeamFile } from "../herdr/team-check";
import { memberKey, quietOf, sleepOf, type Sleep, type TeamMember } from "../sessions/keep";
import { agentsMd, writeBotJson, writeFace, writeSoul } from "./homes";
import { mergeImport, readImport, sameTeam, writeImport } from "./imports";
import type { NewMember } from "./charter-write";
import { expandPath, homeByRule, isTeam, readTeams, type Team } from "./teams";

export type WsBot = {
  id: string;
  name: string;
  title?: string;
  team?: string;
  chief?: boolean;
  soul?: string; // who it is: AGENTS.md in its folder for thClaws and omp (homes.ts), Claude Code's system prompt
  // which engine answers for it (thclaws, omp ...), and that engine's model (provider/id); none = as its folder and
  // Settings say. From its team file or charter, or Bot settings (engines/registry.ts memberEngine, memberModel)
  engine?: string;
  model?: string;
  cwd: string;
  member?: string; // its name in the charter it came from (oracles/<member>/config.yaml)
  token?: string; // a maw token name
  machine?: string | null;
  aliases?: string[]; // other names it answers to (old name, nickname, Thai name): search, CLI, routing
  mainSession?: string; // the host session: ⌘J and sync talk to it (else the newest session in its own checkout)
  session?: string; // the herdr session the charter puts it in (team session:), where Wake starts it
  tokenRef?: string; // pass entry of its Discord bot key (charter token_ref)
  stateDir?: string; // its Discord state dir (charter state_dir)
  discord?: boolean; // a Discord bot body: Open starts it with --channels and its keys
  // how it lives between messages, from its team file (sleep: per bot, else defaults.sleep) or charter (keep.ts): long
  // run = purrbot keeps it awake in its herdr session, also after a restart; ad hoc / short = it wakes for each message
  sleep?: Sleep;
  quietMin?: number; // long run: falls asleep after this many quiet minutes
};
export type Workspace = {
  id: string;
  name: string;
  kind: "team";
  source: { type: "fleet" | "charter" | "openbot" | "manual"; path: string };
  importedAt: string;
  teams: { name: string; brief?: string }[];
  bots: WsBot[];
};

const wsDir = () => dataDir("workspaces");
const SOUL_MAX = 2000; // OpenBot's limit for instructions; a soul longer than this is cut
const slug = (s: string, fallback = "bot") =>
  s
    .toLowerCase()
    .replace(/[^\w]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 48) || fallback;

// "claude/claude-sonnet-5" (fleet file) -> "sonnet": Claude Code's alias picks the current model of that family. A model
// written provider/id (zai/glm-5.4) is thClaws' or omp's and stays as it is; codex/... is the fleet's word for an engine
// purrclaws does not have (-> default)
function modelAlias(m?: string) {
  if (m?.startsWith("codex/")) return undefined;
  if (m && m.includes("/") && !m.startsWith("claude/")) return m;
  const id = m?.replace(/^claude\//, "");
  const fam = id?.match(/^claude-(opus|sonnet|haiku|fable)/)?.[1];
  return fam ?? id;
}

// what a team file or charter gives: the workspace's content, and the folders purrclaws makes for it (by path; the value
// is the member's own picture, when the charter has one); file: the one team of a charter that was asked for, in teams/
type Read = Omit<Workspace, "id" | "name" | "importedAt"> & { homes: Map<string, string | null>; file?: string };

const wsFile = (id: string) => join(wsDir(), `${slug(id)}.json`);
function save(ws: Workspace) {
  mkdirSync(wsDir(), { recursive: true });
  writeFileSync(`${wsFile(ws.id)}.tmp`, JSON.stringify(ws, null, 2));
  renameSync(`${wsFile(ws.id)}.tmp`, wsFile(ws.id));
}

export function listWorkspaces(): Pick<Workspace, "id" | "name" | "kind" | "source" | "importedAt">[] {
  if (!existsSync(wsDir())) return [];
  return readdirSync(wsDir())
    .filter((f) => f.endsWith(".json"))
    .sort() // a folder has no order of its own: the page's list, and which of two teams a folder belongs to, stay the same
    .map((f) => {
      try {
        const w = JSON.parse(readFileSync(join(wsDir(), f), "utf8")) as Workspace;
        return { id: w.id, name: w.name, kind: w.kind, source: w.source, importedAt: w.importedAt, bots: w.bots.length } as never;
      } catch {
        return null as never;
      }
    })
    .filter(Boolean);
}

// the file as it is; getWorkspace() is what everybody else asks
function readWorkspace(id: string): Workspace | null {
  const f = wsFile(id);
  return existsSync(f) ? (JSON.parse(readFileSync(f, "utf8")) as Workspace) : null;
}

export function getWorkspace(id: string): Workspace | null {
  const ws = readWorkspace(id);
  if (!ws) return null;
  // a workspace made by hand has no charter to name its herdr session: it is the workspace's own id ("viral"),
  // so Open / Wake all put its bots together there instead of borrowing whatever session runs (Nat 2026-11-29:
  // "we should create viral session? and i want to bring it up")
  if (ws.source?.type === "manual") ws.bots = ws.bots.map((b) => ({ ...b, session: b.session ?? slug(ws.id) }));
  return ws;
}

export function deleteWorkspace(id: string) {
  rmSync(wsFile(id), { force: true });
}

function fromFleet(path: string): Read {
  const d = Bun.YAML.parse(readFileSync(path, "utf8")) as {
    defaults?: { team?: string; session?: string; sleep?: string; quiet?: string | number; engine?: string; model?: string };
    teams?: { name: string; brief?: string }[];
    bots?: { name: string; title?: string; team?: string; chief?: boolean; soul?: string; engine?: string; model?: string; aliases?: string[]; cwd?: string; session?: string; sleep?: string; quiet?: string | number }[];
  };
  const seen = new Set<string>();
  const bots: WsBot[] = (d.bots ?? []).map((b) => {
    // ids stay ASCII (URLs, tags, file names): the folder name first, like convert.ts did for OpenBot
    let id = slug(b.cwd ? (b.cwd.split("/").pop() ?? "") : b.name, slug(b.name));
    while (seen.has(id)) id += "-2";
    seen.add(id);
    const engine = b.engine ?? d.defaults?.engine;
    return {
      id,
      name: b.name,
      title: b.title,
      aliases: Array.isArray(b.aliases) && b.aliases.length ? b.aliases.map(String) : undefined,
      team: b.team ?? d.defaults?.team,
      chief: Boolean(b.chief),
      soul: b.soul?.slice(0, SOUL_MAX),
      engine,
      // the file's model is for the file's engine: a bot on another one has its own, or that engine's default
      model: modelAlias(b.model ?? (engine === d.defaults?.engine ? d.defaults?.model : undefined)),
      cwd: (b.cwd ?? join(homedir(), ".purrbot-bots", id)).replace(/^~/, homedir()),
      // the herdr session Open puts it in: its own, else the file's defaults.session
      session: b.session ?? d.defaults?.session ?? undefined,
      sleep: sleepOf(b.sleep) ?? sleepOf(d.defaults?.sleep),
      quietMin: quietOf(b.quiet) ?? quietOf(d.defaults?.quiet),
    };
  });
  return { kind: "team", source: { type: "fleet", path }, teams: d.teams ?? [], bots, homes: new Map(bots.map((b) => [b.cwd, null])) };
}

// The OpenBot agent import (format "openbot-agent-import", version 1): a zip holding openbot-import.json, or that
// JSON itself. The same file we built for OpenBot (convert.ts, 27 Nov) imports here unchanged:
// agents[].description is the soul, channels[] are teams with a lead and members.
function fromOpenBot(path: string): Read {
  const text = path.endsWith(".zip")
    ? Bun.spawnSync(["unzip", "-p", path, "openbot-import.json"], { stdout: "pipe", stderr: "pipe" }).stdout.toString()
    : readFileSync(path, "utf8");
  let m: {
    format?: string;
    version?: number;
    agents?: { key: string; name: string; title?: string; description?: string; memories?: string[] }[];
    channels?: { key?: string; name: string; instructions?: string; members?: string[]; lead?: string }[];
  };
  try {
    m = JSON.parse(text);
  } catch {
    throw new Error("no openbot-import.json in that file");
  }
  if (m.format !== "openbot-agent-import") throw new Error(`not an OpenBot agent import (format ${m.format ?? "missing"})`);
  const teamOf = new Map<string, string>();
  const leads = new Set<string>();
  for (const c of m.channels ?? []) {
    for (const k of c.members ?? []) if (!teamOf.has(k)) teamOf.set(k, c.name);
    if (c.lead) leads.add(c.lead);
  }
  const bots: WsBot[] = (m.agents ?? []).map((a) => {
    // our converter wrote the fleet model as a memory line: "... runs on claude/claude-sonnet-5."
    const model = a.memories?.map((x) => x.match(/runs on ([\w./-]+?)\.?$/)?.[1]).find(Boolean);
    return {
      id: slug(a.key),
      name: a.name,
      title: a.title,
      team: teamOf.get(a.key),
      chief: leads.has(a.key),
      soul: a.description?.slice(0, SOUL_MAX),
      model: modelAlias(model),
      // the oracle's own repo when this machine has it (so its live panes and sessions are this bot's); otherwise, like
      // OpenBot, a folder of its own. Office was empty for a 49-bot import whose folders nobody ever worked in (2026-12-11).
      cwd: repoOf(slug(a.key)) ?? join(homedir(), ".purrbot-bots", slug(a.key)),
    };
  });
  return {
    kind: "team",
    source: { type: "openbot", path },
    teams: (m.channels ?? []).map((c) => ({ name: c.name, brief: c.instructions })),
    bots,
    homes: new Map(bots.map((b) => [b.cwd, null])),
  };
}

// The fleet's own repo for an oracle name: maw's locate() (maw-cli/sdk), the same answer `maw locate` gives, preferred orgs
// included. Several repos left (pulse vs pulse-oracle): the one "<name>-oracle". No registry, no match or not on disk: null.
export function repoOf(name: string, opts?: LocateOptions): string | null {
  try {
    const r = locate(name, opts);
    const o = r.kind === "found" ? r.oracle : r.kind === "ambiguous" ? r.candidates.filter((c) => c.repo === `${name}-oracle`).at(0) : undefined;
    return o?.localPath && existsSync(o.localPath) ? o.localPath : null;
  } catch {
    return null;
  }
}

function fromCharter(path: string, team?: string): Read {
  const r = readTeams(path);
  if (r.error) throw new Error(r.error);
  // one team (Nat 2026-11-29: "Team Charter บอกชื่อบริษัท ... ได้ Session ... Session บอก Team Member"), or all of them
  const pick = team ? r.teams.filter((t) => isTeam(t, team)) : r.teams;
  if (!pick.length) throw new Error(team ? `no team "${team}" in ${path}` : `no team in ${path}`);
  const bots: WsBot[] = [];
  // ids are ASCII: a name without English letters leaves only the team's, and the second one like it gets a number
  const idOf = (name: string) => {
    let id = slug(name);
    while (bots.some((b) => b.id === id)) id += "-2";
    return id;
  };
  const homes: Read["homes"] = new Map();
  for (const t of pick)
    for (const m of t.members) {
      if (!m.body) continue;
      // the soul is in the charter itself (a home: purrclaws writes it into the folder), or it is what the member's own
      // repo says it is (the fleet's charters: its CLAUDE.md's "Identity" part), kept short
      const own = [join(m.body, "CLAUDE.md"), join(m.body, "AGENTS.md")].find((f) => existsSync(f));
      const soul = (m.home ? m.soul : own ? readFileSync(own, "utf8") : null)?.slice(0, SOUL_MAX);
      if (m.home) homes.set(m.body, m.icon);
      bots.push({
        id: idOf(`${t.name}-${m.name}`),
        name: m.display ?? m.name,
        title: m.role,
        aliases: m.aliases.length ? m.aliases : undefined,
        team: t.name,
        chief: m.lead,
        soul,
        engine: m.engine ?? undefined,
        model: modelAlias(m.model ?? undefined),
        cwd: m.body,
        member: m.name,
        token: m.token ?? undefined,
        machine: m.machine,
        session: m.session ?? undefined,
        tokenRef: m.tokenRef ?? undefined,
        stateDir: m.stateDir ?? undefined,
        discord: m.discord || undefined,
        sleep: m.sleep ?? undefined,
        quietMin: m.quietMin ?? undefined,
      });
    }
  return { kind: "team", source: { type: "charter", path }, teams: pick.map((t) => ({ name: t.name, brief: t.purpose })), bots, homes, file: team ? pick[0].file : undefined };
}

const HOST = (process.env.PURRBOT_MACHINE || hostname().split(".")[0]).toLowerCase();
const isHere = (b: WsBot) => !b.machine || b.machine.toLowerCase() === HOST;
const slash = (p: string) => p.replace(/\/+$/, "");
const aboutTeam = (ws: Workspace, b: WsBot) => ({ name: ws.teams.find((t) => t.name === b.team)?.name ?? ws.name, others: ws.bots.filter((x) => x.id !== b.id && x.team === b.team) });

// Every member's AGENTS.md says who else is in the team, so a change in one member reaches the others' homes. `make`:
// the folders purrclaws makes; any other one is only brought up to date when its text is still purrclaws' own (homes.ts).
// Answers what there is to say, by bot: a home that cannot be written (`failed`, the reason) does not keep the others from
// theirs, one with an AGENTS.md or CLAUDE.md of its own keeps that (`own`), and one got another picture (`face`).
type Homes = Map<string, { failed?: string; own?: boolean; face?: boolean }>;
function writeHomes(ws: Workspace, make: Map<string, string | null> = new Map()): Homes {
  const out: Homes = new Map();
  for (const b of ws.bots) {
    if (!isHere(b)) continue;
    const home = make.has(b.cwd);
    if (!home && !existsSync(b.cwd)) continue;
    try {
      if (home) mkdirSync(b.cwd, { recursive: true });
      const ours = writeSoul(b.cwd, agentsMd(b, aboutTeam(ws, b)), { make: home });
      out.set(b.id, { own: !ours, face: home && ours && writeFace(b.cwd, b.name, make.get(b.cwd)) });
    } catch (e) {
      out.set(b.id, { failed: (e as Error).message });
    }
  }
  return out;
}
const tilde = (p: string) => (p.startsWith(`${homedir()}/`) ? `~${p.slice(homedir().length)}` : p);
const notWritten = (b: WsBot, why: string) => `${b.name}: its home ${tilde(b.cwd)} could not be written, so its engine does not know who it is (${why})`;
// for somebody who changed one bot: that is saved, and this is what did not work
function homeOrThrow(b: WsBot, homes: Homes) {
  const h = homes.get(b.id);
  if (h?.failed) throw new Error(`saved, but ${notWritten(b, h.failed)}`);
}

/** the id of a workspace imported under `name`; a name with no English letters takes the file's */
export const idFor = (name: string, path: string) => slug(name, slug((path.split("/").pop() ?? "").replace(/\.(ya?ml|json|zip)$/, ""), "workspace"));

/** `workspace`: read it again into this one, which came from the same source, whatever the team is called there now */
export type ImportRequest = { type: "fleet" | "charter" | "openbot"; path: string; name?: string; save?: boolean; team?: string; workspace?: string };
/** `changes`: into a workspace that came from the same source before, what it changed and what it left alone; and for any
 *  import, what could not be done */
export type Imported = Workspace & { changes?: string[] };

// Import (or preview, when save is false). The members' folders are made for a team file (they are sandboxes) and for a
// charter that gives homes. The same source again is a re-import: what somebody changed in the app stays (imports.ts).
export function importWorkspace(req: ImportRequest): Imported {
  const path = slash(req.path.replace(/^~(?=\/|$)/, homedir()));
  if (!existsSync(path)) throw new Error(`not found: ${path}`);
  const into = req.workspace ? readWorkspace(req.workspace) : null;
  if (req.workspace && !into) throw new Error("no such workspace");
  if (into && (into.source.type !== req.type || slash(into.source.path) !== path)) throw new Error(`${into.name} came from ${into.source.path || "nowhere: it was made by hand"}, not from ${path}`);
  // read again: the team it was, under the name it has in the charter now
  const had = into ? readImport(into.id) : null;
  const team = req.type !== "charter" ? undefined : had?.team ? (sameTeam(readTeams(path).teams, had)?.name ?? had.team) : req.team;
  // a charter with a mistake in it is not read at all: half of it would take a member's soul or engine away
  const said = req.type === "charter" ? checkTeamFile(path, team).lines : [];
  const wrong = said.filter((l) => l.level === "error");
  const inWords = (lines: typeof said) => lines.map((l) => `${l.where}: ${l.text}`).join("; ");
  if (wrong.length) throw new Error(inWords(wrong));
  const { homes, file, ...base } = req.type === "charter" ? fromCharter(path, team) : req.type === "openbot" ? fromOpenBot(path) : fromFleet(path);
  if (!base.bots.length) throw new Error(`no bots in that source${said.length ? `: ${inWords(said)}` : ""}`);
  // an engine this server does not have: that member could never answer, so nothing is imported until it is right
  for (const b of base.bots) {
    const bad = engineProblem(b.engine);
    if (bad) throw new Error(`${b.name}: ${bad}`);
  }
  const given = base.teams[0]?.name;
  // the workspace has its team's name until somebody gave it one of its own at the import
  const name = into ? (had?.team && into.name === had.team && given ? given : into.name) : req.name?.trim() || (req.type === "charter" ? (team ? given : path.split("/").pop()) : given) || "Imported team";
  const next: Workspace = { id: into?.id ?? idFor(name, path), name, importedAt: new Date().toISOString(), ...base };
  const prev = into ?? readWorkspace(next.id);
  const base0 = had ?? (prev ? readImport(prev.id) : null); // what the source said the last time
  const again = into ?? (prev && prev.source.type === next.source.type && slash(prev.source.path) === path && (req.type !== "charter" || prev.teams[0]?.name === given || (file && base0?.file === file)) ? prev : null);
  const merged = again ? mergeImport(again, next, base0?.members ?? {}) : null;
  const ws = merged?.ws ?? next;
  const changes = merged?.changes ?? [];
  if (req.save) {
    // another team under this name: its file is set aside, not lost
    if (prev && !again) {
      mkdirSync(join(wsDir(), "replaced"), { recursive: true });
      renameSync(wsFile(prev.id), join(wsDir(), "replaced", `${prev.id}-${next.importedAt.replace(/[:.]/g, "-")}.json`));
    }
    save(ws);
    writeImport({ workspace: ws.id, team: team && given, file, source: ws.source, at: ws.importedAt, members: merged?.members ?? Object.fromEntries(ws.bots.map((b) => [b.id, b])) });
    const written = writeHomes(ws, homes);
    for (const b of ws.bots) {
      const h = written.get(b.id);
      if (h?.failed) changes.push(notWritten(b, h.failed));
      else if (h?.face) changes.push(`${b.name}: a new picture`);
      else if (h?.own && b.soul && b.soul !== again?.bots.find((x) => x.id === b.id)?.soul && homes.has(b.cwd)) changes.push(`${b.name}: the AGENTS.md (or CLAUDE.md) in ${tilde(b.cwd)} is somebody's own text and stays, so this soul is not in it`);
    }
  }
  return merged || changes.length ? { ...ws, changes } : ws;
}

/** the team in its charter that a workspace is of now, also when it got another name there since it was read */
export function charterTeam(ws: Workspace): Team | undefined {
  const teams = readTeams(ws.source.path).teams;
  const had = readImport(ws.id);
  return had?.team ? sameTeam(teams, had) : teams.find((t) => t.name === ws.teams[0]?.name);
}

export const sessionTag = (ws: string, bot: string) => `purrbot:${ws}:${bot}`;

// Reset purrbot's own state. Files move to ~/.config/purrbot/backups/<time>/ (nothing is deleted).
// Never touched: Claude Code's sessions (~/.claude/projects), bot folders, oracle repos, .purrbot/ in repos.
export function resetPurrbot(what: { workspaces?: boolean; prefs?: boolean; uploads?: boolean }) {
  const root = dataDir();
  const stamp = new Date().toISOString().replace(/[-:T]/g, "").slice(0, 14);
  const backup = join(root, "backups", stamp);
  const moved: string[] = [];
  const move = (from: string, name: string) => {
    if (!existsSync(from)) return;
    mkdirSync(backup, { recursive: true });
    renameSync(from, join(backup, name));
    moved.push(name);
  };
  if (what.workspaces) move(join(root, "workspaces"), "workspaces");
  if (what.prefs) {
    move(join(root, "prefs.json"), "prefs.json");
    move(join(root, "icons"), "icons");
  }
  if (what.uploads) move(join(homedir(), ".cache", "purrbot", "uploads"), "uploads");
  return { backup: moved.length ? backup : null, moved };
}

// Edit one bot of a workspace (Bot settings). Only these fields; the soul keeps OpenBot's 2,000-character cap. Who it is
// (name, title, soul) goes on to its AGENTS.md, where that text is still purrclaws' own (homes.ts).
export function updateBot(wsId: string, botId: string, patch: Partial<Pick<WsBot, "name" | "title" | "soul" | "engine" | "model" | "token" | "cwd">> & { aliases?: string[] | string; mainSession?: string | null }) {
  const ws = getWorkspace(wsId);
  if (!ws) throw new Error("no such workspace");
  const bot = ws.bots.find((b) => b.id === botId);
  if (!bot) throw new Error("no such bot");
  const bad = engineProblem(patch.engine?.trim());
  if (bad) throw new Error(bad);
  for (const k of ["name", "title", "soul", "engine", "model", "token", "cwd"] as const) {
    const v = patch[k];
    if (v === undefined) continue;
    const t = String(v).trim();
    if (k === "name" && !t) throw new Error("a bot needs a name");
    if (k === "cwd" && !t) throw new Error("a bot needs a folder");
    (bot as Record<string, unknown>)[k] = k === "soul" ? t.slice(0, SOUL_MAX) || undefined : t || undefined;
  }
  if (patch.mainSession !== undefined) bot.mainSession = patch.mainSession && /^[0-9a-f-]{36}$/.test(patch.mainSession) ? patch.mainSession : undefined;
  if (patch.aliases !== undefined) {
    const list = (Array.isArray(patch.aliases) ? patch.aliases : String(patch.aliases).split(/[,\n]/)).map((a) => String(a).trim()).filter(Boolean);
    const uniq = [...new Set(list)].filter((a) => a !== bot.name).slice(0, 12);
    bot.aliases = uniq.length ? uniq.map((a) => a.slice(0, 60)) : undefined;
  }
  if (bot.cwd) bot.cwd = bot.cwd.replace(/^~/, homedir());
  save(ws);
  homeOrThrow(bot, writeHomes(ws));
  return bot;
}

// New bot from the UI: make its folder (~/.purrbot-bots/<workspace or local>/<id>-oracle), give it a .purrbot/bot.json
// with its name and its soul as AGENTS.md (homes.ts), and add it to the workspace.
export type NewBot = { name: string; id?: string; title?: string; soul?: string; engine?: string; model?: string; token?: string; cwd?: string; workspace?: string; team?: string; chief?: boolean };
export function createBot(req: NewBot) {
  const name = String(req.name ?? "").trim();
  if (!name) throw new Error("a bot needs a name");
  const id = slug(String(req.id ?? "").trim() || name, "");
  if (!id || !/^[a-z0-9]/.test(id)) throw new Error("give the bot an id in English letters (it names the folder), e.g. fah-fun");
  const ws = req.workspace && req.workspace !== "local" ? getWorkspace(req.workspace) : null;
  if (req.workspace && req.workspace !== "local" && !ws) throw new Error("no such workspace");
  if (ws?.bots.some((b) => b.id === id)) throw new Error(`this workspace already has a bot with id ${id}`);
  const engine = String(req.engine ?? "").trim() || undefined;
  const bad = engineProblem(engine);
  if (bad) throw new Error(bad);
  const folderName = id.endsWith("-oracle") ? id : `${id}-oracle`;
  const cwd = (String(req.cwd ?? "").trim() || join(homedir(), ".purrbot-bots", ws?.id ?? "local", folderName)).replace(/^~(?=\/|$)/, homedir());
  if (!cwd.startsWith("/")) throw new Error("the folder must be an absolute path");
  mkdirSync(cwd, { recursive: true });
  writeBotJson(cwd, { name });
  const soul = String(req.soul ?? "").trim().slice(0, SOUL_MAX) || undefined;
  const title = String(req.title ?? "").trim() || undefined;
  const bot: WsBot = {
    id,
    name,
    title,
    soul,
    engine,
    model: String(req.model ?? "").trim() || undefined,
    token: String(req.token ?? "").trim() || undefined,
    cwd,
    team: String(req.team ?? "").trim() || ws?.teams[0]?.name,
    chief: req.chief || undefined,
  };
  if (ws) {
    ws.bots.push(bot);
    save(ws);
    homeOrThrow(bot, writeHomes(ws, new Map([[cwd, null]])));
  } else if (soul) writeSoul(cwd, agentsMd(bot));
  const seg = cwd.split("/").reverse().find((x) => x.endsWith("-oracle"));
  return { bot, workspace: ws?.id ?? "local", folder: cwd, key: seg ? `oracle:${seg}` : cwd };
}

// Which workspace bot a session belongs to, by the oracle it runs: the "<name>-oracle" folder in the session's
// path (a repo checkout or one of its worktrees) against each bot's folder name or id. The preferred workspace is
// looked at first; otherwise the first workspace that has the oracle.
export function botForPath(cwd: string, prefer?: string): { workspace: string; bot: WsBot } | null {
  const seg = cwd.split("/").find((x) => x.endsWith("-oracle"));
  if (!seg) return null;
  const ids = listWorkspaces().map((w) => w.id);
  const order = prefer && ids.includes(prefer) ? [prefer, ...ids.filter((x) => x !== prefer)] : ids;
  for (const id of order) {
    const ws = getWorkspace(id);
    const bot = ws?.bots.find((b) => b.cwd.replace(/\/+$/, "").split("/").pop() === seg || b.id === seg);
    if (ws && bot) return { workspace: ws.id, bot };
  }
  return null;
}

// the team member that lives in this folder (the first one, by workspace), or null
function memberWhere(cwd: string, ok: (b: WsBot) => boolean): { workspace: string; name: string; bot: WsBot } | null {
  for (const w of listWorkspaces()) {
    const ws = getWorkspace(w.id);
    const bot = ws?.bots.find((b) => slash(b.cwd) === slash(cwd) && ok(b));
    if (ws && bot) return { workspace: ws.id, name: ws.name, bot };
  }
  return null;
}
// anybody at all: this folder is somebody's own
export const isHome = (cwd: string) => memberWhere(cwd, () => true) !== null;
// ... one whose team file says how it sleeps; ... one that brings an engine to a turn in its folder (engine:, sleep:)
export const memberIn = (cwd: string) => memberWhere(cwd, (b) => Boolean(b.sleep));
export const memberAt = (cwd: string) => memberWhere(cwd, (b) => Boolean(b.engine || b.sleep));

// the long-run members on this machine (no machine pinned, or this one), for the keeper (keep.ts): on Claude Code, or on
// an engine that has a screen of its own to sit in a herdr pane with (thClaws, omp). Any other wakes for each message,
// whatever its sleep: says
export function longRunMembers(host: string): TeamMember[] {
  const out: TeamMember[] = [];
  const seen = new Set<string>();
  for (const w of listWorkspaces()) {
    const ws = getWorkspace(w.id);
    for (const b of ws?.bots ?? []) {
      if (b.sleep !== "longrun" || (b.machine && b.machine.toLowerCase() !== host.toLowerCase())) continue;
      const engine = b.engine ?? defaultEngine(), own = !onClaudeCode(engine);
      if (own && !hasScreen(engine)) continue;
      if (seen.has(b.cwd)) continue; // one body, one keeper entry, even when two workspaces list it
      seen.add(b.cwd);
      out.push({ key: memberKey(ws!.id, b.id), ws: ws!.id, bot: b.id, name: b.name, cwd: b.cwd, hsession: b.session ?? (own ? ws!.id : "default"), quietMin: b.quietMin });
    }
  }
  return out;
}

// A workspace made by hand in purrbot (no import): starts empty, bots are added from this computer.
export function createWorkspace(nameIn: string) {
  const name = String(nameIn ?? "").trim().slice(0, 80);
  if (!name) throw new Error("a workspace needs a name");
  let id = slug(name, "");
  if (!id || !/^[a-z0-9]/.test(id)) id = `ws-${Date.now().toString(36)}`;
  while (existsSync(join(wsDir(), `${id}.json`))) id = `${id}-2`;
  const ws: Workspace = { id, name, kind: "team", source: { type: "manual", path: "" }, importedAt: new Date().toISOString(), teams: [{ name }], bots: [] };
  save(ws);
  return ws;
}

// Add a folder that already exists on this computer (an oracle repo, a project) as a bot of a workspace.
// Nothing is written into the folder: the bot lives in the workspace file only.
export function folderIdentity(cwd: string): { name?: string; title?: string; soul?: string } {
  const out: { name?: string; title?: string; soul?: string } = {};
  try {
    const bj = JSON.parse(readFileSync(join(cwd, ".purrbot", "bot.json"), "utf8")) as { name?: string };
    if (bj.name) out.name = bj.name;
  } catch {}
  try {
    const md = readFileSync([join(cwd, "CLAUDE.md"), join(cwd, "AGENTS.md")].find((f) => existsSync(f)) ?? "", "utf8").split("\n");
    const h = md[0]?.match(/^#\s+(.+)$/);
    if (h) {
      const [n, ...rest] = h[1].split(" · ");
      out.name ??= n.trim();
      if (rest.length) out.title = rest.join(" · ").trim();
      const i = md.findIndex((l, k) => k > 0 && l.trim());
      if (i > 0 && !md[i].startsWith("#")) {
        const para: string[] = [];
        for (let k = i; k < md.length && md[k].trim(); k++) para.push(md[k].trim());
        out.soul = para.join(" ").slice(0, SOUL_MAX);
      }
    }
  } catch {}
  return out;
}

/** the folder a new member of a charter gets here: its own, or a home by the team's rule. null: it lives on another
 *  machine, or its own folder is not here. A folder that somebody of this team lives in already is refused. */
export function placeFor(wsId: string, team: Pick<Team, "name" | "bodies">, m: NewMember): { cwd: string; own: boolean } | null {
  const ws = getWorkspace(wsId);
  if (!ws) throw new Error("no such workspace");
  if (m.machine && m.machine.toLowerCase() !== HOST) return null;
  const own = m.body?.trim() ? slash(expandPath(m.body.trim())) : null;
  if (own && !own.startsWith("/")) throw new Error(`the folder must be an absolute path (/... or ~/...): ${own}`);
  const cwd = own ?? homeByRule(team, m.name);
  const there = ws.bots.find((b) => slash(b.cwd) === cwd);
  if (there) throw new Error(`${ws.name} already has a member in ${cwd}: ${there.name}`);
  return !cwd || (own && !existsSync(own)) ? null : { cwd, own: Boolean(own) };
}

/**
 * A member that was just written into the charter (charter-write.ts) joins the team at once, with the id the charter will
 * give it: once its branch is merged they are one. Its home is made when the team has a rule for homes; a folder of its
 * own must be here already (null: it is not, so the member joins when the charter is read on its machine).
 */
export function joinMember(wsId: string, team: Pick<Team, "name" | "bodies">, m: NewMember): WsBot | null {
  const place = placeFor(wsId, team, m);
  const ws = getWorkspace(wsId)!;
  if (!place) return null;
  const { cwd, own } = place;
  let id = slug(`${team.name}-${m.name}`);
  while (ws.bots.some((b) => b.id === id)) id += "-2";
  const who = own ? folderIdentity(cwd) : {};
  const t = (v?: string) => v?.trim() || undefined;
  const bot: WsBot = { id, name: who.name ?? m.name, title: t(m.role) ?? who.title, team: team.name, soul: t(m.soul)?.slice(0, SOUL_MAX) ?? who.soul, engine: t(m.engine), model: t(m.model), token: t(m.token), cwd, member: m.name };
  ws.bots.push(bot);
  save(ws);
  homeOrThrow(bot, writeHomes(ws, own && !m.soul?.trim() ? undefined : new Map([[cwd, null]])));
  return bot;
}

export function addExistingBot(wsId: string, req: { cwd: string; name?: string; title?: string; soul?: string; engine?: string; model?: string; token?: string }) {
  const ws = getWorkspace(wsId);
  if (!ws) throw new Error("no such workspace");
  const cwd = String(req.cwd ?? "").replace(/^~(?=\/|$)/, homedir()).replace(/\/+$/, "");
  if (!cwd.startsWith("/") || !existsSync(cwd)) throw new Error(`no such folder on this computer: ${cwd}`);
  const base = cwd.split("/").pop() ?? "bot";
  let id = slug(base, "bot");
  if (ws.bots.some((b) => b.cwd === cwd)) throw new Error(`${ws.name} already has ${base}`);
  while (ws.bots.some((b) => b.id === id)) id = `${id}-2`;
  // the folder's own identity, when the caller gives none: .purrbot/bot.json name, AGENTS.md / CLAUDE.md "# <name> · <title>" and
  // its first paragraph as the soul (2026-11-29: "Add to team" showed "Lamduan Oracle" and "No soul text" for ลำดวน)
  const own = folderIdentity(cwd);
  const engine = req.engine?.trim() || undefined;
  const bad = engineProblem(engine);
  if (bad) throw new Error(bad);
  req = { ...req, name: req.name?.trim() || own.name, title: req.title?.trim() || own.title, soul: req.soul?.trim() || own.soul };
  const pretty = (req.name ?? "").trim() || base.replace(/-oracle$/, "").replace(/-/g, " ").replace(/\b\w/g, (c) => c.toUpperCase()) + (base.endsWith("-oracle") ? " Oracle" : "");
  const bot: WsBot = { id, name: pretty, title: req.title?.trim() || undefined, soul: req.soul?.trim() || undefined, engine, model: req.model?.trim() || undefined, token: req.token?.trim() || undefined, cwd, team: ws.teams[0]?.name };
  ws.bots.push(bot);
  save(ws);
  writeHomes(ws);
  return bot;
}

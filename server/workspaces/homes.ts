// A member's home: the folder its turns run in, made from what its team file says. Who it is stands there as AGENTS.md,
// which thClaws and omp read at every new chat. CLAUDE.md is a link to it: some programs look for that name only, and
// one text under two names cannot come to say two things. Its name and face are in .purrbot/ (identity.ts).
//
// Nothing a person or a member wrote is ever overwritten. A folder that has an AGENTS.md or a CLAUDE.md of its own keeps
// it, and so does a home whose AGENTS.md somebody changed. Only a file that is still, to the letter, what purrclaws
// wrote follows a new soul: .purrbot/bot.json keeps the hash of that text (agentsMd).
import { copyFileSync, existsSync, lstatSync, mkdirSync, readFileSync, renameSync, symlinkSync, writeFileSync } from "node:fs";
import { extname, join } from "node:path";
import type { WsBot } from "./workspaces";

const hash = (s: string) => new Bun.CryptoHasher("sha256").update(s).digest("hex");
const read = (f: string): string | null => {
  try {
    return readFileSync(f, "utf8");
  } catch {
    return null;
  }
};
const there = (f: string) => Boolean(lstatSync(f, { throwIfNoEntry: false })); // a link that points nowhere too
const replace = (f: string, text: string) => (writeFileSync(`${f}.tmp`, text), renameSync(`${f}.tmp`, f));

type BotJson = { name?: string; icon?: string; agentsMd?: string; [k: string]: unknown };
const botJson = (cwd: string) => join(cwd, ".purrbot", "bot.json");
export function readBotJson(cwd: string): BotJson {
  try {
    return JSON.parse(read(botJson(cwd)) ?? "{}") as BotJson;
  } catch {
    return {};
  }
}
export function writeBotJson(cwd: string, patch: BotJson) {
  const had = readBotJson(cwd);
  const next = { ...had, ...patch };
  if (JSON.stringify(next) === JSON.stringify(had)) return;
  mkdirSync(join(cwd, ".purrbot"), { recursive: true });
  replace(botJson(cwd), `${JSON.stringify(next, null, 2)}\n`);
}

/** who a member is, as its AGENTS.md says it: "# name · what it does", its soul, and who else is in the team */
export function agentsMd(b: Pick<WsBot, "name" | "title" | "soul">, team?: { name: string; others: Pick<WsBot, "name" | "title" | "chief">[] }): string {
  const parts = [`# ${b.name}${b.title ? ` · ${b.title}` : ""}`];
  if (b.soul?.trim()) parts.push(b.soul.trim());
  if (team?.others.length) parts.push(`## The team: ${team.name}`, team.others.map((o) => `- ${o.name}${o.chief ? " (lead)" : ""}${o.title ? `: ${o.title}` : ""}`).join("\n"));
  return `${parts.join("\n\n")}\n`;
}

/** is this folder's AGENTS.md still what purrclaws wrote? (false: there is none, or somebody changed it) */
export function oursIn(cwd: string): boolean {
  const now = read(join(cwd, "AGENTS.md"));
  return now !== null && readBotJson(cwd).agentsMd === hash(now);
}

/**
 * Write who a member is into its folder. false: the folder has a text of its own, which stays.
 * `make: false` only brings a text purrclaws wrote earlier up to date, and starts none.
 */
export function writeSoul(cwd: string, text: string, o: { make?: boolean } = {}): boolean {
  const agents = join(cwd, "AGENTS.md"), claude = join(cwd, "CLAUDE.md");
  const now = read(agents);
  const same = now === text;
  if (!same && !oursIn(cwd)) {
    if (o.make === false || there(agents) || (there(claude) && read(claude) !== null)) return false;
  }
  if (!same) (mkdirSync(cwd, { recursive: true }), replace(agents, text));
  if (!there(claude))
    try {
      symlinkSync("AGENTS.md", claude);
    } catch {
      writeFileSync(claude, text); // a disk that knows no links
    }
  writeBotJson(cwd, { agentsMd: hash(text) });
  return true;
}

/** its name and its face, where the folder says nothing about them yet */
export function writeFace(cwd: string, name: string, icon?: string | null) {
  const had = readBotJson(cwd);
  const face: BotJson = {};
  if (!had.name) face.name = name;
  if (icon && !had.icon && existsSync(icon)) {
    face.icon = `icon${extname(icon).toLowerCase()}`;
    mkdirSync(join(cwd, ".purrbot"), { recursive: true });
    copyFileSync(icon, join(cwd, ".purrbot", face.icon));
  }
  writeBotJson(cwd, face);
}

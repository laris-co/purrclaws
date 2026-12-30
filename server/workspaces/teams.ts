// Team charter mode: teams and members from a charter (a folder in git), not from past sessions.
//   teams/<team>.yaml          who is in a team (name, purpose, lead, members, where their folders are)
//   oracles/<o>/config.yaml    one member: its folder, engine, model, soul, other names (and its Claude token NAME)
//   oracles/<o>/icon.png       its face, optional (png, jpg, webp, gif or svg)
// purrclaws ships one (charter/, charter/README.md); the fleet's laris-team has the same shape. Read-only. Token values
// are never read here; only the name (claude_token: t3) that maw token / pass know.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { homedir, hostname } from "node:os";
import { join } from "node:path";
import { quietOf, sleepOf, type Sleep } from "../sessions/keep";

const GHQ = (() => {
  try {
    return Bun.spawnSync(["ghq", "root"], { stdout: "pipe" }).stdout.toString().trim() || "/opt/Code";
  } catch {
    return "/opt/Code";
  }
})();
const HOST = process.env.PURRBOT_MACHINE || hostname().split(".")[0];

// The charter this server works with: the one the start took into use (charter-start.ts: PURRBOT_CHARTER itself, or the
// copy it made of it), else what PURRBOT_CHARTER says, else the fleet's checkout.
let inUse: string | null = null;
export const setCharterInUse = (dir: string | null) => void (inUse = dir);
export const charterInUse = () => inUse ?? (process.env.PURRBOT_CHARTER ? expandPath(process.env.PURRBOT_CHARTER) : null);

export type Member = {
  name: string;
  display: string | null; // the name people see and call (display: Siam); none = its name
  aliases: string[]; // other names it answers to (aliases: [สยาม]): rooms, search, the CLI
  role?: string;
  lead: boolean;
  body: string | null; // absolute folder on its machine
  home: boolean; // purrclaws makes that folder: the team gives homes by rule (bodies: ~/team/{name}) or the soul is written here
  machine: string | null;
  local: boolean; // runs on this computer (or no machine pinned)
  exists: boolean; // the body folder is here
  engine: string | null; // which engine answers for it (engines/registry.ts): its config's, its line's, the team's
  model: string | null; // that engine's model, provider/id; none = the engine's default
  soul: string | null; // who it is, in words, from its config; the fleet's charters name a repo there instead (none here)
  icon: string | null; // its face: oracles/<name>/icon.<ext>
  token: string | null; // claude_token name from config.yaml
  session: string | null; // herdr session the charter puts it in (member config, else the team's session:)
  tokenRef: string | null; // where its Discord bot key lives: a pass entry (token_ref: "pass discord/<x>-token")
  stateDir: string | null; // its Discord state dir (access.json, inbox), else ~/.claude/channels/<name>
  discord: boolean; // a Discord bot body (its config names a guild and a token_ref)
  // how it lives between messages (keep.ts): its config's sleep:, the member line's, `asleep: true` (= adhoc, the
  // fleet's own word: up / online / restore never start it), then the team's sleep:. null = the charter says nothing,
  // so purrbot keeps nothing running for it (laris-team's just up / wake.py decide, as before)
  sleep: Sleep | null;
  quietMin: number | null; // long run: falls asleep after this many quiet minutes (quiet: 4h)
};
// bodies: where the members' folders are when they name none: repo, wt, a folder, or a rule (~/team/{name}: homes)
export type Team = { name: string; file: string; purpose?: string; repo?: string; lead?: string; machine?: string; session?: string; bodies?: string; members: Member[] };

export type Yaml = Record<string, unknown>;
export const isMap = (x: unknown): x is Yaml => Boolean(x) && typeof x === "object" && !Array.isArray(x);
/** a path as a charter writes it: {ghq} is the ghq root, ~ this person's home */
export const expandPath = (s: string) => s.replace("{ghq}", GHQ).replace(/^~(?=\/|$)/, homedir());
const g = (s: unknown) => (typeof s === "string" ? expandPath(s) : undefined);
// the first of these that is a text. People write a charter by hand: a number, a list or nothing at all may stand anywhere,
// and none of it may reach a workspace file (one number there, and the page could not open the team)
const word = (...from: unknown[]) => from.find((x): x is string => typeof x === "string" && x.trim() !== "")?.trim() ?? null;
/** what a team or a member is called; "" when it has no name. YAML reads `name: 7` as a number: it is the name "7" */
export const nameOf = (o: Yaml) => (typeof o.name === "string" || typeof o.name === "number" ? String(o.name).trim() : "");
// other names: a list, or one line with commas
const names = (v: unknown) => (Array.isArray(v) ? v.map(String) : typeof v === "string" ? v.split(",") : []).map((s) => s.trim()).filter(Boolean);

function yaml(path: string): Yaml | null {
  try {
    const d = Bun.YAML.parse(readFileSync(path, "utf8"));
    return isMap(d) ? d : null;
  } catch {
    return null;
  }
}

// `soul:` is the soul itself, or (the fleet's charters) the path of the repo that holds it
const isPath = (s: string) => /^(\/|~\/|\{ghq\})/.test(s) && !s.includes("\n");
export const soulText = (v: unknown): string | null => (typeof v === "string" && v.trim() && !isPath(v.trim()) ? v.trim() : null);

// a folder given for every member by rule: bodies: ~/team/{name}
const byRule = (m: Yaml, team: Yaml) => word(m.body, team.bodies)?.includes("{name}") ?? false;
/** the home a team's rule gives to a member of that name; null when the team has no such rule */
export const homeByRule = (team: Pick<Team, "bodies">, name: string) => (team.bodies?.includes("{name}") ? expandPath(team.bodies).replace("{name}", name) : null);

function bodyOf(name: string, m: Yaml, cfg: Yaml | null, team: Yaml): string | null {
  const fromCfg = g(cfg?.body);
  if (fromCfg) return fromCfg; // config is the truth (charter-check)
  const kind = (m.body as string) ?? (team.bodies as string);
  if (kind === "repo") return g(cfg?.soul) ?? null;
  if (kind === "wt" && team.repo) return join(GHQ, "github.com", String(team.repo), "wt", name);
  return g(kind)?.replace("{name}", name) ?? null;
}

/** where a member's own config is: the charter's oracles/<name>/config.yaml, else the team's own repo (nsm-team keeps
 *  its charter canonical there, Nat 2026-11-11), or null when it has none */
export function configPath(charter: string, team: { repo?: unknown }, name: string): string | null {
  const own = join(charter, "oracles", name, "config.yaml");
  if (existsSync(own)) return own;
  const theirs = team.repo ? join(GHQ, "github.com", String(team.repo), "oracles", name, "charter.yaml") : "";
  return theirs && existsSync(theirs) ? theirs : null;
}

/** a team file's own name: teams/cats.yaml is "cats" */
export const stem = (file: string) => file.replace(/\.yaml$/, "");
/** is `t` the team somebody asks for as `name`: its name, or its file's */
export const isTeam = (t: Pick<Team, "name" | "file">, name: string) => t.name === name || stem(t.file) === name;

const ICONS = [".png", ".jpg", ".webp", ".gif", ".svg"];
const iconOf = (charter: string, name: string) => ICONS.map((e) => join(charter, "oracles", name, `icon${e}`)).find((f) => existsSync(f)) ?? null;

export function readTeams(charter = charterInUse() ?? join(GHQ, "github.com/laris-co/laris-team")): { charter: string; host: string; teams: Team[]; error?: string } {
  const dir = join(charter, "teams");
  if (!existsSync(dir)) return { charter, host: HOST, teams: [], error: `no charter repo at ${charter}` };
  const teams: Team[] = [];
  for (const f of readdirSync(dir).filter((x) => x.endsWith(".yaml")).sort()) {
    const t = yaml(join(dir, f));
    if (!t || !Array.isArray(t.members)) continue;
    // only who has a name; what else stands in the list (a dash with nothing behind it) is the checker's to say
    const members: Member[] = (t.members as unknown[]).filter((m): m is Yaml => isMap(m) && nameOf(m) !== "").map((m) => {
      const name = nameOf(m);
      const cfgPath = configPath(charter, t, name);
      const cfg = cfgPath ? yaml(cfgPath) : null;
      const body = bodyOf(name, m, cfg, t);
      // machine: the bot's own config, the member line, then the team default (nsm-team: machine: white)
      const machine = word(cfg?.machine, m.machine, t.machine);
      const local = !machine || machine === HOST;
      const soul = soulText(cfg?.soul) ?? soulText(m.soul);
      const engine = word(cfg?.engine, m.engine, t.engine);
      return {
        name,
        display: word(cfg?.display, m.display),
        aliases: names(cfg?.aliases ?? m.aliases),
        role: typeof m.role === "string" ? m.role.trim() : undefined,
        lead: t.lead === name,
        body,
        home: Boolean(body && local && (soul || (!cfg?.body && byRule(m, t)))),
        machine,
        local,
        exists: Boolean(body && local && existsSync(body)),
        engine,
        // the team's model is for the team's engine: a member on another one has its own, or that engine's default
        model: word(cfg?.model, m.model, engine === word(t.engine) ? t.model : null),
        soul,
        icon: iconOf(charter, name),
        token: typeof cfg?.claude_token === "string" ? cfg.claude_token : null,
        session: (typeof cfg?.session === "string" ? cfg.session : typeof t.session === "string" ? t.session : null) as string | null,
        tokenRef: typeof cfg?.token_ref === "string" ? String(cfg.token_ref).replace(/^pass\s+/, "").trim() : null,
        stateDir: g(cfg?.state_dir) ?? null,
        discord: Boolean(cfg?.guild && cfg?.token_ref),
        sleep: sleepOf(cfg?.sleep) ?? sleepOf(m.sleep) ?? (cfg?.asleep === true ? "adhoc" : undefined) ?? sleepOf(t.sleep) ?? null,
        quietMin: quietOf(cfg?.quiet) ?? quietOf(m.quiet) ?? quietOf(t.quiet) ?? null,
      };
    });
    const said = (k: string) => word(t[k]) ?? undefined;
    teams.push({ name: nameOf(t) || stem(f), file: f, purpose: said("purpose"), repo: said("repo"), lead: said("lead"), machine: said("machine"), session: said("session"), ...(typeof t.bodies === "string" ? { bodies: t.bodies } : {}), members });
  }
  return { charter, host: HOST, teams };
}

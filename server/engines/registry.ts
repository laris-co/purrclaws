// purrclaws: thClaws is the engine and omp the second one, both on GLM (core/glm.ts). Claude Code's three (cli, pool,
// oneshot) are still here for a machine that has a `claude`, and are not offered on one that has none.
// Which engine runs a turn (Nat 2026-12-12: "design engine like a plugin and bring thclaws in"). Four engines are built
// in; an engine plugin (plugin.json "provides": ["engine"], plugin-manager.ts) adds its ACP agent under the plugin's id,
// and acp.ts runs it the way it runs omp. app.ts turn() asks pickEngine() once per turn; Settings, the composer and the
// CLI list engineViews(). A person's turn (role user) never gets here: it always runs on claude -p, in its sandbox.
import { engineLibrary, enginePlugin, enginePlugins, pluginOn, type EnginePlugin } from "../host/plugin-manager";
import { engineOfSleep, type Sleep } from "../sessions/keep";
import { readConfig } from "../workspaces/config";

export const BUILTIN_ENGINES = ["cli", "pool", "oneshot", "omp"] as const;
export type BuiltinEngine = (typeof BUILTIN_ENGINES)[number];
const BUILTIN: Record<BuiltinEngine, { label: string; note: string; ownModel: boolean }> = {
  cli: { label: "claude -p", note: "The plain claude CLI per turn. Approval cards through a small MCP prompt", ownModel: false },
  pool: { label: "SDK · warm pool", note: "Agent SDK, the process stays 5 min after a turn. Approval cards", ownModel: false },
  oneshot: { label: "SDK · one-shot", note: "Agent SDK, one process per turn. Approval cards", ownModel: false },
  omp: { label: "omp", note: "oh-my-pi over ACP: approval cards, warm 5 min, its own sessions and models", ownModel: true },
};
export const isBuiltin = (s: string): s is BuiltinEngine => (BUILTIN_ENGINES as readonly string[]).includes(s);

export { ENGINE_NAME, isEngineName } from "./engine-name";

/** the engine of a turn that names none: Settings' choice, else PURRBOT_ENGINE, else thClaws */
export const FIRST_ENGINE = "thclaws";
export const defaultEngine = (): string => readConfig().engine ?? (process.env.PURRBOT_ENGINE || FIRST_ENGINE);
/** is there a Claude Code to run its three engines with? */
export const hasClaude = () => Boolean(readConfig().claudePath || process.env.PURRBOT_CLAUDE || Bun.which("claude", { PATH: process.env.PATH ?? "" }));
const ON_CLAUDE = new Set<string>(["cli", "pool", "oneshot"]);

export type EngineView = {
  id: string;
  label: string;
  kind: "builtin" | "plugin";
  ready: boolean; // a turn can run on it now
  ownModel: boolean; // it picks its own model (purrbot passes only provider/id)
  note?: string;
  on?: boolean; // a plugin: turned on in Settings → Plugins
  status?: string; // a plugin: what it last said
  default?: boolean; // a turn that names no engine runs on this one
};

// the built-ins, then every engine plugin found (on or off). A plugin may not take a built-in's name.
export function engineViews(): EngineView[] {
  const running = new Map(enginePlugins().map((e) => [e.id, e]));
  const cfg = readConfig().plugins ?? {};
  const plugins: EngineView[] = engineLibrary()
    .filter((p) => !isBuiltin(p.id))
    .map((p) => {
      const r = running.get(p.id);
      return { id: p.id, label: p.engine!.label, kind: "plugin", ready: Boolean(r?.ready), ownModel: p.engine!.ownModel, ...(p.engine!.note ? { note: p.engine!.note } : {}), on: pluginOn(p, cfg[p.id]), status: r?.status ?? "off" };
    });
  const claude = hasClaude();
  const builtins = BUILTIN_ENGINES.filter((id) => claude || !ON_CLAUDE.has(id)).map((id) => ({ id, kind: "builtin" as const, ready: true, ...BUILTIN[id] }));
  // the order of the pickers: the default engine, omp, the other plugins, then what runs on Claude Code
  const first = defaultEngine();
  const rank = (e: EngineView) => (e.id === first ? 0 : e.id === FIRST_ENGINE ? 1 : e.id === "omp" ? 2 : e.kind === "plugin" ? 3 : 4);
  return [...builtins, ...plugins]
    .map((e, i) => ({ e: e.id === first ? { ...e, default: true } : e, i }))
    .sort((a, b) => rank(a.e) - rank(b.e) || a.i - b.i)
    .map((x) => x.e);
}

export type Picked = { id: string; plugin?: EnginePlugin } | { status: 409; error: string };

// The engine a turn runs on, from the name the turn, its session, its folder or Settings chose. A running engine plugin
// by that name runs it; one that is off or not ready refuses (409), so a folder set to thClaws never quietly answers on
// Claude. A debug turn runs one-shot (its debug file belongs to one process); any other name runs on the warm pool, as
// before engines were plugins.
export function pickEngine(name: string, debug: boolean): Picked {
  if (name === "omp" || name === "cli") return { id: name };
  if (!isBuiltin(name)) {
    const plugin = enginePlugin(name);
    if (plugin?.ready) return { id: name, plugin };
    if (plugin) return { status: 409, error: `engine ${plugin.label} is not ready (${plugin.status}): see Settings → Plugins` };
    const found = engineLibrary().find((p) => p.id === name);
    if (found) return { status: 409, error: `engine ${found.engine!.label} is off: turn its plugin on in Settings → Plugins, or pick another engine` };
  }
  return { id: name === "oneshot" || debug ? "oneshot" : "pool" };
}

// an engine that picks its own model: omp, or a plugin that says so
export const ownModelEngine = (id: string) => id === "omp" || Boolean(enginePlugin(id)?.ownModel);

// ── a team member's engine (its config or its line in the team file: workspaces/teams.ts, or Bot settings) ───────────
/** one of Claude Code's own three */
export const onClaudeCode = (id: string) => ON_CLAUDE.has(id);

/**
 * What is wrong with an engine name in a team file or a setting: null when this server has that engine, or when none is
 * named. An engine plugin that is off is known: a turn on it is refused with the way to turn it on (pickEngine).
 */
export function engineProblem(name: unknown): string | null {
  if (name === undefined || name === null || name === "") return null;
  const known = engineViews().map((e) => e.id);
  return typeof name === "string" && known.includes(name) ? null : `engine "${String(name)}" is not one of: ${known.join(", ")}`;
}

// Who may name a turn's engine, and in which order they are asked: the turn itself (the CLI's --engine, a test), its
// session (a chat stays on the engine that holds its history), the team member whose turn it is, the folder's choice in
// the composer, and last Settings (else PURRBOT_ENGINE, else thClaws).
export type EngineNames = { turn?: string | null; session?: string | null; member?: string | null; folder?: string | null };
export const engineOf = (n: EngineNames): string => n.turn || n.session || n.member || n.folder || defaultEngine();

/**
 * The engine a member brings to its turns. Its sleep: words name Claude Code's engines (ad hoc = claude -p, short = the
 * warm pool: sessions/keep.ts), so they count only on a machine that has a Claude Code, and after its engine:.
 */
export const memberEngine = (m: { engine?: string; sleep?: Sleep } | null | undefined): string | undefined => m?.engine ?? (hasClaude() ? engineOfSleep(m?.sleep) : undefined);

/**
 * The model a member brings to a turn on `engine`. It belongs to the member's own engine: a turn on another one (the
 * turn or an older session named it) takes that engine's default. thClaws and omp take provider/id, Claude Code its own
 * names; a name of the other kind is left out.
 */
export function memberModel(m: { engine?: string; model?: string } | null | undefined, engine: string): string | undefined {
  if (!m?.model || (m.engine && m.engine !== engine)) return undefined;
  return m.model.includes("/") === ownModelEngine(engine) ? m.model : undefined;
}

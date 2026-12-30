// What a terminal or a herdr pane opens on a machine that has no Claude Code: the engine of its folder, thClaws or omp,
// with that engine's own screen, on the same GLM key as a chat. It starts a conversation of its own there: a chat's
// session has one writer, and neither engine locks its sessions against a second one.
import { GLM_MODEL, glmKeyFile } from "../core/glm";
import { readPrefs } from "../workspaces/prefs";
import { ompBin } from "./omp";
import { defaultEngine } from "./registry";

export type EngineScreen = { engine: "thclaws" | "omp"; argv: string[] };

/** the program of a folder's engine; model: provider/id, any other name (Claude Code's "opus") is not theirs */
export function engineScreen(cwd: string, model?: string | null): EngineScreen {
  const m = model?.includes("/") ? model : GLM_MODEL;
  if ((readPrefs().engine?.[cwd] ?? defaultEngine()) === "omp") return { engine: "omp", argv: [ompBin(), "--model", m] };
  return { engine: "thclaws", argv: [Bun.which("thclaws") ?? "thclaws", "--cli", "-m", m] };
}

const q = (s: string) => `'${s.replace(/'/g, "'\\''")}'`;

/**
 * The same as a line for a herdr pane's shell. The pane reads the key itself, so the key is never typed into its
 * scrollback. herdr knows omp when it sees it; thClaws it does not, so the line says who sits there (always as idle:
 * thClaws tells nobody when a turn starts or ends), and herdr forgets it when the shell's prompt is back.
 */
export function engineLine(cwd: string): { engine: EngineScreen["engine"]; line: string } {
  const { engine, argv } = engineScreen(cwd);
  const hello = engine === "thclaws" ? `herdr pane report-agent "$HERDR_PANE_ID" --source purrclaws --agent thclaws --state idle; ` : "";
  return { engine, line: `${hello}ZAI_API_KEY="\${ZAI_API_KEY:-$(head -n1 ${q(glmKeyFile())})}" ${argv.map(q).join(" ")}` };
}

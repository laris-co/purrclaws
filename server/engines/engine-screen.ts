// An engine in a terminal: the program of thClaws or omp with its own screen, on the same GLM key as a chat. A new terminal
// of a folder that is not on Claude Code opens it, and so does a member's herdr pane. It starts a conversation of its own
// there: a chat's session has one writer, and neither engine locks its sessions against a second one.
import { hasHerdr } from "../core/env";
import { GLM_MODEL, glmKeyFile } from "../core/glm";
import { ompBin } from "./omp";

export type EngineScreen = { engine: "thclaws" | "omp"; argv: string[] };

/** can a member on this engine sit in a herdr pane here? */
export const hasScreen = (engine: string): boolean => (engine === "thclaws" || engine === "omp") && hasHerdr();

/** the program: omp's, and thClaws' for any other name. model: provider/id; any other name (Claude Code's "opus") is not theirs */
export function engineScreen(engine: string, model?: string | null): EngineScreen {
  const m = model?.includes("/") ? model : GLM_MODEL;
  if (engine === "omp") return { engine, argv: [ompBin(), "--model", m] };
  return { engine: "thclaws", argv: [Bun.which("thclaws") ?? "thclaws", "--cli", "-m", m] };
}

const q = (s: string) => `'${s.replace(/'/g, "'\\''")}'`;

/**
 * The same as a line for a herdr pane's shell. The pane reads the key itself, so the key is never typed into its
 * scrollback. herdr knows omp when it sees it; thClaws it does not, so the line says who sits there (always as idle:
 * thClaws tells nobody when a turn starts or ends), and herdr forgets it when the shell's prompt is back.
 */
export function engineLine(name: string, model?: string | null): { engine: EngineScreen["engine"]; line: string } {
  const { engine, argv } = engineScreen(name, model);
  const hello = engine === "thclaws" ? `herdr pane report-agent "$HERDR_PANE_ID" --source purrclaws --agent thclaws --state idle; ` : "";
  return { engine, line: `${hello}ZAI_API_KEY="\${ZAI_API_KEY:-$(head -n1 ${q(glmKeyFile())})}" ${argv.map(q).join(" ")}` };
}

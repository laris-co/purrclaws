// What a server with its engines inside needs in the test home, and the Bun server does not: thClaws' own session files (the
// Bun server's thClaws keeps none here, its stand-in knows no session), and omp's package, whose SDK the server's omp host loads.
import { existsSync, mkdirSync, readdirSync, readFileSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { ROOT } from "./paths";

const PACKAGE = "@oh-my-pi/pi-coding-agent";
/** the version crates/omp-sdk was written for */
export const OMP = /TESTED: &str = "([\d.]+)"/.exec(readFileSync(join(ROOT, "crates/omp-sdk/src/lib.rs"), "utf8"))?.[1] ?? "latest";
const OWN = join(homedir(), ".cache", "purrclaws-omp");
/** a package.json of its own: without one, bun walks up and installs into the first project above, a home folder's say */
export const INSTALL_OMP = `mkdir -p ${OWN} && cd ${OWN} && echo '{"private":true}' > package.json && bun add ${PACKAGE}@${OMP}`;

const modules = (): string[] => [process.env.CONTRACT_OMP, join(OWN, "node_modules"), join(homedir(), ".bun/install/global/node_modules")].filter((d): d is string => Boolean(d));
const versionIn = (dir: string): string | null => {
  try {
    return (JSON.parse(readFileSync(join(dir, PACKAGE, "package.json"), "utf8")) as { version: string }).version;
  } catch {
    return null;
  }
};
/** the folder of node_modules with omp of that version: `CONTRACT_OMP`, one this computer has */
export const ompModules = (): string | null => modules().find((d) => versionIn(d) === OMP) ?? null;

/** ~/.bun/install/global, where a server looks for omp when no `omp` on its PATH leads to the package (the stand-in does not) */
function linkOmp(home: string) {
  const from = ompModules();
  if (!from) return;
  const to = join(home, ".bun/install/global/node_modules/@oh-my-pi");
  mkdirSync(dirname(to), { recursive: true });
  symlinkSync(join(from, "@oh-my-pi"), to);
}

type Block = Record<string, unknown> & { type: string };
type Line = { type: string; session?: string; cwd?: string; at?: number; message?: { content: Block[]; model?: string } };
const parsed = (l: string): Line[] => {
  try {
    return [JSON.parse(l) as Line];
  } catch {
    return []; // the seed has a line that was cut in the middle
  }
};
/** The sessions of the seed that thClaws had (`plugin-data/thclaws/sessions`), as thClaws writes them itself: the talk is the
 *  one of the server's transcript, so both know the same words. */
function sessions(home: string) {
  const data = join(home, ".config/purrbot"), had = join(data, "plugin-data/thclaws/sessions"), projects = join(home, ".purrbot/projects");
  const folders = new Set<string>();
  for (const f of readdirSync(had)) {
    const { id, cwd } = JSON.parse(readFileSync(join(had, f), "utf8")) as { id: string; cwd: string };
    const file = readdirSync(projects).map((d) => join(projects, d, `${id}.jsonl`)).find((p) => existsSync(p));
    if (!file || !existsSync(cwd)) continue;
    const lines = readFileSync(file, "utf8").split("\n").flatMap(parsed);
    const seconds = (l: Line) => Math.floor((l.at ?? 0) / 1000);
    const block = (b: Block): Block => (b.type === "thinking" ? { type: "thinking", content: b.thinking } : b);
    const talk = lines.filter((l) => l.message).map((l) => ({ type: l.type, content: l.message!.content.map(block), timestamp: seconds(l), ...(l.message!.model ? { model: l.message!.model } : {}) }));
    const dir = join(cwd, ".thclaws/state/sessions"), out = join(dir, `${id}.jsonl`);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(cwd, ".thclaws/state/.gitignore"), "*\n");
    writeFileSync(out, [{ type: "header", id, model: "zai/glm-5.4", cwd, created_at: seconds(lines[0]) }, ...talk].map((x) => `${JSON.stringify(x)}\n`).join(""));
    const last = talk.at(-1)?.timestamp ?? 0;
    utimesSync(out, last, last);
    folders.add(cwd);
  }
  writeFileSync(join(data, "thclaws-folders"), [...folders].map((d) => `${d}\n`).join(""));
}

/** thClaws reads `ZAI_BASE_URL`, omp does not: its own `models.yml`, in the folder the server gives it, names the other of
 *  the two APIs of the same model */
export function pointOmp(home: string, zaiBaseUrl: string) {
  const agent = join(home, ".config/purrbot/omp/agent");
  mkdirSync(agent, { recursive: true, mode: 0o700 });
  writeFileSync(join(agent, "models.yml"), `providers:\n  zai:\n    baseUrl: ${new URL("/zai", zaiBaseUrl).href}\n`);
}

export function forEnginesInside(home: string) {
  sessions(home);
  linkOmp(home);
}

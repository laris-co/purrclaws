// The engines a turn can run on (GET /api/engines), in the server's order: thClaws, omp, engine plugins. The Bun server
// also names Claude Code's three where the machine has one; this app runs without it, so they are not offered. Fetched
// once a page load and shared by the composer, Settings and the model picker; Settings → Plugins asks again after a
// switch. The page names no engine by itself, except the one it falls back to until the server answers (or for a person
// who may not ask: the list is for admins).
import { useEffect, useState } from "react";
import { t } from "./i18n";
import { type EngineView, type ModelOption, getEngineModels, getEngines, getOmpModels } from "./api";

const CLAUDE = new Set(["cli", "pool", "oneshot"]);

let known: EngineView[] | null = null;
let asking: Promise<EngineView[]> | null = null;
const seen = new Set<(v: EngineView[]) => void>();

export function loadEngines(again = false): Promise<EngineView[]> {
  if (known && !again) return Promise.resolve(known);
  if (asking && !again) return asking;
  asking = getEngines()
    .then((all) => {
      const v = all.filter((e) => !CLAUDE.has(e.id));
      known = v;
      for (const f of seen) f(v);
      return v;
    })
    .catch(() => known ?? [])
    .finally(() => {
      asking = null;
    });
  return asking;
}

export function useEngines(): EngineView[] {
  const [v, setV] = useState<EngineView[]>(known ?? []);
  useEffect(() => {
    seen.add(setV);
    void loadEngines();
    return () => {
      seen.delete(setV);
    };
  }, []);
  return v;
}

export const enginePlugins = (v: EngineView[]) => v.filter((e) => e.kind === "plugin");
/** the engine of a turn that names none: Settings' choice, else the one the server marks, else thClaws */
export const defaultEngine = (v: EngineView[], chosen?: string) => chosen || v.find((e) => e.default)?.id || "thclaws";
/** what a picker offers: every engine that is on, and the folder's own choice even when it is off */
export const engineChoices = (v: EngineView[], chosen?: string) => v.filter((e) => (e.kind === "builtin" ? e.on !== false : e.on) || e.id === chosen);
/** the switch of an engine, ours or a plugin's: what the server says when it refuses is the error */
export async function switchEngine(id: string, on: boolean): Promise<void> {
  const r = await fetch(`/api/engines/${encodeURIComponent(id)}`, { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ on }) });
  if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `HTTP ${r.status}`);
  await loadEngines(true);
}
/** an engine that picks its own model and lists its own (omp, thClaws): its model choice is kept apart from the others' */
export const ownModel = (v: EngineView[], id: string) => id === "omp" || id === "thclaws" || Boolean(v.find((e) => e.id === id)?.ownModel);
const NAME: Record<string, string> = { thclaws: "thClaws" }; // before the server's list is here, or for a person who may not ask
export const engineLabel = (v: EngineView[], id: string) => v.find((e) => e.id === id)?.label ?? NAME[id] ?? id;

/** the models an engine offers, provider/id */
export const modelsOf = (id: string): Promise<ModelOption[]> => (id === "omp" ? getOmpModels() : getEngineModels(id));
/** its models for a picker: null while they load, and when the engine does not say */
export function useModelsOf(id: string): ModelOption[] | null {
  const [v, setV] = useState<ModelOption[] | null>(null);
  useEffect(() => {
    let stop = false;
    setV(null);
    modelsOf(id).then((m) => !stop && setV(m), () => {});
    return () => {
      stop = true;
    };
  }, [id]);
  return v;
}

// The model of each engine lives in prefs.model: "<engine>:<bot>" is what a bot's chats chose in the composer,
// "<engine>:*" what Settings > Engines chose for the rest. No entry (or "") is the engine's own default.
export const engineModelKey = (engine: string, bot = "*") => `${engine}:${bot}`;
/** the program that opens a session of this engine in a terminal, or null when only its plugin knows */
export const engineProgram = (engine: string | undefined): string | null => (!engine ? "claude" : engine === "thclaws" || engine === "omp" ? engine : null);

/** an engine's state in words: "ready", or what it lacks (the engine's own sentence, as the server gives it) */
export const engineStatus = (e: EngineView): string => {
  const own = e.status && !/^(on|off|running|starting|stopped|ready)$/i.test(e.status) ? e.status : "";
  if (e.ready) return own || t("ready");
  return own || (e.status === "starting" ? t("starting…") : e.on === false || e.status === "off" ? t("off: turn it on in Settings → Engines") : t("not ready"));
};
// what each of the two is, for the pickers; an engine plugin brings its own line
const NOTE: Record<string, string> = {
  thclaws: t("The first engine. Answers on GLM, and on your model services"),
  omp: t("oh-my-pi, the second engine. Answers on GLM"),
};
export const engineNote = (e: EngineView): string => NOTE[e.id] ?? e.note ?? t("An engine plugin");

// Another GLM key is kept as a "provider" of config.json (the wire's name): a name, and the NAME of the pass entry the key
// is read from. Only Z.ai's own address takes a GLM key, so a provider with another one is left alone and not offered.
export const GLM_DOOR = "https://api.z.ai/api/anthropic";
export const isGlmHost = (host: string) => /^([\w-]+\.)*z\.ai$/.test(host);
export const isGlmProvider = (p: { baseUrl: string }): boolean => {
  try {
    return isGlmHost(new URL(p.baseUrl).host);
  } catch {
    return false;
  }
};
/** where a turn's calls went, for a row that has room for a host: "api.z.ai (Z.ai)" is api.z.ai; null when the server could not tell */
export const goesTo = (dest: string | null | undefined): string | null => (!dest || dest === "?" || dest === "the engine's own provider" ? null : dest.replace(/\s*\(.*\)$/, ""));
/** does the whole name of a model say no more than its short one? "upstairs/qwen3-8b" beside "qwen3-8b" (its note names the
 * service) does not, "zai/glm-5.4" beside "GLM-5.4" does */
export const saysTheSame = (whole: string, short: string): boolean => whole === short || whole.endsWith(`/${short}`);
/** a model in one line, for a plain list: "GLM-5.4 · zai/glm-5.4", "upstairs/qwen3-8b" */
export const modelInALine = (m: { value: string; displayName: string }): string => (saysTheSame(m.value, m.displayName) ? m.value : `${m.displayName} · ${m.value}`);
/** "zai/glm-5.4:high" -> "glm-5.4": a model as a card has room for it (its whole name is in the tooltip) */
export const shortModel = (m: string) => m.replace(/^.*\//, "").replace(/:.*$/, "");

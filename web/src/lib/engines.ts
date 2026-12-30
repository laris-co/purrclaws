// The engines a turn can run on (GET /api/engines), in the server's order: thClaws, omp, engine plugins, and Claude Code's
// own three where the machine has one. Fetched once a page load and shared by the composer, Settings and the model
// picker; Settings → Plugins asks again after a switch. The page names no engine by itself, except the one it falls back
// to until the server answers (or for a person who may not ask: the list is for admins).
import { useEffect, useState } from "react";
import { type EngineView, getEngineModels, getEngines, getModels, getOmpModels, type ModelOption } from "./api";

let known: EngineView[] | null = null;
let asking: Promise<EngineView[]> | null = null;
const seen = new Set<(v: EngineView[]) => void>();

export function loadEngines(again = false): Promise<EngineView[]> {
  if (known && !again) return Promise.resolve(known);
  if (asking && !again) return asking;
  asking = getEngines()
    .then((v) => {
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
export const engineChoices = (v: EngineView[], chosen?: string) => v.filter((e) => e.kind === "builtin" || e.on || e.id === chosen);
/** an engine that picks its own model and lists its own (omp, thClaws): its model choice is kept apart from Claude's */
export const ownModel = (v: EngineView[], id: string) => id === "omp" || id === "thclaws" || Boolean(v.find((e) => e.id === id && e.kind === "plugin")?.ownModel);
export const engineLabel = (v: EngineView[], id: string) => v.find((e) => e.id === id)?.label ?? id;
/** the models an engine offers: its own list (omp, thClaws), or what Claude Code offers for these credentials */
export const modelsOf = (v: EngineView[], id: string, cwd: string, auth: string): Promise<ModelOption[]> => (id === "omp" ? getOmpModels() : ownModel(v, id) ? getEngineModels(id) : getModels(cwd, auth));
/** "zai/glm-5.4:high" -> "glm-5.4": a model as a card has room for it (its whole name is in the tooltip) */
export const shortModel = (m: string) => m.replace(/^.*\//, "").replace(/:.*$/, "");

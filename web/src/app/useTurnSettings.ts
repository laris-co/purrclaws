// The settings a turn runs with, remembered per folder or bot: environment, model, permissions, engine.
import { useEffect, useState } from "react";
import { type Config, type Permission, type Prefs, type SessionInfo, type WsBot, getAuth, getModels } from "../lib/api";
import { botKeyOf } from "../lib/bots";
import { defaultEngine, engineLabel, engineModelKey, modelsOf, ownModel, useEngines } from "../lib/engines";
import { type Route } from "../lib/lib";
import { type AppState } from "./useAppState";

// Where a turn's environment and key come from: the server's own, the folder's .envrc, or another GLM key of Settings
// ("provider:<id>"; one that is gone is refused by the server in words, never replaced here without a word). A config or a
// team file made for purrbot may still name a Claude login ("token:<name>"): no engine here uses one, so it is no choice.
const envChoice = (v: string | undefined) => (v === "server" || v === "folder" || v?.startsWith("provider:") ? v : undefined);

type Deps = Pick<AppState, "authOpts" | "setAuthOpts" | "setModels"> & {
  cwd: string;
  route: Route;
  wsBot: WsBot | undefined;
  config: Config;
  prefs: Prefs;
  savePrefs: (next: Prefs) => void;
  current: SessionInfo | undefined;
};

export function useTurnSettings({ cwd, route, wsBot, config, authOpts, setAuthOpts, prefs, savePrefs, current, setModels }: Deps) {
  // environment: remembered per folder; default = the folder's .envrc when it brings a model key of its own, else the server's
  useEffect(() => {
    if (!cwd) return setAuthOpts(null);
    let stop = false;
    getAuth(cwd)
      .then((o) => !stop && setAuthOpts(o))
      .catch(() => !stop && setAuthOpts(null));
    return () => {
      stop = true;
    };
  }, [cwd]);
  const auth =
    envChoice(prefs.auth[cwd]) ??
    envChoice(route.page === "new" ? route.auth : undefined) ??
    envChoice(config.defaultAuth) ??
    (authOpts?.folder.status === "allowed" && authOpts.folder.hasClaudeAuth ? "folder" : "server");
  const setAuth = (a: string) => savePrefs({ ...prefs, auth: { ...prefs.auth, [cwd]: a } });

  // the model, remembered per bot
  const botKey = cwd ? botKeyOf(cwd).key : "";
  // the engine this folder's turns run on, in the server's order (engines/registry.ts engineOf): the session's own (omp,
  // an engine plugin), the team member's (the one this page is for, else the one who lives in the folder), the folder's,
  // Settings'
  const engines = useEngines();
  const member = wsBot?.engine ? wsBot : authOpts?.member;
  const engineNow = current?.engine || member?.engine || (cwd && prefs.engine?.[cwd]) || defaultEngine(engines, config.engine);
  // an engine that picks its own models (thClaws, omp) lists them (provider/id), kept under "<engine>:<bot>"
  const ownEngine = ownModel(engines, engineNow) ? engineNow : "";
  const modelKey = ownEngine ? engineModelKey(ownEngine, botKey) : botKey;
  const modelChoice = prefs.model[modelKey] ?? ""; // what was chosen here; "" = the default below
  // the bot's own model (only a provider/id fits these engines, and only on the bot's own engine), else the engine's in
  // Settings; "" = the engine's own
  const named = wsBot?.model ?? authOpts?.member?.model;
  const botModel = !ownEngine || (named?.includes("/") && (member?.engine ?? ownEngine) === ownEngine) ? named : undefined;
  const modelDefault = botModel || (ownEngine ? prefs.model[engineModelKey(ownEngine)] : config.defaultModel) || "";
  // permissions, remembered per folder on the server (prefs.perm), so turns started by ⌘J, sync or another bot
  // use the same choice; an older choice kept only in this browser still counts until it is saved there
  const [permTick, setPermTick] = useState(0);
  const permission = ((cwd && (prefs.perm?.[cwd] || localStorage.getItem(`purrbot-perm:${cwd}`))) || config.defaultPermission || "default") as Permission;
  // a choice made before it was kept on the server: copy it up once, so hub turns see it too
  useEffect(() => {
    const local = cwd ? localStorage.getItem(`purrbot-perm:${cwd}`) : null;
    if (cwd && local && !prefs.perm?.[cwd] && prefs.pinnedSessions) savePrefs({ ...prefs, perm: { ...(prefs.perm ?? {}), [cwd]: local } });
  }, [cwd, prefs.perm?.[cwd ?? ""]]);
  // engine per folder (prefs.engine): "" = Settings' engine. A session stays on the engine it began on.
  const engineChoice = cwd ? (prefs.engine?.[cwd] ?? "") : "";
  const setEngine = (e: string) => {
    if (!cwd) return;
    const next = { ...(prefs.engine ?? {}) };
    if (e) next[cwd] = e;
    else delete next[cwd];
    savePrefs({ ...prefs, engine: next });
  };
  const setPermission = (p: Permission) => {
    if (!cwd) return;
    localStorage.setItem(`purrbot-perm:${cwd}`, p);
    savePrefs({ ...prefs, perm: { ...(prefs.perm ?? {}), [cwd]: p } });
    setPermTick(permTick + 1);
  };

  const setModelChoice = (m: string) => savePrefs({ ...prefs, model: { ...prefs.model, [modelKey]: m } });
  useEffect(() => {
    if (!cwd) return setModels(null);
    let stop = false;
    (ownEngine ? modelsOf(ownEngine) : getModels(cwd, auth))
      .then((m) => !stop && setModels(m))
      .catch(() => !stop && setModels(null));
    return () => {
      stop = true;
    };
  }, [cwd, auth, ownEngine]);
  // a member with an engine of its own: the composer names it, and Bot settings (or the team file) is where it changes
  const engineOwner = !current?.engine && member?.engine ? { engine: member.engine, name: member.name } : null;
  return { auth, setAuth, modelChoice, modelDefault, permission, engineNow, engineName: engineLabel(engines, engineNow), engineChoice, engineOwner, setEngine, setPermission, setModelChoice };
}

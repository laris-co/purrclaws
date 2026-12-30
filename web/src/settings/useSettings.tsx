// All of the Settings page's state, loading and saving, and the pieces every look shows (the option lists, the paths,
// the look picker): one hook, so each look's layout is its own component.
import { Check } from "lucide-react";
import { useEffect, useState } from "react";
import { type Config, getConfig, type Prefs, type Provider, putConfig } from "../lib/api";
import { defaultEngine, engineLabel, engineModelKey, engineStatus, loadEngines, useEngines } from "../lib/engines";
import { LOOK, LOOKS, SITE_LOOK_DEFAULT, setLook } from "../lib/look";
import { hosted } from "../lib/host";
import { type Info, KEYS, type Sec } from "./parts";
import { t } from "../lib/i18n";

export function useSettings(dark: boolean, setDark: (v: boolean) => void, prefs: Prefs, savePrefs: (next: Prefs) => Promise<Error | null>) {
  const [cfg, setCfg] = useState<Config>({});
  const [saved, setSaved] = useState<Config>({});
  const [info, setInfo] = useState<Info | null>(null);
  const [modelDraft, setModelDraft] = useState<Record<string, string>>({}); // engine id -> model, not saved yet
  const [notKept, setNotKept] = useState(false); // the server did not take the models: Save stays there to try again
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [grouping, setGrouping] = useState(() => localStorage.getItem("purrbot-sidebar") ?? "bots");
  const [debugOpen, setDebugOpen] = useState(() => localStorage.getItem("purrbot-debug") === "1");
  // the Claude look shows one section at a time; Purple opens Providers, Import defaults and the paths in place
  // #/settings?s=people opens one section (the People link, a pending login's notice)
  const [section, setSection] = useState<Sec>(() => {
    const s = new URLSearchParams(location.hash.split("?")[1] ?? "").get("s");
    return (["engines", "plugins", "people", "account", "import", "browser", "kept", "hidden"] as const).find((x) => x === s) ?? "engines";
  });
  const loadInfo = (): Promise<Info | null> =>
    fetch("/api/info")
      .then((r) => r.json())
      .then((i: Info) => (setInfo(i), i))
      .catch(() => null);

  useEffect(() => {
    getConfig().then((c) => {
      setCfg(c);
      setSaved(c);
    });
    void loadInfo();
  }, []);
  useEffect(() => {
    localStorage.setItem("purrbot-sidebar", grouping);
  }, [grouping]);
  useEffect(() => {
    localStorage.setItem("purrbot-debug", debugOpen ? "1" : "0");
  }, [debugOpen]);

  // each engine's model is a pref ("<engine>:*", lib/engines.ts), the rest is config.json; one Save writes both
  const savedModel = (id: string) => prefs.model[engineModelKey(id)] ?? "";
  const engineModel = (id: string) => modelDraft[id] ?? savedModel(id);
  const engineModelChanged = (id: string) => engineModel(id) !== savedModel(id);
  const setEngineModel = (id: string, m: string) => (setModelDraft((d) => ({ ...d, [id]: m })), setDone(false));
  const modelsChanged = Object.keys(modelDraft).filter(engineModelChanged);
  const cfgDirty = JSON.stringify(cfg) !== JSON.stringify(saved);
  const dirty = cfgDirty || modelsChanged.length > 0 || notKept;
  const changed = (k: keyof Config) => JSON.stringify(cfg[k]) !== JSON.stringify(saved[k]);
  const changes = Math.max(cfgDirty ? 1 : 0, (Object.keys({ ...saved, ...cfg }) as (keyof Config)[]).filter(changed).length) + (notKept ? Object.keys(modelDraft).length : modelsChanged.length);
  const sectionChanged = (s: Sec) => Boolean(KEYS[s]?.some(changed)) || (s === "engines" && modelsChanged.length > 0);
  const set = (k: keyof Config, v: string | number | Provider[] | undefined) => {
    setCfg({ ...cfg, [k]: v === "" ? undefined : v });
    setDone(false);
  };
  // a key that goes takes the default that names it along: a new chat would be refused ("no provider ...")
  const removeProvider = (id: string) => {
    setCfg({ ...cfg, providers: (cfg.providers ?? []).filter((p) => p.id !== id), ...(cfg.defaultAuth === `provider:${id}` ? { defaultAuth: undefined } : {}) });
    setDone(false);
  };
  const save = async () => {
    setError(null);
    try {
      if (cfgDirty) {
        const c = await putConfig(cfg);
        setCfg(c);
        setSaved(c);
        void loadEngines(true); // the list marks the default one, and the composer reads it there
      }
      if (modelsChanged.length || notKept) {
        // every draft, not only what differs: after a failed try the page's own prefs already hold them
        const failed = await savePrefs({ ...prefs, model: { ...prefs.model, ...Object.fromEntries(Object.entries(modelDraft).map(([id, m]) => [engineModelKey(id), m])) } });
        setNotKept(Boolean(failed));
        if (failed) throw failed;
      }
      setModelDraft({});
      setDone(true);
      void loadInfo();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  // the choices every look offers: what the server can run, in its order (thClaws first). One that is not ready cannot
  // be picked (every turn would be refused) unless it already is the engine
  const engines = useEngines();
  const engineNow = defaultEngine(engines, cfg.engine);
  const engineOptions = (
    <>
      {engines.map((e) => (
        <option key={e.id} value={e.id} disabled={!e.ready && engineNow !== e.id}>
          {e.ready ? e.label : t("@engine · @status", { "@engine": e.label, "@status": engineStatus(e) })}
        </option>
      ))}
      {/* a name in config.json this server has no engine for: shown as it is, so Save does not change it unseen */}
      {!engines.some((e) => e.id === engineNow) && <option value={engineNow}>{engines.length ? t("@engine · not on this server", { "@engine": engineLabel(engines, engineNow) }) : engineLabel(engines, engineNow)}</option>}
    </>
  );
  const kept = [
    [t("Server settings"), info?.configFile ?? "~/.config/purrbot/config.json"],
    [t("Pins, hidden sessions, engines and models"), "~/.config/purrbot/prefs.json"],
    [t("Imported workspaces"), "~/.config/purrbot/workspaces/"],
    [t("Backups from Reset"), "~/.config/purrbot/backups/"],
    [t("Attached files"), "~/.cache/purrbot/uploads/"],
    [t("Bot icons in a repo"), t("<bot folder>/.purrbot/bot.json")],
    [t("Conversations"), "~/.purrbot/projects/"],
  ];
  const server = info ? `${info.host}:${info.port}` : "…";
  // the look picker: each look a card with its three colours; a pick reloads the page
  const lookCards = (grid: string) => (
    <div className={grid}>
      {LOOKS.map((l) => (
        <button
          key={l.id}
          type="button"
          onClick={() => l.id !== LOOK && setLook(l.id)}
          aria-pressed={l.id === LOOK}
          className={`flex items-center gap-3 rounded-xl border p-2.5 text-left ${l.id === LOOK ? "border-ginger-fill" : "border-line hover:bg-raise"}`}
        >
          <span className="flex h-10 w-14 shrink-0 items-center justify-center gap-1 rounded-lg border border-black/10" style={{ background: l.swatch[0] }} aria-hidden>
            <span className="size-2.5 rounded-full" style={{ background: l.swatch[1] }} />
            <span className="h-1.5 w-5 rounded-full" style={{ background: l.swatch[2] }} />
          </span>
          <span className="min-w-0 flex-1">
            <span className="flex items-center gap-1.5 text-[13.5px] font-medium">
              {l.name}
              {l.id === SITE_LOOK_DEFAULT && <span className="rounded bg-raise px-1 text-[10.5px] font-normal text-faint">{t("default here")}</span>}
            </span>
            <span className="block truncate text-[12px] text-faint">{l.note}</span>
          </span>
          {l.id === LOOK && <Check size={15} className="shrink-0 text-ginger" />}
        </button>
      ))}
    </div>
  );
  // the hosted copies of this page, with this purrbot already picked (only on the page purrbot serves itself)
  const siteLinks = (pill: string) => (
    <div className="flex flex-wrap gap-2">
      {(info?.sites ?? []).map((site) => {
        const look = LOOKS.find((l) => l.site && site === `https://${l.site}.buildwithoracle.com`);
        return (
          <a key={site} href={`${site}/?host=${encodeURIComponent(location.origin)}`} target="_blank" rel="noopener" className={pill}>
            <span className="font-medium">{new URL(site).host}</span>
            {look && <span className="text-faint"> · {look.name}</span>}
          </a>
        );
      })}
    </div>
  );
  const sites = !hosted && !!info?.sites?.length;

  const theme = { label: t("Theme"), value: dark ? "dark" : "light", onChange: (v: string) => setDark(v === "dark"), options: [{ value: "light", label: t("Light") }, { value: "dark", label: t("Dark") }] };
  const sidebar = { label: t("Sidebar grouping"), value: grouping, onChange: setGrouping, options: [{ value: "bots", label: t("Bots") }, { value: "folders", label: t("Folders") }, { value: "sessions", label: t("Sessions") }] };
  const notSaved = changes === 1 ? t("@n change not saved", { "@n": changes }) : t("@n changes not saved", { "@n": changes });
  return { cfg, info, loadInfo, error, done, debugOpen, setDebugOpen, section, setSection, dirty, changed, sectionChanged, set, removeProvider, save, engineNow, engineOptions, engineModel, setEngineModel, engineModelChanged, kept, server, lookCards, siteLinks, sites, theme, sidebar, notSaved };
}
export type SettingsState = ReturnType<typeof useSettings>;

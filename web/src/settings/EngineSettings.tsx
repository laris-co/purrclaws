// Settings > Engines: which engine a turn runs on, how each one is now and the model it answers with, and the one key
// they share (GLM). An engine says its own state (GET /api/engines); where the key is comes with GET /api/info.
import { Plus, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { type EngineView, type Provider } from "../lib/api";
import { engineNote, engineStatus, GLM_DOOR, isGlmProvider, loadEngines, ownModel, switchEngine, useEngines, useModelsOf } from "../lib/engines";
import { t } from "../lib/i18n";
import { CCard, CRow, cBox, type Info, SelectBox } from "./parts";
import { ModelServices } from "./ModelServices";
import { Switch } from "./Plugins";
import { type SettingsState } from "./useSettings";

const link = "hit text-soft underline-offset-2 hover:text-ink hover:underline";

// omp's program is there and its key is not: it would refuse every turn, so that is not "ready". thClaws says so itself: it
// may have a model service to answer on without a GLM key
const stateOf = (e: EngineView, glm: Info["glm"]): { ok: boolean; said: string } =>
  e.ready && glm && !glm.from && e.id === "omp" ? { ok: false, said: t("needs the GLM key (below)") } : { ok: e.ready, said: engineStatus(e) };

export function EngineSettings({ s }: { s: SettingsState }) {
  const { cfg, info, changed, set, removeProvider, engineNow, engineOptions, engineModel, setEngineModel, engineModelChanged, loadInfo } = s;
  const engines = useEngines();
  const glm = info?.glm;
  const providers = cfg.providers ?? [];
  const keys = providers.filter(isGlmProvider);
  // the purrclaws image has no `pass`: a key there could not be read, so none is offered
  const noPass = Boolean((info as (Info & { noPass?: boolean }) | null)?.noPass);
  const setKey = (k: Provider) => set("providers", providers.map((p) => (p.id === k.id ? k : p)));
  const addKey = () => {
    let n = 2; // the server's own is the first
    while (providers.some((p) => p.id === `glm-${n}`)) n++;
    set("providers", [...providers, { id: `glm-${n}`, name: "", baseUrl: GLM_DOOR, keyRef: "" }]);
  };
  const [test, setTest] = useState<{ busy: boolean; said?: string }>({ busy: false });
  // asks the server again: is each engine ready, is the key there. A model's own answer is the Proof page's check
  const check = async () => {
    setTest({ busy: true });
    const [now, i] = await Promise.all([loadEngines(true), loadInfo()]);
    const at = new Date().toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });
    const all = now.map((e) => `${e.label}: ${stateOf(e, i?.glm).ok ? t("ready") : stateOf(e, i?.glm).said}`).join(" · ");
    setTest({ busy: false, said: t("Checked at @time. @all", { "@time": at, "@all": all || t("This server has no engine.") }) });
  };
  return (
    <div className="flex flex-col gap-4">
      <CCard>
        <CRow label={t("Default engine")} note={t("Runs a chat that has none of its own. A folder can pick another one in the box under a chat.")} dot={changed("engine")}>
          <SelectBox aria-label={t("Default engine")} className={`${cBox(changed("engine"))} pl-3`} value={engineNow} onChange={(e) => set("engine", e.target.value)}>
            {engineOptions}
          </SelectBox>
        </CRow>
        <CRow label={t("Environment")} note={t("Which variables and which GLM key a turn gets, in a folder with no choice of its own.")} dot={changed("defaultAuth")}>
          <SelectBox aria-label={t("Environment")} className={`${cBox(changed("defaultAuth"))} pl-3`} value={cfg.defaultAuth?.startsWith("token:") ? "" : (cfg.defaultAuth ?? "")} onChange={(e) => set("defaultAuth", e.target.value)}>
            <option value="">{t("Automatic")}</option>
            <option value="server">{t("Server env")}</option>
            <option value="folder">{t("Folder .envrc")}</option>
            {keys.map((k) => (
              <option key={k.id} value={`provider:${k.id}`}>
                {k.name || k.id}
              </option>
            ))}
            {cfg.defaultAuth?.startsWith("provider:") && !keys.some((k) => `provider:${k.id}` === cfg.defaultAuth) && <option value={cfg.defaultAuth}>{cfg.defaultAuth.slice(9)}</option>}
          </SelectBox>
          <p className="text-[12.5px] leading-4 text-faint">{t("Automatic: the folder's .envrc when it brings a model key of its own, else the server's.")}</p>
        </CRow>
        <CRow label={t("Idle terminal")} note={t("A terminal nobody watches ends after this long.")} dot={changed("orphanSeconds")}>
          <span className="flex items-center gap-2.5">
            <input
              type="number"
              min={5}
              max={3600}
              aria-label={t("Idle terminal, seconds")}
              className={`${cBox(changed("orphanSeconds"))} w-[90px] px-3 tabular`}
              value={cfg.orphanSeconds ?? 30}
              onChange={(e) => set("orphanSeconds", Number(e.target.value))}
            />
            <span className="text-[14px] leading-[18px] text-mute">{t("seconds")}</span>
          </span>
        </CRow>
      </CCard>
      <CCard>
        {engines.map((e) => (
          <EngineRow key={e.id} e={e} state={stateOf(e, glm)} own={ownModel(engines, e.id)} model={engineModel(e.id)} dot={engineModelChanged(e.id)} onModel={(m) => setEngineModel(e.id, m)} />
        ))}
        {!engines.length && <p className="py-4 text-[13px] leading-[18px] text-mute">{t("This server has no engine.")}</p>}
      </CCard>
      <CCard>
        <CRow label={t("GLM key")} note={t("One key for thClaws and omp, from Z.ai. Read again for every turn, never shown here.")}>
          {glm ? (
            <>
              <State ok={Boolean(glm.from)} text={glm.from ? t("There is a key") : t("No key yet")} />
              <p className="text-[13px] leading-[18px] text-mute">
                {glm.from === "env" ? t("From the variable") : glm.from ? t("From the file") : t("Put it on the first line of")} <span className="font-mono text-[12.5px] break-all text-soft">{glm.from === "env" ? "ZAI_API_KEY" : glm.file}</span>
              </p>
            </>
          ) : (
            <p className="text-[13px] leading-[18px] text-mute">{info ? t("This server does not say where its key is.") : "…"}</p>
          )}
        </CRow>
        <CRow label={t("More GLM keys")} note={noPass ? t("A second key is read from pass, which this install does not have: the one key above answers every chat.") : t("A second account, say. The key stays in pass: only the entry's name is kept here. Pick one per folder in the box under a chat.")} dot={changed("providers")}>
          {keys.map((k) => (
            <div key={k.id} className="flex w-full flex-wrap items-center gap-2">
              <input aria-label={t("Name")} placeholder={t("Name")} className={`${cBox(false)} min-w-[110px] flex-1 px-3`} value={k.name} onChange={(e) => setKey({ ...k, name: e.target.value })} />
              <input aria-label={t("pass entry")} placeholder={t("pass entry, e.g. glm/second")} className={`${cBox(false, true)} min-w-[130px] flex-1 px-3`} value={k.keyRef} onChange={(e) => setKey({ ...k, keyRef: e.target.value })} />
              <button type="button" aria-label={t("Remove @name", { "@name": k.name || k.id })} title={t("Remove @name", { "@name": k.name || k.id })} onClick={() => removeProvider(k.id)} className="grid size-[38px] shrink-0 place-items-center rounded-[10px] text-faint hover:bg-raise hover:text-ink">
                <Trash2 size={14} />
              </button>
            </div>
          ))}
          {keys.some((k) => !k.name.trim() || !k.keyRef.trim()) && <p className="text-[12.5px] leading-4 text-faint">{t("Both fields are needed: a row without one is not kept.")}</p>}
          {!noPass && (
            <button type="button" onClick={addKey} className="flex items-center gap-1.5 rounded-lg border border-select px-3 py-1.5 text-[13px] hover:bg-raise">
              <Plus size={13} /> {t("Add a key")}
            </button>
          )}
        </CRow>
        <CRow label={t("Test")} note={t("Asks the server again whether each engine is ready.")}>
          <button type="button" onClick={() => void check()} disabled={test.busy} className="flex items-center gap-2 rounded-lg border border-select px-3 py-1.5 text-[13px] hover:bg-raise disabled:opacity-60">
            <RefreshCw size={13} className={test.busy ? "animate-spin" : ""} /> {test.busy ? t("Checking…") : t("Test now")}
          </button>
          {test.said && (
            <p role="status" className="text-[13px] leading-[18px] text-mute">
              {test.said}
            </p>
          )}
          <a href="#/proof" className={`${link} text-[13px] leading-[18px]`}>
            {t("Hear a real answer from each engine: Proof →")}
          </a>
        </CRow>
      </CCard>
      <ModelServices />
    </div>
  );
}

const State = ({ ok, text }: { ok: boolean; text: string }) => (
  <span className="flex items-start gap-2 text-[13.5px] leading-[18px]">
    <span className={`mt-[6px] size-[7px] shrink-0 rounded-full ${ok ? "bg-[#4cae6a]" : "bg-[#d98a1c]"}`} />
    <span className="min-w-0 break-words">{text}</span>
  </span>
);

// one engine: what it is, how it is now, and its model for every chat that chose none
function EngineRow({ e, state, own, model, dot, onModel }: { e: EngineView; state: { ok: boolean; said: string }; own: boolean; model: string; dot: boolean; onModel: (m: string) => void }) {
  const isOn = e.kind === "builtin" ? e.on !== false : Boolean(e.on);
  const models = useModelsOf(e.id);
  const [busy, setBusy] = useState(false);
  const [why, setWhy] = useState<string | null>(null);
  const flip = async () => {
    setBusy(true);
    setWhy(null);
    await switchEngine(e.id, !isOn).catch((x: Error) => setWhy(x.message));
    setBusy(false);
  };
  return (
    <CRow label={e.label} note={engineNote(e)} dot={dot}>
      <div className="flex w-full items-start gap-3">
        <div className="min-w-0 grow">
          <State ok={state.ok} text={!isOn ? t("Off") : state.ok ? (state.said === t("ready") ? t("Ready") : t("Ready · @status", { "@status": state.said })) : state.said} />
        </div>
        <Switch on={isOn} busy={busy} disabled={isOn && Boolean(e.default)} label={isOn && e.default ? t("The default engine: pick another one first") : isOn ? t("Turn @engine off", { "@engine": e.label }) : t("Turn @engine on", { "@engine": e.label })} onClick={() => void flip()} />
      </div>
      {why && <p role="alert" className="text-[12.5px] leading-4 text-[#c2410c]">{why}</p>}
      {own && isOn && (
        <SelectBox aria-label={t("Model of @engine", { "@engine": e.label })} className={`${cBox(dot)} pl-3`} value={model} onChange={(x) => onModel(x.target.value)}>
          <option value="">{t("Default model")}</option>
          {(models ?? []).map((m) => (
            <option key={m.value} value={m.value}>
              {m.displayName === m.value ? m.value : `${m.displayName} · ${m.value}`}
            </option>
          ))}
          {model && !models?.some((m) => m.value === model) && <option value={model}>{model}</option>}
        </SelectBox>
      )}
      {own && isOn && models?.length === 0 && <p className="text-[12.5px] leading-4 text-faint">{t("It lists no models.")}</p>}
    </CRow>
  );
}

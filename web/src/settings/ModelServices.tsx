// Settings > Engines > Model services: where models besides GLM are asked. Another maker's (Anthropic, OpenAI), or a server
// of one's own. A row says where it is; its key is a file on the computer that runs purrclaws, named by the address it
// belongs to, so this page never sees one: it shows where the file goes. Everything counts at once, nothing waits for Save.
import { Check, ChevronRight, Copy, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useCallback, useEffect, useId, useState } from "react";
import { loadEngines } from "../lib/engines";
import { t } from "../lib/i18n";
import { askServices, idFor, MAKERS, type Offer, putService, type Row, type Service, size, TAKEN, type Wire } from "../lib/modelServices";
import { copyText } from "../lib/util";
import { Checkbox } from "./Checkbox";
import { CCard, CRow, cBox, SelectBox } from "./parts";
import { Switch } from "./Plugins";

const button = "hit flex items-center gap-1.5 rounded-lg border border-select px-3 py-1.5 text-[13px] hover:bg-raise disabled:opacity-60";

export function ModelServices() {
  const [all, setAll] = useState<Service[] | null>(null);
  const [why, setWhy] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adds, setAdds] = useState(false);
  const load = useCallback((again = false) => askServices<Service[]>(again ? "?again=1" : "").then((v) => (setAll(v), setWhy(null)), (e: Error) => setWhy(e.message)), []);
  useEffect(() => void load(), [load]);
  const run = async (what: () => Promise<unknown>, again = false): Promise<boolean> => {
    setBusy(true);
    let ok = true;
    await what().catch((e: Error) => ((ok = false), setWhy(e.message)));
    if (ok) await load(again);
    // the pickers of models ask again
    void loadEngines(true);
    setBusy(false);
    return ok;
  };
  if (!all) return why ? <p className="text-[13px] text-soft">{why}</p> : null;
  return (
    <CCard>
      <CRow label={t("Model services")} note={t("Where models besides GLM are asked: another maker's, or a server of your own. thClaws can answer on them.")}>
        {!all.length && !adds && <p className="text-[13px] leading-[18px] text-mute">{t("None yet: every chat answers on GLM.")}</p>}
        <div className="flex flex-wrap items-center gap-2">
          {!adds && (
            <button type="button" className={button} onClick={() => setAdds(true)}>
              <Plus size={13} /> {t("Add a service")}
            </button>
          )}
          {all.length > 0 && (
            <button type="button" className={button} disabled={busy} onClick={() => void run(async () => {}, true)}>
              <RefreshCw size={13} className={busy ? "animate-spin" : ""} /> {t("Check again")}
            </button>
          )}
        </div>
        {adds && <Add taken={[...TAKEN, ...all.map((s) => s.id)]} busy={busy} onAdd={(r) => void run(() => putService(r)).then((ok) => ok && setAdds(false))} onCancel={() => (setAdds(false), setWhy(null))} />}
        {why && <p role="alert" className="text-[12.5px] leading-4 text-[#c2410c]">{why}</p>}
      </CRow>
      {all.map((s) => (
        <ServiceRow key={s.id} s={s} busy={busy} onChange={(r) => void run(() => putService(r))} onRemove={() => void run(() => askServices(`/${encodeURIComponent(s.id)}`, { method: "DELETE" }))} />
      ))}
    </CCard>
  );
}

function Add({ taken, busy, onAdd, onCancel }: { taken: string[]; busy: boolean; onAdd: (r: Row) => void; onCancel: () => void }) {
  const makers = MAKERS.filter((m) => !taken.includes(m.id));
  const [which, setWhich] = useState(makers[0]?.id ?? "own");
  const [own, setOwn] = useState({ name: "", baseUrl: "", wire: "chat" as Wire });
  const maker = makers.find((m) => m.id === which);
  const row: Row = maker ?? { ...own, id: idFor(own.name, taken) };
  const whole = Boolean(row.name.trim() && row.baseUrl.trim());
  return (
    <form
      className="flex w-full flex-col items-start gap-2.5"
      onSubmit={(e) => {
        e.preventDefault();
        if (whole && !busy) onAdd(row);
      }}
    >
      <SelectBox aria-label={t("Whose service")} className={`${cBox(false)} pl-3`} value={which} onChange={(e) => setWhich(e.target.value)}>
        {makers.map((m) => (
          <option key={m.id} value={m.id}>
            {m.name}
          </option>
        ))}
        <option value="own">{t("A server of your own")}</option>
      </SelectBox>
      {!maker && (
        <>
          <input aria-label={t("Name")} placeholder={t("Name, e.g. The box upstairs")} className={`${cBox(false)} w-full px-3`} value={own.name} onChange={(e) => setOwn({ ...own, name: e.target.value })} />
          <input aria-label={t("Address")} placeholder="http://10.0.0.2:8000/v1" inputMode="url" autoCapitalize="none" spellCheck={false} className={`${cBox(false, true)} w-full px-3`} value={own.baseUrl} onChange={(e) => setOwn({ ...own, baseUrl: e.target.value })} />
          <SelectBox aria-label={t("How it talks")} className={`${cBox(false)} pl-3`} value={own.wire} onChange={(e) => setOwn({ ...own, wire: e.target.value as Wire })}>
            <option value="chat">{t("Talks like OpenAI (vLLM, llama.cpp, Ollama, most others)")}</option>
            <option value="messages">{t("Talks like Anthropic")}</option>
          </SelectBox>
          <p className="text-[12.5px] leading-4 text-faint">{t("https://, or http:// inside your own network. A server on the computer that runs purrclaws in Docker is http://host.docker.internal:<port>/v1.")}</p>
        </>
      )}
      <span className="flex items-center gap-2">
        <button type="submit" disabled={!whole || busy} className={`${button} font-medium`}>
          {t("Add")}
        </button>
        <button type="button" onClick={onCancel} className="hit px-2 py-1.5 text-[13px] text-soft hover:text-ink">
          {t("Cancel")}
        </button>
      </span>
    </form>
  );
}

const SAYS: Record<Service["state"], string> = {
  ready: t("Ready"),
  "no-list": t("It answers, and has no list of its models: type their names"),
  "no-key": t("Needs its key"),
  refused: t("It does not take the key"),
  away: t("Cannot be reached now"),
};

function ServiceRow({ s, busy, onChange, onRemove }: { s: Service; busy: boolean; onChange: (r: Row) => void; onRemove: () => void }) {
  const [sure, setSure] = useState(false);
  const picked = s.models ?? [];
  const ok = s.state === "ready" || (s.state === "no-list" && picked.length > 0);
  return (
    <CRow label={s.name} note={`${s.baseUrl.replace(/^https?:\/\//, "")} · ${t("its models are called @id/…", { "@id": s.id })}`}>
      <div className="flex w-full items-start gap-3">
        <span className="flex min-w-0 grow items-start gap-2 text-[13.5px] leading-[18px]">
          <span className={`mt-[6px] size-[7px] shrink-0 rounded-full ${ok ? "bg-[#4cae6a]" : "bg-[#d98a1c]"}`} />
          <span className="min-w-0 break-words">
            {SAYS[s.state]}
            {s.state === "ready" && ` · ${picked.length ? t("@n of @all models", { "@n": picked.length, "@all": s.offers.length }) : s.offers.length === 1 ? t("one model") : t("@all models", { "@all": s.offers.length })}`}
          </span>
        </span>
        {sure ? (
          <span className="flex shrink-0 items-center gap-1">
            <button type="button" disabled={busy} onClick={onRemove} className="hit rounded-md px-2 py-1 text-[13px] text-[#c2410c] hover:bg-raise">
              {t("Remove")}
            </button>
            <button type="button" onClick={() => setSure(false)} className="hit rounded-md px-2 py-1 text-[13px] text-soft hover:bg-raise">
              {t("Keep")}
            </button>
          </span>
        ) : (
          <button type="button" aria-label={t("Remove @name", { "@name": s.name })} title={t("Remove @name", { "@name": s.name })} onClick={() => setSure(true)} className="hit grid size-7 shrink-0 place-items-center rounded-md text-faint hover:bg-raise hover:text-ink">
            <Trash2 size={14} />
          </button>
        )}
      </div>
      {(s.state === "no-key" || s.state === "refused") && <KeyHow s={s} />}
      {(ok || s.state === "no-list") && <Models s={s} busy={busy} onPick={(models) => onChange({ ...s, models })} />}
      <span className="flex w-full items-center gap-3 pt-1">
        <span className="min-w-0 grow text-[13px] leading-[18px] text-mute">{t("Invited people may use it too")}</span>
        <Switch on={Boolean(s.shared)} busy={busy} label={t("Invited people may use @name too", { "@name": s.name })} onClick={() => onChange({ ...s, shared: !s.shared })} />
      </span>
    </CRow>
  );
}

// where the key goes: a file on the computer that runs purrclaws. The commands are the server's own words, to be copied
function KeyHow({ s }: { s: Service }) {
  const [done, setDone] = useState(false);
  const copy = () => void copyText(s.keyHow).then((ok) => ok && (setDone(true), setTimeout(() => setDone(false), 1500)));
  return (
    <div className="flex w-full flex-col gap-1.5">
      <p className="text-[13px] leading-[18px] text-mute">{t("Put the key in its file, in a terminal on the computer that runs purrclaws, in its folder. It goes to this address only, and is never shown here.")}</p>
      <div className="relative w-full rounded-[10px] border border-select bg-field">
        <pre className="py-2.5 pr-11 pl-3 font-mono text-[12.5px] leading-[18px] [overflow-wrap:anywhere] whitespace-pre-wrap">{s.keyHow}</pre>
        <button type="button" aria-label={t("Copy the commands")} title={t("Copy the commands")} onClick={copy} className="hit absolute top-1.5 right-1.5 grid size-7 place-items-center rounded-md bg-field text-soft hover:bg-raise hover:text-ink">
          {done ? <Check size={14} /> : <Copy size={14} />}
        </button>
      </div>
    </div>
  );
}

// which of its models are offered in the pickers: none ticked means all
function Models({ s, busy, onPick }: { s: Service; busy: boolean; onPick: (m: string[]) => void }) {
  const [open, setOpen] = useState(s.state === "no-list");
  const [find, setFind] = useState("");
  const [name, setName] = useState("");
  const list = useId();
  const picked = s.models ?? [];
  const all: Offer[] = [...s.offers, ...picked.filter((m) => !s.offers.some((o) => o.id === m)).map((id) => ({ id }))];
  const shown = all.filter((o) => o.id.toLowerCase().includes(find.trim().toLowerCase()));
  const add = () => {
    if (name.trim() && !picked.includes(name.trim())) onPick([...picked, name.trim()]);
    setName("");
  };
  return (
    <div className="flex w-full flex-col gap-2">
      <button type="button" aria-expanded={open} aria-controls={list} onClick={() => setOpen(!open)} className="hit flex items-center gap-1 self-start text-[13px] leading-[18px] text-soft hover:text-ink">
        <ChevronRight size={14} className={`shrink-0 transition-transform ${open ? "rotate-90" : ""}`} />
        {open ? t("Close the list") : t("Choose which models are offered")}
      </button>
      {open && (
        <div id={list} className="flex w-full flex-col gap-2">
          {all.length > 12 && <input aria-label={t("Find a model")} placeholder={t("Find a model")} className={`${cBox(false)} w-full px-3`} value={find} onChange={(e) => setFind(e.target.value)} />}
          {shown.length > 0 && (
            <ul className="flex max-h-64 w-full flex-col overflow-y-auto rounded-[10px] border border-select">
              {shown.map((o) => (
                <li key={o.id} className="border-b border-line last:border-b-0">
                  <Checkbox className="min-h-10 !items-center px-3 py-2 hover:bg-raise" disabled={busy} checked={picked.includes(o.id)} onChange={(e) => onPick(e.target.checked ? [...picked, o.id] : picked.filter((m) => m !== o.id))}>
                    <span className="min-w-0 grow truncate text-[13px] leading-[18px]" title={o.id}>
                      {o.name ?? o.id}
                    </span>
                    {o.context && <span className="shrink-0 text-[12px] text-faint tabular">{size(o.context)}</span>}
                  </Checkbox>
                </li>
              ))}
            </ul>
          )}
          <form
            className="flex w-full items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              add();
            }}
          >
            <input aria-label={t("The name of a model")} placeholder={t("Another one, by its name")} autoCapitalize="none" spellCheck={false} className={`${cBox(false, true)} min-w-0 flex-1 px-3`} value={name} onChange={(e) => setName(e.target.value)} />
            <button type="submit" disabled={busy || !name.trim()} className={button}>
              {t("Add")}
            </button>
          </form>
          <p className="text-[12.5px] leading-4 text-faint">{picked.length ? t("Only the ticked ones are offered.") : t("None is ticked: all of them are offered.")}</p>
        </div>
      )}
    </div>
  );
}

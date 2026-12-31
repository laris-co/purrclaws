// The Team page in the newer looks (Purple, the Claude look): the page itself and where its charter lives.
import { place } from "../lib/place";
import { said as inWords } from "../lib/errors";
import { useEffect, useRef, useState } from "react";
import { ArrowUpRight, ChevronRight, Moon, Plus, Power, RotateCw, Sun, Users } from "lucide-react";
import { useGithub } from "../components/github";
import { importWorkspace, type Workspace } from "../lib/api";
import { engineLabel, useEngines } from "../lib/engines";
import { go } from "../lib/lib";
import { shortPath } from "../lib/util";
import { LOOK } from "../lib/look";
import { type Act, type ChatTo, hasSleep, HOW, type Live, MANUAL, NO_SESSION, opens, type Prefill } from "./shared";
import { SiteMemberCard } from "./SiteMemberCard";
import { AuditView } from "./Audit";
import { AlsoHere, MemberForm } from "./Members";
import { CharterView, CheckLines, useCharterErrors } from "./Charter";
import { useHerdrCommands } from "./Herdr";
import { t } from "../lib/i18n";

export type SiteTeamProps = {
  ws: Workspace;
  wsId: string;
  live: Record<string, Live>;
  busy: string | null;
  note: string | null;
  act: Act;
  chat: ChatTo;
  load: () => Promise<void>;
  prefill: Prefill | null;
  setPrefill: (p: Prefill | null) => void;
  onAdded: (note: string) => void;
};


// The Team page in the newer looks. Every control of the Classic page is here: the ones the designs leave out sit in
// quiet places (refresh and "Back to own spaces" by the herdr command, the charter files and the audit log in the
// Claude look behind the "Team file" and "Recent actions" links).
export function SiteTeam({ ws, wsId, live, busy, note, act, chat, load, prefill, setPrefill, onAdded }: SiteTeamProps) {
  const rows = ws.bots;
  const awake = rows.filter((b) => live[b.id]?.awake).length;
  const charter = ws.source.type === "charter";
  const manual = ws.source.type === "manual";
  const [adding, setAdding] = useState(false);
  const [showFile, setShowFile] = useState(false);
  const [showAudit, setShowAudit] = useState(false);
  const herdr = useHerdrCommands(rows, live);
  const addBox = useRef<HTMLDivElement>(null);
  const fileBox = useRef<HTMLDivElement>(null);
  const auditBox = useRef<HTMLDivElement>(null);
  const toldBox = useRef<HTMLDivElement>(null);
  // a box opened from a link elsewhere on the page comes into view
  const reveal = (el: React.RefObject<HTMLDivElement | null>) => setTimeout(() => el.current?.scrollIntoView({ behavior: "smooth", block: "nearest" }), 50);
  const startAdd = (p: Prefill | null) => {
    setPrefill(p);
    setAdding(true);
    reveal(addBox);
  };
  const stopAdd = () => {
    setAdding(false);
    setPrefill(null);
  };
  const form = adding && charter && <MemberForm key={prefill?.body ?? "new"} wsId={wsId} prefill={prefill} onDone={(n) => (stopAdd(), onAdded(n))} onCancel={stopAdd} />;
  const also = <AlsoHere session={rows.map((b) => b.session).find(Boolean) ?? null} memberDirs={rows.map((b) => b.cwd)} onAdd={startAdd} />;
  const cards = rows.map((b) => <SiteMemberCard key={b.id} b={b} l={live[b.id]} busy={busy} act={act} chat={chat} />);
  const said = Object.values(herdr.note)[0];
  const anyLocal = herdr.cmds.some(herdr.local);
  // A team where nobody can live in a herdr pane (thClaws, omp: each wakes for a message) needs none of the pane buttons;
  // what it needs is one room with everybody in it.
  const panes = rows.some((b) => opens(b, live[b.id]));
  const engines = useEngines();
  const byEngine = [...new Set(rows.map((b) => b.engine).filter((e): e is string => Boolean(e)))].map((e) => ({ e, n: rows.filter((b) => b.engine === e).length }));
  const { errors, look } = useCharterErrors(ws);
  // "Commit to charter" and "Read it again" stand below the cards, and what they answer above them: it comes into view
  useEffect(() => {
    if (note || errors.length) reveal(toldBox);
  }, [note, errors]);
  const [wait, setWait] = useState<"room" | "read" | null>(null);
  // the room with exactly these members, made the first time
  const together = async () => {
    setWait("room");
    type Room = { id: string; members: string[] };
    const ask = async <T,>(path: string, init?: RequestInit): Promise<T> => {
      const r = await fetch(path, init);
      const d = (await r.json().catch(() => ({}))) as T & { error?: string };
      if (!r.ok) throw new Error(inWords(d.error ?? `HTTP ${r.status}`));
      return d;
    };
    try {
      const all = rows.map((b) => b.id);
      const rooms = await ask<Room[]>(`/api/rooms?workspace=${encodeURIComponent(wsId)}`);
      const had = rooms.find((r) => r.members.length === all.length && all.every((id) => r.members.includes(id)));
      const r = had ?? (await ask<Room>("/api/rooms", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ workspace: wsId, members: all, name: ws.name }) }));
      go(`/rooms/${r.id}`);
    } catch (e) {
      onAdded((e as Error).message);
    } finally {
      setWait(null);
    }
  };
  // the charter as it is on disk now, without a restart: the same import a start does (charter-start.ts)
  const readAgain = async () => {
    setWait("read");
    try {
      const w = await importWorkspace({ type: "charter", path: ws.source.path, team: ws.teams.length === 1 ? ws.teams[0].name : undefined, workspace: ws.id, save: true });
      onAdded(w.changes?.length ? w.changes.join(" · ") : t("Read again: nothing changed."));
    } catch (e) {
      // a mistake in the file has its own box; anything else is said here
      onAdded((await look()).length ? "" : (e as Error).message);
    } finally {
      setWait(null);
    }
  };
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto flex w-full max-w-[924px] flex-col sp-gap-22 px-8 pt-9 pb-16">
        <div className="flex flex-wrap items-end gap-3">
          <div className="flex min-w-0 flex-[1_1_340px] flex-col gap-1.5">
            <p className="text-[12px] leading-4 font-medium tracking-[0.06em] text-faint uppercase">{t("Team charter")}</p>
            <h2 className="page-title truncate text-[34px] leading-10">{ws.name}</h2>
            {ws.teams.length === 1 && ws.teams[0].brief && <p className="max-w-[560px] text-[14px] leading-5 text-mute">{ws.teams[0].brief}</p>}
            <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[14px] leading-[18px] text-soft tabular">
              <span className="shrink-0">
                {rows.length === 1 ? t("@n member", { "@n": rows.length }) : t("@n members", { "@n": rows.length })}
                {(panes || byEngine.length > 0) && " ·"}
              </span>
              {panes && (
                <>
                  <span className="size-[7px] shrink-0 rounded-full bg-[#2f8a4c] dark:bg-[#5fc48a]" />
                  <span className="shrink-0">
                    {t("@n awake", { "@n": awake })} · {t("@n asleep", { "@n": rows.length - awake })}
                    {byEngine.length > 0 && " ·"}
                  </span>
                </>
              )}
              {byEngine.length > 0 && <span className="shrink-0">{byEngine.map(({ e, n }) => t("@n on @engine", { "@n": n, "@engine": engineLabel(engines, e) })).join(" · ")}</span>}
              <CharterSource ws={ws} />
            </div>
          </div>
          <button type="button" onClick={() => void load()} title={t("Refresh")} aria-label={t("Refresh")} className="grid size-9 shrink-0 place-items-center rounded-[9px] border border-select text-ink/90 hover:bg-raise">
            <RotateCw size={15} />
          </button>
          {!panes && rows.length > 0 && (
            <button type="button" disabled={wait === "room"} onClick={() => void together()} title={t("One room with the whole team: everyone answers in turn, or only the ones you @mention")} className="flex h-9 shrink-0 items-center sp-gap-7 rounded-[9px] bg-ginger-fill px-3.5 text-[14px] leading-[18px] font-medium text-ginger-ink hover:bg-ginger-hover disabled:opacity-50">
              <Users size={14} /> {wait === "room" ? t("Opening…") : t("Room with everyone")}
            </button>
          )}
          {panes && (
            <>
              <button type="button" disabled={!!busy} onClick={() => void act("sleep-all", "sleep-all")} className="flex h-9 shrink-0 items-center sp-gap-7 rounded-[9px] border border-select sp-px-13 text-[14px] leading-[18px] hover:bg-raise disabled:opacity-50">
                <Moon size={14} className="text-ink/90" /> {busy === "sleep-all" ? t("Closing…") : t("Sleep all")}
              </button>
              <button type="button" disabled={!!busy} onClick={() => void act("room-in", "room-in")} title={t("Show the awake members side by side in one herdr space (herdr-room); nothing restarts")} className="flex h-9 shrink-0 items-center rounded-[9px] border border-select sp-px-13 text-[14px] leading-[18px] hover:bg-raise disabled:opacity-50">
                {busy === "room-in" ? t("Opening…") : t("Open as room")}
              </button>
              {hasSleep(ws.bots) && (
                <button type="button" disabled={!!busy} onClick={() => void act("start", "start")} title={t("Wake the long-run members (the team file's sleep: longrun); ad hoc and short ones wake per message")} className="flex h-9 shrink-0 items-center sp-gap-7 rounded-[9px] border border-select sp-px-13 text-[14px] leading-[18px] hover:bg-raise disabled:opacity-50">
                  <Power size={14} className="text-ink/90" /> {busy === "start" ? t("Starting…") : t("Start team")}
                </button>
              )}
              <button type="button" disabled={!!busy} onClick={() => void act("wake-all", "wake-all")} className="flex h-9 shrink-0 items-center sp-gap-7 rounded-[9px] bg-ginger-fill px-3.5 text-[14px] leading-[18px] font-medium text-ginger-ink hover:bg-ginger-hover disabled:opacity-50">
                <Sun size={14} /> {busy === "wake-all" ? t("Waking…") : t("Wake all")}
              </button>
            </>
          )}
        </div>
        {panes && (
          <div className="flex flex-wrap items-center gap-2.5">
            {herdr.cmds.length ? (
              <>
                {herdr.cmds.map((c) => (
                  <span key={c} className="flex h-8 items-center gap-2.5 rounded-lg bg-raise pr-1.5 pl-3 text-ink/90">
                    {herdr.local(c) ? (
                      <button type="button" onClick={() => herdr.open(c)} title={t("Open this team's herdr session in a WezTerm window on this computer")} className="flex items-center gap-2.5 font-mono text-[12px] leading-4 hover:text-ink">
                        <ArrowUpRight size={12} className="shrink-0 text-soft" /> {c}
                      </button>
                    ) : (
                      <span className="font-mono text-[12px] leading-4">$ {c}</span>
                    )}
                    <button type="button" onClick={() => herdr.copy(c)} title={t("Copy the command to paste in a terminal yourself")} className="flex h-[22px] items-center border-l border-select px-2 text-[12px] leading-4 text-mute hover:text-ink">
                      {herdr.copied === c ? t("copied ✓") : t("copy")}
                    </button>
                  </span>
                ))}
                <span className="text-[13px] leading-4 text-faint">{said ?? (anyLocal ? t("opens the team's herdr session in a terminal window") : place.container ? t("paste it in a terminal inside the container to open the team's herdr session") : t("paste it in a terminal to open the team's herdr session"))}</span>
              </>
            ) : (
              <span className="text-[13px] leading-4 text-faint">{NO_SESSION}</span>
            )}
            <button type="button" disabled={!!busy} onClick={() => void act("room-out", "room-out")} title={t("Each back to a space of its own")} className="ml-auto text-[13px] leading-4 text-mute hover:text-ink disabled:opacity-50">
              {busy === "room-out" ? "…" : t("Back to own spaces")}
            </button>
          </div>
        )}
        {Boolean(note || errors.length) && (
          <div ref={toldBox} className="flex scroll-mt-4 flex-col gap-3">
            <CheckLines lines={errors} />
            {note && <p className="rounded-xl border border-line bg-card px-4 py-3 text-[13.5px] leading-5 [overflow-wrap:anywhere] text-soft">{note}</p>}
          </div>
        )}
        <div className="grid grid-cols-[repeat(auto-fill,minmax(250px,1fr))] gap-3">
          {cards}
          {charter && (
            <button type="button" onClick={() => startAdd(null)} className="flex min-h-[150px] flex-col items-center justify-center gap-2.5 rounded-[14px] border border-dashed border-select sp-px-22 py-5 text-center hover:bg-raise/40">
              <span className="grid size-9 place-items-center rounded-full bg-code text-ink/90">
                <Plus size={16} />
              </span>
              <span className="text-[14px] leading-[18px] font-medium">{t("Add a member")}</span>
              <span className="text-[12.5px] leading-[18px] text-faint">{t("Written as a commit on a new branch of the charter. Nothing is pushed.")}</span>
            </button>
          )}
        </div>
        {form && (
          <div ref={addBox} className="scroll-mt-6">
            {form}
          </div>
        )}
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2 pt-0.5">
          <p className="min-w-[240px] flex-1 text-[13px] leading-[19px] text-faint" title={panes ? HOW : undefined}>
            {!panes ? t("Each member wakes for a message, answers on its engine and sleeps again. Its folder and its chats stay.") : t("Chat works awake or asleep. Open keeps a member running in herdr for long work; Close puts it back to sleep.")}
          </p>
          {charter && (
            <button type="button" disabled={wait === "read"} onClick={() => void readAgain()} title={t("Bring in what changed in the team file; what somebody changed here in the app stays")} className="flex shrink-0 items-center gap-1.5 text-[13px] leading-4 text-soft hover:text-ink disabled:opacity-50">
              <RotateCw size={12} className="text-mute" /> {wait === "read" ? t("Reading…") : t("Read it again")}
            </button>
          )}
          {!manual && (
            <button type="button" aria-expanded={showFile} onClick={() => (setShowFile(!showFile), !showFile && reveal(fileBox))} title={t("The team file (YAML) this page reads")} className="flex shrink-0 items-center gap-1.5 text-[13px] leading-4 text-soft hover:text-ink">
              {t("Team file")} <ChevronRight size={12} className={`text-mute transition-transform ${showFile ? "rotate-90" : ""}`} />
            </button>
          )}
          <button type="button" aria-expanded={showAudit} onClick={() => (setShowAudit(!showAudit), !showAudit && reveal(auditBox))} title={t("Who did what, newest first (audit log)")} className="flex shrink-0 items-center gap-1.5 text-[13px] leading-4 text-soft hover:text-ink">
            {t("Recent actions")} <ChevronRight size={12} className={`text-mute transition-transform ${showAudit ? "rotate-90" : ""}`} />
          </button>
        </div>
        {showFile && (
          <div ref={fileBox} className="scroll-mt-6">
            <CharterView ws={ws} wsId={wsId} />
          </div>
        )}
        {showAudit && (
          <div ref={auditBox} className="scroll-mt-6">
            <AuditView bots={rows} />
          </div>
        )}
        {also}
      </div>
    </div>
  );
}

// where the charter lives and whether it is on GitHub: Purple a line under the heading (path, then the repo with
// GitHub's mark), the Claude look one quiet mono line beside the counts
export function CharterSource({ ws }: { ws: Workspace }) {
  const P = LOOK === "purple";
  const charter = ws.source.type === "charter";
  const url = useGithub(charter ? ws.source.path : undefined);
  if (ws.source.type === "manual")
    return P ? (
      <p className="pt-0.5 text-[12.5px] leading-4 text-soft">{MANUAL}</p>
    ) : (
      <span className="min-w-0 truncate pl-2 font-mono text-[12px] leading-4 text-faint" title={MANUAL}>
        {t("made by hand · no charter repo")}
      </span>
    );
  const missing = t("This folder is not a git repository with a GitHub remote, so it exists only on this computer");
  return (
    <span className="flex min-w-0 items-center pl-2 font-mono text-[12px] leading-4 text-faint">
      <span className="min-w-0 truncate" title={ws.source.path}>
        {shortPath(ws.source.path)}
      </span>
      {charter &&
        url !== undefined &&
        (url ? (
          <a href={url} target="_blank" rel="noopener" title={url} className="shrink-0 whitespace-pre hover:text-ink hover:underline">
            {` · ${t("on GitHub")}`}
          </a>
        ) : (
          <span title={missing} className="shrink-0 whitespace-pre">
            {` · ${t("local only")}`}
          </span>
        ))}
    </span>
  );
}

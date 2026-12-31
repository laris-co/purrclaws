// The status line under the composer: what really runs this session now.
import { useEffect, useRef, useState } from "react";
import { useLive } from "../lib/data";
import type { BusEventType } from "../lib/bus";
import { ChevronUp, CircleCheck, ShieldOff, TriangleAlert } from "lucide-react";
import { getHealth } from "../lib/api";
import { goesTo } from "../lib/engines";
import { t } from "../lib/i18n";
import { DOT, TONE } from "../lib/lib";
import { type HealthRow, healthRows, turnFailed, whyOf } from "./healthWords";
import { setWhy } from "./WhyLine";
import { modelName, paneFacts, paneTone } from "./statusFacts";

// What really runs this session now, like an engine's own status line (Nat 2026-11-29: "can you show current like
// this"): when a herdr pane holds the session, that pane's bottom lines (its model, context, account) — the composer's
// pickers do not apply there, the message is typed into the pane; otherwise the last turn's proof (engine → where, model).
type SessionStatusData =
  | { kind: "pane"; hsession: string; pane: string; status: string; lines: string[] }
  | { kind: "turn"; engine: string | null; dest: string | null; model: string | null; creds: string[]; ctx?: number | null };
const EVENTS: BusEventType[] = ["sessions.changed", "agents.changed", "turn.ended"];

export function SessionStatus({ id }: { id: string }) {
  const [st, setSt] = useState<SessionStatusData | null>(null);
  const [health, setHealth] = useState<HealthRow[]>([]);
  const [open, setOpen] = useState(false);
  const [failed, setFailed] = useState(false);
  const [seen, setSeen] = useState(0);
  const shown = useRef(id);
  shown.current = id;
  // again when this session's transcript is written, a pane moves or a turn ends (bus), on focus and a slow safety poll
  useLive(
    EVENTS,
    () => {
      const want = id;
      const json = (path: string) => fetch(`/api/sessions/${want}/${path}`).then((r) => (r.ok ? r.json() : null));
      void json("status")
        .then(async (d) => {
          if (shown.current !== want) return;
          setSt(d);
          // a pane at work has not failed yet
          const end = d?.kind === "pane" && d.status === "working" ? null : await json("tail?last=1");
          if (shown.current !== want) return;
          setFailed(turnFailed(end));
          setSeen((n) => n + 1);
        })
        .catch(() => {});
    },
    { key: id, match: (e) => ("ids" in e && e.ids.includes(id)) || ("id" in e && e.id === id) },
  );
  // why it may not answer: its plan, its key, a question in its pane (#62). Asked only while somebody looks, or when the
  // last turn failed
  const asks = open || failed;
  useEffect(() => {
    if (!asks) return setHealth([]);
    const want = id;
    void getHealth(want)
      .then((h) => shown.current === want && setHealth(healthRows(h)))
      .catch(() => shown.current === want && setHealth([]));
  }, [id, asks, seen]);
  // the line under the error in the transcript (WhyLine)
  const why = failed ? whyOf(health) : undefined;
  useEffect(() => {
    setWhy(why ? { name: why.name, level: why.level, open: () => setOpen(true) } : null);
    return () => setWhy(null);
  }, [why?.name, why?.level]);
  // another session: never the last one's words over this one
  useEffect(() => {
    setSt(null);
    setHealth([]);
    setFailed(false);
    setOpen(false);
  }, [id]);
  if (!st) return null;
  return <ClassicStatus st={st} id={id} health={health} open={open} setOpen={setOpen} />;
}

// "thClaws · engine plugin (ACP)" is how the Bun server logs it: people call it thClaws
const shortEngine = (e: string | null) => e?.split(" · ")[0] || null;
const WORD = { need: t("needs you"), work: t("working"), idle: t("live, idle") } as const;
const sep = <span className="shrink-0 text-line" aria-hidden>·</span>;

// Every look (2026-12-07, Nat: "bring status line in"): the status line as one row of facts under the composer: the pane's
// state, the pane, the model, how full the context is, the plan's usage, the branch, a permission mode worth seeing.
// Before, the pane's six raw lines sat in a grey box under every session. Details opens them as they are.
function ClassicStatus({ st, id, health, open, setOpen }: { st: SessionStatusData; id: string; health: HealthRow[]; open: boolean; setOpen: (v: boolean) => void }) {
  // the card stands over the message box: Esc or a click beside it puts it away
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    addEventListener("mousedown", away);
    addEventListener("keydown", esc);
    return () => (removeEventListener("mousedown", away), removeEventListener("keydown", esc));
  }, [open]);
  // (a pane that asks says "needs you" itself, below: what else is wrong still shows)
  const worst = health.find((r) => r.level !== "ok" && r.key !== "menu");
  const known = st.kind === "pane" || Boolean(st.engine || st.model);
  if (!known && !worst) return null;
  const f = st.kind === "pane" ? paneFacts(st.lines) : {};
  const model = st.kind === "pane" ? f.model : modelName(st.model);
  const ctx = st.kind === "pane" ? f.ctxPct : undefined;
  const tone = st.kind === "pane" ? paneTone(st.status) : null;
  // the server names the credential a turn carried, never its value; none named: say nothing about a key
  const creds = st.kind === "turn" ? (st.creds.some((c) => /^(ZAI_API_KEY|glm_key)$/.test(c)) ? t("GLM key") : st.creds.length ? t("API key") : null) : null;
  const engine = st.kind === "turn" ? shortEngine(st.engine) : null;
  const dest = st.kind === "turn" ? goesTo(st.dest) : null;
  const raw =
    st.kind === "pane"
      ? st.lines.map((l) => l.replace(/\\~/g, "~"))
      : [`📡 ${id.slice(0, 8)} • ${st.model ?? "?"} • ${st.engine ?? "?"}${dest ? ` → ${st.dest}` : ""}${creds ? ` · 🔐 ${creds}` : ""}${st.ctx ? ` · ${t("ctx")} ${Math.round(st.ctx / 1000)}k` : ""}`];
  return (
    <div ref={box} className="relative mx-auto mt-2 flex max-w-[760px] justify-center">
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        title={st.kind === "pane" ? t("herdr @session @pane: the pane's status line. Click for every line.", { "@session": st.hsession, "@pane": st.pane }) : t("The last turn of this session, as purrclaws ran it. Click for the whole line.")}
        className="flex min-w-0 max-w-full items-center gap-2 overflow-hidden rounded-full px-2.5 py-1 text-[12px] leading-4 whitespace-nowrap text-soft hover:bg-side"
      >
        {worst && (
          <>
            <span className={`flex shrink-0 items-center gap-1.5 font-semibold ${worst.level === "bad" ? "text-danger" : TONE.need}`}>
              <TriangleAlert size={13} aria-hidden />
              {worst.name}
            </span>
            {sep}
          </>
        )}
        {tone && (
          <span className={`flex shrink-0 items-center gap-1.5 font-medium ${TONE[tone]}`}>
            <span className={`size-1.5 rounded-full ${DOT[tone]}`} />
            {WORD[tone]}
          </span>
        )}
        {st.kind === "pane" && (
          <>
            {sep}
            <span className="shrink-0 @max-2xl:hidden">
              {t("herdr @session ›", { "@session": st.hsession ?? "" })} <span className="font-mono text-[11.5px]">{st.pane}</span>
            </span>
            <span className="@max-2xl:hidden">{sep}</span>
          </>
        )}
        {model && model !== engine && (
          <span className="shrink-0 font-medium text-ink">
            {model}
            {f.effort && <span className="font-normal text-faint"> · {f.effort}</span>}
          </span>
        )}
        {st.kind === "turn" && (
          <>
            {model && model !== engine && sep}
            <span className="min-w-0 truncate">
              {engine ?? "?"}
              {dest && ` → ${dest}`}
            </span>
            {creds && (
              <>
                <span className="@max-xl:hidden">{sep}</span>
                <span className="shrink-0 @max-xl:hidden">{creds}</span>
              </>
            )}
            {st.ctx ? (
              <>
                {sep}
                <span className="shrink-0 tabular">{t("ctx")} {Math.round(st.ctx / 1000)}k</span>
              </>
            ) : null}
          </>
        )}
        {ctx !== undefined && (
          <>
            {sep}
            <span className="flex shrink-0 items-center gap-1.5 tabular" title={f.ctxText ? t("context @ctx", { "@ctx": f.ctxText }) : undefined}>
              {t("ctx")}
              <span className="relative h-1.5 w-9 overflow-hidden rounded-full bg-raise">
                <span className={`absolute inset-y-0 left-0 rounded-full ${ctx >= 80 ? "bg-[#b7791f] dark:bg-[#e0a43a]" : "bg-soft"}`} style={{ width: `${ctx}%` }} />
              </span>
              <span className={ctx >= 80 ? TONE.need : ""}>{ctx}%</span>
            </span>
          </>
        )}
        {f.limitPct !== undefined && (
          <span className="flex shrink-0 items-center gap-2 tabular @max-xl:hidden" title={t("the plan's usage, and the time until it resets")}>
            {sep}
            {t("limit")} {f.limitPct}%{f.limitReset && <span className="text-faint">· {f.limitReset}</span>}
          </span>
        )}
        {f.branch && (
          <span className="flex min-w-0 items-center gap-2 @max-xl:hidden">
            {sep}
            <span className="truncate font-mono text-[11.5px]">{f.branch}</span>
          </span>
        )}
        {f.mode && (
          <span className={`flex shrink-0 items-center gap-1 @max-lg:hidden ${f.mode === "bypass permissions" ? TONE.need : ""}`} title={t("@mode on: set in the pane (shift+tab there)", { "@mode": f.mode })}>
            {sep}
            {f.mode === "bypass permissions" && <ShieldOff size={12} />}
            {f.mode === "bypass permissions" ? t("bypass") : f.mode}
          </span>
        )}
        <ChevronUp size={13} className={`shrink-0 text-faint transition-transform ${open ? "" : "rotate-180"}`} aria-hidden />
      </button>
      {open && (
        <div className="absolute bottom-full left-0 z-20 mb-2 max-h-[60vh] w-full overflow-y-auto rounded-xl border border-line bg-bg text-soft shadow-[0_10px_30px_-12px_rgb(0_0_0/0.3)]">
          {health.length > 0 && <HealthList rows={health} />}
          {known && (
            <div className="overflow-x-auto px-3 py-2 font-mono text-[11.5px] leading-[1.55]">
              {raw.map((l, i) => (
                <div key={i} className="whitespace-pre">
                  {l}
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

// "Why does this session not answer?": what is wrong first, each with what to do; what is fine in one quiet line each
function HealthList({ rows }: { rows: HealthRow[] }) {
  const wrong = rows.filter((r) => r.level !== "ok");
  return (
    <section aria-label={t("Why does it not answer?")} className="flex flex-col gap-2 border-b border-line px-3.5 py-3 text-[13px] leading-[18px]">
      <h3 className="text-[13px] font-semibold text-ink">{wrong.length ? t("Why does it not answer?") : t("Nothing stands in its way")}</h3>
      {rows.map((r) => (
        <div key={r.key} className="flex items-start gap-2" title={r.proof}>
          {r.level === "ok" ? (
            <CircleCheck size={14} className="mt-0.5 shrink-0 text-[#198154] dark:text-[#4cc184]" aria-label={t("fine")} />
          ) : (
            <TriangleAlert size={14} className={`mt-0.5 shrink-0 ${r.level === "bad" ? "text-danger" : TONE.need}`} aria-label={t("not fine")} />
          )}
          <p className="min-w-0 [overflow-wrap:anywhere]">
            <span className={r.level === "ok" ? "" : "font-semibold text-ink"}>{r.name}</span>
            <span className={r.level === "ok" ? "text-faint" : ""}> · {r.say}</span>
            {r.todo && <span className="block text-ink">{r.todo}</span>}
            {/* the line it was decided on: a phone has no pointer to hold over the row */}
            {r.level !== "ok" && r.proof && <span className="mt-0.5 line-clamp-3 font-mono text-[11px] leading-4 text-faint">{r.proof}</span>}
          </p>
        </div>
      ))}
    </section>
  );
}

// Chats (Paper M1 tab, T1 list): yours by default, or every session; the ones that ask you first, then working, then by
// last activity.
import { useMemo, useState } from "react";
import { isMine, openedHere } from "../lib/mine";
import { Search } from "lucide-react";
import type { SessionInfo } from "../lib/api";
import { LookButton } from "../app/ThemeMenu";
import { SessionRow } from "./SessionRow";
import { Segmented } from "./Segmented";
import { byUrgency, TONE, toneOf } from "./tone";
import { t } from "../lib/i18n";

type Filter = "mine" | "all" | "waiting" | "working";

export function MobileChats({ sessions, loose, working, waiting, onSearch }: { sessions: SessionInfo[] | null; loose: SessionInfo[]; working: string[]; waiting: string[]; onSearch: () => void }) {
  // Yours first (lib/mine.ts): the chats a human started or spoke in, or opened in this browser; All is the whole machine
  const [filter, setFilter] = useState<Filter>("mine");
  const opened = useMemo(openedHere, []);
  const [more, setMore] = useState(false);
  const all = byUrgency(sessions ?? [], working, waiting);
  // in a team: the chats without one, under a line of their own, as in the sidebar's History (#59)
  const others = byUrgency(loose, working, waiting);
  const pick = (f: Filter, from = all) => (f === "all" ? from : f === "mine" ? from.filter((s) => isMine(s, opened)) : from.filter((s) => toneOf(s.sessionId, working, waiting) === f));
  const count = (f: Filter) => pick(f).length + pick(f, others).length;
  const shown = pick(filter);
  const apart = pick(filter, others);
  const cap = more ? shown.length : 60;
  const row = (s: SessionInfo) => {
    const tone = toneOf(s.sessionId, working, waiting);
    return <SessionRow key={s.sessionId} s={s} tone={tone} action={tone !== "idle" ? <span className={`size-2.5 shrink-0 rounded-full ${TONE[tone].dot}`} aria-hidden /> : undefined} />;
  };
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto flex max-w-[640px] flex-col gap-3.5 px-4 pt-[calc(env(safe-area-inset-top)+14px)] pb-6">
        {/* a wide screen has the title, the search and the theme in its bars already */}
        <header className="flex items-center justify-between sm:hidden">
          <h1 className="text-[30px] leading-9 font-black tracking-[-0.025em] text-ink">{t("Chats")}</h1>
          <div className="flex items-center gap-2">
            <button type="button" aria-label={t("Search")} onClick={onSearch} className="grid size-10 place-items-center rounded-full border border-line bg-card text-ink">
              <Search size={19} />
            </button>
            <LookButton compact />
          </div>
        </header>
        <Segmented
          label={t("Show")}
          value={filter}
          onChange={setFilter}
          options={[
            { id: "mine", label: t("Yours @n", { "@n": count("mine") }) },
            { id: "all", label: t("All @n", { "@n": count("all") }) },
            { id: "waiting", label: t("Needs you @n", { "@n": count("waiting") }) },
            { id: "working", label: t("Working @n", { "@n": count("working") }) },
          ]}
        />
        {sessions === null && <p className="px-1 text-[15px] text-soft">{t("Reading the sessions on this computer…")}</p>}
        {sessions !== null && shown.length + apart.length === 0 && (
          <p className="px-1 text-[15px] text-soft">{filter === "waiting" ? t("Nothing asks you right now.") : filter === "working" ? t("No bot is working right now.") : filter === "mine" ? t("None of yours yet.") : t("No sessions yet.")}</p>
        )}
        {sessions !== null && !count("all") && (
          <a href="#/new" className="self-start rounded-full bg-ink px-4 py-2.5 text-[14px] leading-[18px] font-bold text-bg">
            {t("Start the first chat")}
          </a>
        )}
        <div className="flex flex-col gap-1">{shown.slice(0, cap).map(row)}</div>
        {shown.length > cap && (
          <button type="button" onClick={() => setMore(true)} className="self-center rounded-full bg-raise px-4 py-2 text-[14px] font-semibold text-ink">
            {t("Show @n more", { "@n": shown.length - cap })}
          </button>
        )}
        {apart.length > 0 && (
          <section className="flex flex-col gap-1">
            <h2 className="px-1 pt-1 text-[14px] leading-5 font-semibold text-soft">{t("Without a team")}</h2>
            {apart.slice(0, cap).map(row)}
          </section>
        )}
      </div>
    </div>
  );
}

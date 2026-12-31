// The one line under a failed turn's error: why, and the way to the panel under the composer (#62). The status line knows
// why (SessionStatus.tsx); the transcript stands apart from it, so the words pass through this small store.
import { TriangleAlert } from "lucide-react";
import { type RefObject, useEffect, useRef, useSyncExternalStore } from "react";
import { t } from "../lib/i18n";
import { TONE } from "../lib/lib";

export type Why = { name: string; level: "ok" | "warn" | "bad"; open: () => void } | null;
let now: Why = null;
const subs = new Set<() => void>();
export const setWhy = (w: Why) => {
  now = w;
  for (const s of subs) s();
};
const listen = (s: () => void) => (subs.add(s), () => void subs.delete(s));

export function WhyLine({ pinned }: { pinned: RefObject<boolean> }) {
  const why = useSyncExternalStore(listen, () => now);
  const line = useRef<HTMLButtonElement>(null);
  // it comes a moment after the error: still in view for a reader who is at the end
  useEffect(() => {
    if (pinned.current) line.current?.scrollIntoView({ block: "nearest" });
  }, [why?.name]);
  if (!why) return null;
  return (
    <button ref={line} type="button" onClick={why.open} className="-mt-3 flex w-fit max-w-full items-start gap-2 rounded-md text-left text-[12.5px] text-soft hover:text-ink">
      <TriangleAlert size={14} className={`mt-[3px] shrink-0 ${why.level === "bad" ? "text-danger" : TONE.need}`} aria-hidden />
      <span className="min-w-0 [overflow-wrap:anywhere]">
        {t("Why: @name", { "@name": why.name })} · <span className="underline underline-offset-2">{t("What to do")}</span>
      </span>
    </button>
  );
}

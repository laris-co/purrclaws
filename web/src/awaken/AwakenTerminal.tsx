// The terminal over the awaken scene: the real run, line by line, and which engine runs it.
import { useEffect, useRef, useState } from "react";
import { defaultEngine, engineLabel, useEngines } from "../lib/engines";
import { t } from "../lib/i18n";

// One line of the real run shown in the terminal over the scene.
export type AwakenLine = { kind: "cmd" | "ok" | "err" | "think" | "say" | "sys"; text: string };

// The real work behind the ceremony: the engine in the bot's folder, its tool calls as they happen.
export function AwakenTerminal({ lines, folder, done }: { lines: AwakenLine[]; folder: string; done: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    box.current?.scrollTo({ top: box.current.scrollHeight, behavior: "smooth" });
  }, [lines]);
  // which engine really runs it (Nat 2026-11-29: "this what engine?"): the folder's choice, else Settings, else the server's first
  const [chosen, setChosen] = useState<string | undefined>(undefined);
  const engines = useEngines();
  const engine = engineLabel(engines, defaultEngine(engines, chosen));
  useEffect(() => {
    Promise.all([fetch("/api/prefs").then((r) => r.json()).catch(() => ({})), fetch("/api/config").then((r) => r.json()).catch(() => ({}))]).then(
      ([p, c]: [{ engine?: Record<string, string> }, { engine?: string }]) => {
        setChosen(p.engine?.[folder] || c.engine);
      },
    );
  }, [folder]);
  const color = { cmd: "text-[#ffd76a]", ok: "text-[#9fe39a]", err: "text-[#ff9b8f]", think: "text-white/45 italic", say: "text-white/90", sys: "text-[#a99cff]" } as const;
  return (
    <div className="pointer-events-auto absolute top-6 right-6 w-[min(520px,42vw)] max-sm:hidden animate-[aw-fade_500ms_ease-out_both] overflow-hidden rounded-2xl border border-white/12 bg-[#0b0910]/85 font-mono text-[12px] leading-[1.55] text-white/80 shadow-[0_20px_60px_-20px_rgb(0_0_0/0.8)] [transform:translateZ(0)]">
      <div className="flex items-center gap-2 border-b border-white/10 px-3.5 py-2 text-[11.5px] text-white/55">
        <span className={`size-2 rounded-full ${done ? "bg-[#4cae6a]" : "animate-pulse bg-[#ffcf4a]"}`} />
        <span className="truncate">{t("@engine · awakening in @folder", { "@engine": engine, "@folder": folder })}</span>
        <span className="ml-auto shrink-0">{done ? t("done") : t("live")}</span>
      </div>
      <div ref={box} className="max-h-[38vh] overflow-y-auto px-3.5 py-2.5">
        {lines.map((l, i) => (
          <div key={i} className={`break-words whitespace-pre-wrap ${color[l.kind]}`}>
            {l.kind === "cmd" ? "$ " : l.kind === "ok" ? "  ✓ " : l.kind === "err" ? "  ✗ " : l.kind === "think" ? "  … " : ""}
            {l.text}
          </div>
        ))}
        {!done && <span className="inline-block h-[1em] w-2 translate-y-0.5 animate-pulse bg-[#ffcf4a]" />}
      </div>
    </div>
  );
}

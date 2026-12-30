// Proof: what every turn REALLY ran. Each row is written by the server when the turn starts (proof.ts): the engine, where
// its API calls go, the credential NAMES it carried and the model that answered.
// "Run the check" sends one tiny turn to every engine that is ready and shows the raw result.
// The newer looks follow their Paper designs: four quiet counts, the check in one row, then every turn.
import { useEffect, useState } from "react";
import { useLive } from "../lib/data";
import type { BusEventType } from "../lib/bus";
import { BotAvatar } from "./identity";
import { modelName } from "../chat/statusFacts";
import { t } from "../lib/i18n";

type P = { at: number; session: string; cwd: string; engine: string; engineName: string; process: string | null; viaP: boolean; sdkStdio: boolean | null; dest: string; creds: string[]; model: string | null; claudeCode: string | null };

const isGlm = (p: P) => /z\.ai/.test(p.dest) || /^(zai\/)?glm/i.test(p.model ?? "");
// "thClaws · engine plugin (ACP)" is how the Bun server logs it: people call it thClaws (the full name is the tooltip)
const engineLabel = (p: P) => p.engineName.split(" · ")[0];
// the model as people call it; an engine that names none (omp on the Bun server says only "omp") leaves the provider
const modelLabel = (p: P) => (p.model && p.model !== p.engine ? (modelName(p.model) ?? p.model) : isGlm(p) ? "GLM" : t("model not named"));
// the process line with session UUIDs cut to 8 characters (the full line stays in the tooltip)
const procShort = (s: string) => s.replace(/\b([0-9a-f]{8})-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, "$1");
// "api.z.ai (Z.ai)": the host is the fact; the note in brackets repeats the model chip
const destLabel = (p: P) => p.dest.replace(/\s*\(.*\)$/, "");
const agoLong = (at: number) => {
  const s = Math.max(0, (Date.now() - at) / 1000);
  if (s < 60) return t("just now");
  if (s < 3600) return t("@n min ago", { "@n": Math.floor(s / 60) });
  if (s < 86400) return t("@n h ago", { "@n": Math.floor(s / 3600) });
  if (s < 86400 * 7) return t("@n d ago", { "@n": Math.floor(s / 86400) });
  return new Date(at).toLocaleDateString(undefined, { day: "numeric", month: "short" });
};
// soft fills, one colour per engine and one for GLM
const CHIP = {
  thclaws: "bg-[#efeaff] text-[#5b3db8] dark:bg-[#2a2244] dark:text-[#c2b1ff]",
  omp: "bg-[#e6f6f7] text-[#1f6f78] dark:bg-[#15302f] dark:text-[#7fd3d6]",
  engine: "bg-[#e7f0ff] text-[#2456b3] dark:bg-[#1d2a44] dark:text-[#9cc0ff]",
  glm: "bg-[#fff3d6] text-[#8a6300] dark:bg-[#3a2f14] dark:text-[#f1cf7a]",
  plain: "bg-code text-soft",
};
const Chip = ({ tone, title, children }: { tone: keyof typeof CHIP; title?: string; children: React.ReactNode }) => (
  <span title={title} className={`inline-flex h-[21px] max-w-full items-center truncate rounded-full px-2 text-[11.5px] leading-[14px] font-semibold ${CHIP[tone]}`}>
    {children}
  </span>
);
// every PONG in the check's output stands out: that is the answer each engine must give
const withPong = (s: string, cls: string) => s.split(/(PONG)/).map((part, i) => (part === "PONG" ? <b key={i} className={cls}>PONG</b> : part));

const EVENTS: BusEventType[] = ["proof.changed"];

export function ProofPage() {
  const [rows, setRows] = useState<P[] | null>(null);
  const [run, setRun] = useState<{ busy: boolean; output?: string; ok?: boolean }>({ busy: false });
  const load = () => fetch("/api/proof?limit=300").then((r) => (r.ok ? r.json() : [])).then(setRows).catch(() => setRows([]));
  // a new proof row is told on the bus (sessions/proof.ts logProof); on focus and a slow safety poll too
  useLive(EVENTS, () => void load());
  const check = async () => {
    setRun({ busy: true });
    const r = await fetch("/api/proof/run", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" }).then((x) => x.json()).catch((e) => ({ ok: false, output: String(e) }));
    // a refusal ({error}) is said too: the button did nothing to see
    setRun({ busy: false, ok: Boolean(r.ok), output: r.output || r.error });
    load();
  };
  const n = rows?.length ?? 0;
  const count = (f: (p: P) => boolean) => (rows ?? []).filter(f).length;

  const glm = count(isGlm);
  const thclaws = count((p) => p.engine === "thclaws");
  const omp = count((p) => p.engine === "omp");
  const meta = (p: P) =>
    t("@folder · session @id", {
      "@folder": p.cwd.split("/").slice(-1)[0],
      "@id": p.session.slice(0, 8),
    });
  const empty = rows?.length === 0 && <p className="text-[13px] leading-[18px] text-soft">{t("No turns logged yet. Every turn from now on writes a row here.")}</p>;
  const loading = rows === null && <p className="text-[13px] leading-[18px] text-faint">{t("reading…")}</p>;

  // One Proof page in every look, like Settings (Nat 2026-12-08: "make ux menu consistency of each theme").
  // The Claude look (flame) and Build with Oracle, its Paper design: the serif heading, four quiet counts, the check in one
  // row (its output under it), then every turn with soft coloured chips.
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="@container mx-auto flex max-w-[944px] flex-col sp-gap-22 px-8 pt-9 pb-12">
        <div className="flex flex-col gap-1.5">
          <a href="#/settings" className="hit w-fit text-[13px] leading-4 text-mute hover:text-ink">{t("← Settings")}</a>
          <h2 className="page-title text-[34px] leading-10">{t("Proof")}</h2>
          <p className="max-w-[700px] text-[14px] leading-5 text-mute">
            {t("What every turn really ran: the engine, where its calls went, which key it used (its name, never its value) and the model that answered.")}
          </p>
        </div>
        <div className="grid grid-cols-2 gap-3 @min-[640px]:grid-cols-4">
          {(
            [
              [t("Turns on thClaws"), thclaws],
              [t("Turns on omp"), omp],
              [t("Turns on other engines"), n - thclaws - omp],
              [t("Answered by GLM"), glm],
            ] as const
          ).map(([label, v]) => (
            <div key={label} className="flex flex-col gap-1 rounded-[14px] border border-raise px-4 sp-py-13">
              <p className="text-[12px] leading-4 text-faint">{label}</p>
              <p className="text-[26px] leading-[30px] font-semibold tabular">
                {v}
                <span className="text-[13px] font-normal text-faint"> / {n}</span>
              </p>
            </div>
          ))}
        </div>
        <section className="flex flex-col gap-3.5 rounded-[14px] border border-raise sp-px-18 py-4">
          <div className="flex flex-col gap-x-6 gap-y-3 @min-[640px]:flex-row @min-[640px]:items-center">
            <div className="flex min-w-0 grow flex-col gap-1">
              <h3 className="text-[15px] leading-5 font-semibold">{t("Run the check")}</h3>
              <p className="text-[13px] leading-[18px] text-mute">{t("One tiny turn on each engine that is ready, in a scratch folder. Each must answer PONG.")}</p>
            </div>
            <div className="flex shrink-0 items-center gap-x-6 gap-y-2 max-[420px]:flex-wrap">
              <button
                type="button"
                disabled={run.busy}
                onClick={check}
                className="h-9 shrink-0 rounded-[9px] bg-ginger-fill px-4 text-[14px] leading-[18px] font-medium whitespace-nowrap text-ginger-ink hover:bg-ginger-hover disabled:opacity-60"
              >
                {run.busy ? t("Running… (about a minute)") : t("Run the check")}
              </button>
            </div>
          </div>
          {run.output && (
            <pre className={`max-h-[420px] overflow-auto rounded-[10px] px-3.5 py-3 font-mono text-[12px] leading-[18px] whitespace-pre-wrap ${run.ok ? "bg-code text-soft" : "bg-danger/10 text-danger"}`}>
              {run.ok ? withPong(run.output, "font-bold text-[#2f9e62] dark:text-[#5fc48a]") : run.output}
            </pre>
          )}
        </section>
        <div className="flex flex-col gap-2.5">
          <h3 className="text-[15px] leading-5 font-semibold">
            {t("Every turn")} <span className="text-[13px] font-normal text-faint">{t("· newest first · kept in")}{" "}</span>
            <span className="font-mono text-[12px] font-normal text-faint">~/.config/purrbot/proof-log.jsonl</span>
          </h3>
          {loading}
          {empty}
          {!!rows?.length && (
            <div className="flex flex-col overflow-hidden rounded-[14px] border border-raise">
              {rows.map((p) => (
                <a key={`${p.session}:${p.at}`} href={`#/s/${p.session}`} className="flex items-start gap-3 border-b border-line px-4 row-y-12 last:border-b-0 hover:bg-raise/40">
                  <BotAvatar of={p.cwd} size={30} />
                  <div className="flex min-w-0 grow flex-col sp-gap-5">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Chip tone={p.engine === "thclaws" || p.engine === "omp" ? p.engine : "engine"} title={p.engineName}>
                        {engineLabel(p)}
                      </Chip>
                      <Chip tone={isGlm(p) ? "glm" : "plain"} title={p.model ?? undefined}>
                        {modelLabel(p)}
                      </Chip>
                      {p.dest !== "?" && (
                        <Chip tone="plain" title={p.dest}>
                          → {destLabel(p)}
                        </Chip>
                      )}
                      {p.creds.length > 0 && (
                        <Chip tone="plain" title={t("The name of the key this turn carried, never its value")}>
                          {p.creds.join(", ")}
                        </Chip>
                      )}
                    </div>
                    {p.process && (
                      <p title={p.process} className="truncate font-mono text-[11.5px] leading-[15px] text-faint">
                        {procShort(p.process)}
                      </p>
                    )}
                    <p className="truncate text-[12px] leading-4 text-mute">{meta(p)}</p>
                  </div>
                  <span className="shrink-0 text-[12px] leading-4 text-faint tabular">{agoLong(p.at)}</span>
                </a>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

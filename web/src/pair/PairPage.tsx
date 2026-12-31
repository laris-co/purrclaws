// Pair a phone (Paper P1, Nat 2026-12-07: "make server scan to pair"): the computer shows a QR code, the phone's camera
// (or the purrbot app) scans it, opens the link and is paired. The link is this computer's tailnet address + the
// pairing token; it is made at run time by the server and never stored in the page. A server in a container cannot see the
// computer's tailscale, so there a person pastes the address once and the server keeps it.
import { useCallback, useEffect, useState } from "react";
import { Check, Copy, RefreshCw } from "lucide-react";
import { apiUrl } from "../lib/host";
import { t } from "../lib/i18n";

import type { UnwrapSchema } from "elysia";
import type { SystemPairLink } from "../../../server/models/system";
type Pair = UnwrapSchema<typeof SystemPairLink>;

const STEPS = [t("Open the camera on your iPhone or iPad"), t("Point it at this code"), t("Tap the link. The phone is paired and opens Today.")];

export function PairPage() {
  const [p, setP] = useState<Pair | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const [base, setBase] = useState("");
  const [moving, setMoving] = useState(false); // another address than the one it has
  const load = useCallback(() => {
    setErr(null);
    fetch(apiUrl("/api/pair"))
      .then(async (r) => {
        if (!r.ok) throw new Error(((await r.json().catch(() => ({}))) as { error?: string }).error ?? `HTTP ${r.status}`);
        return (await r.json()) as Pair;
      })
      .then(setP, (e: Error) => setErr(e.message));
  }, []);
  useEffect(load, [load]);
  const copy = (text: string, what: string) =>
    void navigator.clipboard?.writeText(text).then(() => (setCopied(what), setTimeout(() => setCopied((c) => (c === what ? null : c)), 1600)));
  const post = (body: { renew?: boolean; base?: string }) =>
    fetch(apiUrl("/api/pair"), { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const serveAt = async () => {
    setErr(null);
    const r = await post({ base });
    if (!r.ok) return setErr(((await r.json().catch(() => ({}))) as { error?: string }).error ?? `HTTP ${r.status}`);
    setMoving(false);
    load();
  };
  const renew = async () => {
    if (!confirm(t("A new code unpairs every phone and tablet paired before. Make a new one?"))) return;
    const r = await post({ renew: true });
    if (!r.ok) return setErr(t("Only the computer running purrclaws can make a new code."));
    setP(null);
    load();
  };
  const done = () => (history.length > 1 ? history.back() : (location.hash = "#/"));
  const serve = p ? `tailscale serve --bg --https=${p.port + 1} http://127.0.0.1:${p.port}` : "";
  // a container answers "only from the computer" to every button of anybody else: they get what to type there instead
  const away = Boolean(p?.container && !p.here);
  const line = (text: string, what: string) => (
    <div className="flex items-center gap-2.5 rounded-[14px] bg-raise py-2.5 pr-2.5 pl-3.5">
      <code className="min-w-0 flex-1 font-mono text-[12.5px] leading-[18px] break-words text-ink">{text}</code>
      <button type="button" onClick={() => copy(text, what)} className="flex shrink-0 items-center gap-1.5 rounded-full bg-ink px-3.5 py-2 text-[13px] leading-4 font-bold text-bg">
        {copied === what ? <Check size={14} /> : <Copy size={14} />} {copied === what ? t("Copied") : t("Copy")}
      </button>
    </div>
  );

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto flex max-w-[660px] flex-col gap-5 px-4 py-6 sm:px-6 sm:py-10">
        <section className="@container flex flex-col gap-5 rounded-[28px] border border-line bg-card p-5 shadow-[0_30px_80px_-40px_rgb(0_0_0/0.35)] sm:p-7">
          <div className="flex items-start justify-between gap-3">
            <div className="flex flex-col gap-1">
              <span className="text-[12px] leading-4 font-bold tracking-[0.08em] text-ginger uppercase">{t("Scan to pair")}</span>
              <h1 className="text-[26px] leading-8 font-extrabold tracking-[-0.015em] text-ink">{t("Put purrclaws on your phone")}</h1>
            </div>
            <button type="button" onClick={done} className="shrink-0 rounded-full bg-raise px-3.5 py-2 text-[14px] leading-[18px] font-semibold text-ink">
              {t("Done")}
            </button>
          </div>

          {err && <p className="rounded-xl bg-raise px-3.5 py-2.5 text-[14px] text-danger">{err}</p>}
          {!p && !err && <p className="text-[15px] text-soft">{t("Making the code…")}</p>}

          {p?.link && p.qr && !moving && (
            <>
              <div className="flex flex-col items-center gap-6 @min-[540px]:flex-row">
                <div
                  aria-label={t("QR code with the pairing link")}
                  role="img"
                  className="size-[220px] shrink-0 rounded-[22px] bg-white p-2.5 shadow-[0_0_0_1px_var(--line),0_12px_30px_-14px_color-mix(in_srgb,var(--ginger)_45%,transparent)] [&>svg]:size-full"
                  dangerouslySetInnerHTML={{ __html: p.qr }}
                />
                <ol className="flex flex-1 flex-col gap-3.5">
                  {STEPS.map((s, i) => (
                    <li key={s} className="flex items-start gap-3">
                      <span className={`grid size-[26px] shrink-0 place-items-center rounded-full text-[13px] font-extrabold ${i === 2 ? "bg-[#e6f4ec] text-[#198154] dark:bg-[#12301f] dark:text-[#6fd39b]" : "bg-ginger-wash text-ginger"}`}>{i + 1}</span>
                      <span className="text-[15px] leading-[21px] font-semibold text-ink">{s}</span>
                    </li>
                  ))}
                  <li className="pl-[38px] font-mono text-[12px] leading-[17px] text-soft">{t("The phone reaches this computer over your tailnet, so Tailscale must be on there.")}</li>
                </ol>
              </div>
              <div className="flex items-center gap-2.5 rounded-[14px] bg-raise py-2.5 pr-2.5 pl-3.5">
                <span className="min-w-0 flex-1 truncate font-mono text-[12.5px] leading-4 text-soft">{p.link.replace(/pair=.*$/, "pair=••••••••••••")}</span>
                <button type="button" onClick={() => copy(p.link!, "link")} className="flex shrink-0 items-center gap-1.5 rounded-full bg-ink px-3.5 py-2 text-[13px] leading-4 font-bold text-bg">
                  {copied === "link" ? <Check size={14} /> : <Copy size={14} />} {copied === "link" ? t("Copied") : t("Copy link")}
                </button>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-[13px] leading-[18px] text-soft">{t("Keep this code private: it opens purrclaws.")}</span>
                {p.here && (
                  <span className="flex flex-wrap gap-x-4 gap-y-1">
                    {p.container && (
                      <button type="button" onClick={() => setMoving(true)} className="text-[13px] leading-[18px] font-bold text-soft">
                        {t("Another address")}
                      </button>
                    )}
                    <button type="button" onClick={() => void renew()} className="text-[13px] leading-[18px] font-bold text-danger">
                      {t("New code (unpairs every phone)")}
                    </button>
                  </span>
                )}
              </div>
              {away && (
                <div className="flex flex-col gap-2">
                  <p className="text-[13px] leading-[18px] text-soft">{t("A new code is made on the computer that runs purrclaws, in the purrclaws folder:")}</p>
                  {line("docker compose exec purrclaws purrbot pair --new", "new")}
                </div>
              )}
            </>
          )}

          {p && (!p.link || moving) && (
            <div className="flex flex-col gap-3">
              <p className="text-[15px] leading-[22px] text-ink">
                {t("A phone reaches purrclaws through your tailnet, over HTTPS. Serve it there once, on this computer:")}
              </p>
              {line(serve, "serve")}
              {away ? (
                <div className="flex flex-col gap-3">
                  <p className="text-[15px] leading-[22px] text-ink">{t("Then put the https address it printed into the file .env in the purrclaws folder, and start purrclaws again:")}</p>
                  {line(`PURRBOT_PAIR_BASE=https://<machine>.<tailnet>.ts.net:${p.port + 1}`, "env")}
                  {line("docker compose up -d", "up")}
                </div>
              ) : p.container ? (
                <form className="flex flex-col gap-3" onSubmit={(e) => (e.preventDefault(), void serveAt())}>
                  <label htmlFor="pair-base" className="text-[15px] leading-[22px] text-ink">
                    {t("Then paste the https address it printed:")}
                  </label>
                  <div className="flex items-center gap-2.5">
                    <input
                      id="pair-base"
                      value={base}
                      onChange={(e) => setBase(e.target.value)}
                      placeholder={`https://<machine>.<tailnet>.ts.net:${p.port + 1}`}
                      autoCapitalize="none"
                      autoComplete="off"
                      spellCheck={false}
                      className="min-w-0 flex-1 rounded-[14px] border border-line bg-bg px-3.5 py-2.5 font-mono text-[12.5px] leading-4 text-ink"
                    />
                    <button type="submit" disabled={!base.trim()} className="shrink-0 rounded-full bg-ink px-3.5 py-2 text-[13px] leading-4 font-bold text-bg disabled:opacity-40">
                      {t("Show the code")}
                    </button>
                  </div>
                  <p className="text-[13px] leading-[18px] text-soft">
                    {t("This computer and the phone both need Tailscale, signed in to the same account:")}{" "}
                    <a href="https://tailscale.com/download" target="_blank" rel="noreferrer" className="underline">
                      tailscale.com/download
                    </a>
                  </p>
                </form>
              ) : (
                <button type="button" onClick={load} className="flex items-center gap-1.5 self-start rounded-full bg-raise px-3.5 py-2 text-[14px] font-semibold text-ink">
                  <RefreshCw size={14} /> {t("Check again")}
                </button>
              )}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

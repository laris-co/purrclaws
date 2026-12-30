// The charter's files, read-only: Classic's CharterFiles (also on the bot page) and the newer looks' CharterView.
import { useEffect, useRef, useState } from "react";
import { FileArchive, FileCode } from "lucide-react";
import { type Workspace } from "../lib/api";
import { shortPath } from "../lib/util";
import { apiUrl } from "../lib/host";
import { LOOK } from "../lib/look";
import { MANUAL } from "./shared";
import { t } from "../lib/i18n";

// what the checker says about the charter as it is now (team-check.ts): an error means the last change was not read in
export type CharterLine = NonNullable<import("../../../server/models/team").TeamCharter["check"]>[number];
export function CheckLines({ lines }: { lines: CharterLine[] }) {
  if (!lines.length) return null;
  const errors = lines.some((l) => l.level === "error");
  return (
    <div data-charter-check={errors ? "error" : "warning"} className={`rounded-xl border px-4 py-3 text-[13px] leading-[19px] ${errors ? "border-danger/40" : "border-line"}`}>
      <p className={`font-medium ${errors ? "text-danger" : "text-soft"}`}>{errors ? t("The team file has a mistake, so the team is as it was before it:") : t("The team file says something that does not do what it means:")}</p>
      <ul className="mt-1 flex flex-col gap-0.5">
        {lines.map((l, i) => (
          <li key={i} className="[overflow-wrap:anywhere] text-soft">
            <span className="font-mono text-[12px] text-ink">{l.where}</span> {l.text}
          </li>
        ))}
      </ul>
    </div>
  );
}
// the errors in a charter as it is on disk now; none for a team that has no charter
async function charterErrors(ws: Workspace): Promise<CharterLine[]> {
  if (ws.source.type !== "charter") return [];
  const r = await fetch(`/api/workspaces/${ws.id}/charter`);
  // a team file that cannot be read at all is a 404 with the reason in words. Any other refusal is no mistake in the file:
  // a person who is not an admin may not read it (403)
  if (!r.ok && r.status !== 404) return [];
  const d = (await r.json()) as { check?: CharterLine[]; error?: string };
  return r.ok ? (d.check ?? []).filter((l) => l.level === "error") : [{ level: "error", where: "teams/", text: d.error ?? `HTTP ${r.status}` }];
}
/** those errors for the Team page, and a way to look again now */
export function useCharterErrors(ws: Workspace) {
  const [errors, setErrors] = useState<CharterLine[]>([]);
  const look = async () => {
    const now = await charterErrors(ws).catch(() => [] as CharterLine[]);
    setErrors(now);
    return now;
  };
  useEffect(() => void look(), [ws.id, ws.importedAt, ws.source.type]);
  return { errors, look };
}

// text, or (a team file that is not text, like an OpenBot import .zip) its kind, size and a download link
export type CharterFile = import("../../../server/models/team").TeamCharter["files"][number];
export const bytes = (n = 0) => (n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(1)} MB`);

// The charter as it is (Nat 2026-11-29: "it should have team charter file display yaml?"): the team file and each
// member's config.yaml, read-only, straight from the charter repo with its HEAD commit. Edits go through git (or Add member).
export function CharterFiles({ wsId, defaultOpen = false, mark }: { wsId: string; defaultOpen?: boolean; mark?: string }) {
  const [d, setD] = useState<{ repo: string; head: string; files: CharterFile[] } | null>(null);
  const [open, setOpen] = useState(defaultOpen);
  const box = useRef<HTMLDivElement>(null);
  // the YAML button in the Team header opens it and scrolls here
  useEffect(() => {
    const on = () => {
      setOpen(true);
      setTimeout(() => box.current?.scrollIntoView({ behavior: "smooth", block: "start" }), 50);
    };
    addEventListener("purrbot-team-yaml", on);
    return () => removeEventListener("purrbot-team-yaml", on);
  }, []);
  const [sel, setSel] = useState(0);
  // on a bot page: the tab of that member's own file when it has one
  useEffect(() => {
    if (!d || !mark) return;
    const i = d.files.findIndex((f) => f.path.includes(mark));
    if (i >= 0) setSel(i);
  }, [d, mark]);
  useEffect(() => {
    if (!open) return;
    fetch(`/api/workspaces/${wsId}/charter`).then((r) => (r.ok ? r.json() : null)).then(setD).catch(() => {});
  }, [wsId, open]);
  return (
    <div className="mt-8 scroll-mt-6" ref={box}>
      <button type="button" onClick={() => setOpen(!open)} aria-expanded={open} className="flex items-center gap-2 rounded-full border border-line px-4 py-2 text-[14px] font-semibold text-soft hover:text-ink">
        <FileCode size={15} /> {open ? t("Hide team file (YAML)") : t("Show team file (YAML)")}
      </button>
      {open && d && (
        <div className="mt-2 overflow-hidden rounded-xl border border-line">
          <p className="border-b border-line bg-side px-3 py-1.5 font-mono text-[11.5px] text-faint">
            {d.repo} · {d.head}
          </p>
          <div className="flex flex-wrap gap-1 border-b border-line px-2 py-1.5">
            {d.files.map((f, i) => (
              <button key={f.path} type="button" onClick={() => setSel(i)} className={`rounded-md px-2 py-0.5 font-mono text-[11.5px] ${i === sel ? "bg-ink text-bg" : "text-soft hover:text-ink"}`}>
                {f.path}
              </button>
            ))}
          </div>
          {d.files[sel]?.download ? (
            <div className="flex flex-wrap items-center gap-3 px-4 py-4 text-[13px] text-soft">
              <FileArchive size={16} className="text-faint" />
              <span>
                {t("@kind file", { "@kind": d.files[sel].kind ?? "" })} · {bytes(d.files[sel].size)}
              </span>
              <a href={apiUrl(d.files[sel].download!)} download className="rounded-lg border border-line px-2.5 py-1 text-[12.5px] text-ink hover:bg-raise">
                {t("Download")}
              </a>
              <span className="text-[12px] text-faint">{t("Not text, so it is not shown here.")}</span>
            </div>
          ) : (
            <pre className="max-h-[420px] overflow-auto px-4 py-3 font-mono text-[12px] leading-[1.55] text-soft">{d.files[sel]?.text ?? ""}</pre>
          )}
        </div>
      )}
    </div>
  );
}

// YAML in the designs' three tones: keys quiet, values in ink, comments the faintest
export function Yaml({ text }: { text: string }) {
  const P = LOOK === "purple";
  const key = P ? "text-soft" : "text-mute";
  const note = P ? "text-[#9a9bad] dark:text-hint" : "text-hint";
  return (
    <>
      {text.split("\n").map((line, i) => {
        // a comment starts at "#" at the start of the line or after a space
        const at = line.search(/(^|\s)#/);
        const code = at < 0 ? line : line.slice(0, at);
        const m = code.match(/^(\s*(?:-\s+)?)([^\s#:][^:]*:)(?=\s|$)(.*)$/) ?? code.match(/^(\s*-\s+)()(.*)$/);
        return (
          <span key={i}>
            {i > 0 && "\n"}
            {m ? (
              <>
                <span className={key}>
                  {m[1]}
                  {m[2]}
                </span>
                <span className="text-ink">{m[3]}</span>
              </>
            ) : (
              <span className="text-ink">{code}</span>
            )}
            {at >= 0 && <span className={note}>{line.slice(at)}</span>}
          </span>
        );
      })}
    </>
  );
}

// The charter in the newer looks: the team file and each member's file, read-only, beside the HEAD commit. Purple: the
// "Charter" panel (the team file as a pill, the member files in a picker; the add-member form takes its body while it
// is open); the Claude look: a box under the "Team file" link with every file as a tab.
export function CharterView({ ws, wsId, form, footer }: { ws: Workspace; wsId: string; form?: React.ReactNode; footer?: React.ReactNode }) {
  const manual = ws.source.type === "manual";
  const [d, setD] = useState<{ repo: string; head: string; files: CharterFile[]; check?: CharterLine[] } | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [sel, setSel] = useState(0);
  useEffect(() => {
    if (manual) return;
    let alive = true;
    fetch(`/api/workspaces/${wsId}/charter`)
      .then((r) => (r.ok ? r.json() : null))
      .then((x) => alive && setD(x))
      .catch(() => {})
      .finally(() => alive && setLoaded(true));
    return () => {
      alive = false;
    };
  }, [wsId, manual, ws.importedAt]);
  const f = d?.files[sel];
  const content = manual ? (
    <p className="text-[12.5px] leading-[18px] text-soft">{MANUAL}</p>
  ) : !loaded ? (
    <p className="text-[12.5px] leading-[18px] text-faint">{t("Reading the charter…")}</p>
  ) : !f ? (
    <p className="text-[12.5px] leading-[18px] text-faint">{t("No team file to show.")}</p>
  ) : f.download ? (
    <div className="flex flex-wrap items-center gap-3 text-[13px] text-soft">
      <FileArchive size={16} className="text-faint" />
      <span>
        {t("@kind file", { "@kind": f.kind ?? "" })} · {bytes(f.size)}
      </span>
      <a href={apiUrl(f.download)} download className="rounded-lg border border-line px-2.5 py-1 text-[12.5px] text-ink hover:bg-raise">
        {t("Download")}
      </a>
      <span className="text-[12px] text-faint">{t("Not text, so it is not shown here.")}</span>
    </div>
  ) : (
    <pre className="font-mono text-[12px] leading-[19px] whitespace-pre">
      <Yaml text={f.text ?? ""} />
    </pre>
  );

  return (
    <div className="overflow-hidden rounded-[14px] border border-line bg-card">
      <div className="flex items-center gap-3 border-b border-line px-4 py-2.5">
        <p className="shrink-0 text-[14px] leading-[18px] font-medium">{t("Team file")}</p>
        <p className="min-w-0 flex-1 truncate font-mono text-[11.5px] leading-[15px] text-faint" title={d ? `${d.repo} · ${d.head}` : undefined}>
          {d ? `${shortPath(d.repo)} · ${d.head}` : ""}
        </p>
      </div>
      {d && d.files.length > 1 && (
        <div className="flex flex-wrap gap-1 border-b border-line px-3 py-2">
          {d.files.map((x, i) => (
            <button key={x.path} type="button" onClick={() => setSel(i)} className={`rounded-md px-2 py-0.5 font-mono text-[11.5px] leading-4 ${i === sel ? "bg-select text-ink" : "text-mute hover:text-ink"}`}>
              {x.path}
            </button>
          ))}
        </div>
      )}
      {Boolean(d?.check?.length) && (
        <div className="border-b border-line px-3 py-2.5">
          <CheckLines lines={d!.check!} />
        </div>
      )}
      <div className="max-h-[420px] overflow-auto px-4 py-3">{content}</div>
    </div>
  );
}

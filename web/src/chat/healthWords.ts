// Why a session does not answer, in words a person understands (#62). The server's checks (GET /api/sessions/:id/health)
// name a key, a level and the pieces of what they found; here they become a short name, what it means and what to do about
// it. Free of the DOM, so it can be tested.
import type { SessionHealth } from "../lib/api";
import { t } from "../lib/i18n";

export type HealthCheck = SessionHealth["checks"][number];
export type HealthRow = { key: string; level: "ok" | "warn" | "bad"; name: string; say: string; todo?: string; proof: string };

const RANK = { bad: 0, warn: 1, ok: 2 } as const;
const levelOf = (l: string): HealthRow["level"] => (l === "bad" || l === "warn" ? l : "ok");

// "5-hour", "7-day", "weekly/monthly": the plan's window as the service calls it
function windowOf(kind: string): string {
  const m = kind.match(/^(\d+)-?(hour|day|week|month)$/i);
  const n = m?.[1] ?? "";
  switch (m?.[2].toLowerCase()) {
    case "hour":
      return t("the limit for @n hours", { "@n": n });
    case "day":
      return t("the limit for @n days", { "@n": n });
    case "week":
      return t("the limit of the week");
    case "month":
      return t("the limit of the month");
  }
  return kind.startsWith("weekly") ? t("the limit of the week or the month") : t("its limit (@kind)", { "@kind": kind });
}

function wordsOf(c: HealthCheck): { name: string; say: string; todo?: string } {
  const v = c.vars ?? {};
  const ok = levelOf(c.level) === "ok";
  switch (c.key) {
    case "quota":
      if (ok) return { name: t("The plan has room"), say: t("No limit was hit after the last answer.") };
      if (v.resets) return { name: t("The plan is used up"), say: t("The key reached @limit. It opens again at @when.", { "@limit": windowOf(v.kind ?? ""), "@when": v.resets }), todo: t("Send it again after that time, or pick another GLM key under the message box.") };
      if (v.kind === "balance") return { name: t("No balance left"), say: t("Z.ai answers nothing on this key until there is money on it."), todo: t("Top it up at z.ai, or pick another GLM key under the message box.") };
      if (v.kind === "plan") return { name: t("The plan has expired"), say: t("The GLM Coding Plan of this key is over."), todo: t("Renew it at z.ai, or pick another GLM key under the message box.") };
      if (v.kind === "rate") return { name: t("Too many requests at once"), say: t("Z.ai is busy, or several chats asked at the same moment."), todo: t("Send it again in a moment.") };
      return { name: t("The key is at its limit"), say: c.text, todo: t("Try again later, or pick another GLM key under the message box.") };
    case "login":
      if (ok) return { name: t("The key works"), say: t("The model's service took it.") };
      return { name: t("The key was refused"), say: c.text, todo: t("Look at the GLM key in Settings → Engines, or make a new one at z.ai.") };
    case "model":
      return { name: t("The last message was not answered"), say: c.text, todo: t("Send it again. If it says the same, pick another model under the message box.") };
    case "menu":
      if (ok) return { name: t("No question is waiting"), say: t("Nothing on its screen asks for you.") };
      return { name: t("It asks you something"), say: v.question ?? c.text, todo: t("Answer it in its herdr pane: until then it goes no further.") };
    case "context": {
      const pct = v.pct ? t("@pct% of what the model can read is used.", { "@pct": v.pct }) : "";
      if (ok) return { name: t("The talk still fits"), say: pct || c.text };
      if (!pct) return { name: t("The talk is too long"), say: t("It is longer than the model can read in one go."), todo: t("Start a new chat and tell it what matters.") };
      return { name: levelOf(c.level) === "bad" ? t("The talk is nearly full") : t("The talk is getting long"), say: pct, todo: t("Start a new chat soon and tell it what matters.") };
    }
    case "stalled":
      if (ok) return { name: t("It is working"), say: t("Its last sign of life is less than 5 minutes old.") };
      return { name: t("It stands still"), say: t("It says it is working, but nothing new came for @min minutes.", { "@min": v.min ?? "?" }), todo: t("Look at its herdr pane, or stop it there and send the message again.") };
  }
  return { name: c.key, say: c.text };
}

/** the checks a person reads, what is wrong first */
export const healthRows = (h: SessionHealth): HealthRow[] =>
  h.checks
    .map((c) => ({ key: c.key, level: levelOf(c.level), ...wordsOf(c), proof: c.proof }))
    .sort((a, b) => RANK[a.level] - RANK[b.level]);

/** whether a talk's last turn ended in an error: its newest message, as GET /api/sessions/:id/tail?last=1 tells it */
export const turnFailed = (tail: { messages?: { failed?: boolean }[] } | null) => Boolean(tail?.messages?.at(-1)?.failed);

/** the reason to say under a failed turn: the worst check that is not ok */
export const whyOf = (rows: HealthRow[]) => rows.find((r) => r.level !== "ok");

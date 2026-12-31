// The server's sentences stay English (the command line and the contract need them). The page says the ones it knows
// in the reader's language, by pattern; one it does not know is shown as it came.
import { t as now } from "./i18n";

type T = typeof now;
type Rule = [RegExp, (m: string[], t: T) => string];

const RULES: Rule[] = [
  // crates/engine: an error of the model service in words a person can act on
  [/^Z\.ai refused the key \((\d+)\): check it, or make a new one at z\.ai\.$/, (m, t) => t("Z.ai refused the key (@status): check it, or make a new one at z.ai.", { "@status": m[1] })],
  [/^(.+) asks for a key \((\d+)\), and there is none for it here\.$/, (m, t) => t("@who asks for a key (@status), and there is none for it here.", { "@who": m[1], "@status": m[2] })],
  [/^(.+) refused the key \((\d+)\): check it\.$/, (m, t) => t("@who refused the key (@status): check it.", { "@who": m[1], "@status": m[2] })],
  [/^The key has no credit left \(402\)\.$/, (_m, t) => t("The key has no credit left (402).")],
  [/^The key has no quota left right now \(429\): try again later, or with a smaller model\.$/, (_m, t) => t("The key has no quota left right now (429): try again later, or with a smaller model.")],
  [/^(.+) does not know (.+) \(404\): pick another model\.$/, (m, t) => t("@who does not know @model (404): pick another model.", { "@who": m[1], "@model": m[2] })],
  [/^(.+) has a problem of its own \((\d+)\): try again in a moment\.$/, (m, t) => t("@who has a problem of its own (@status): try again in a moment.", { "@who": m[1], "@status": m[2] })],
  [/^(.+) did not take the request \((\d+)\)\.$/, (m, t) => t("@who did not take the request (@status).", { "@who": m[1], "@status": m[2] })],
  [/^(.+) cannot be reached: this computer has no way to it right now\. Check the network\.$/, (m, t) => t("@who cannot be reached: this computer has no way to it right now. Check the network.", { "@who": m[1] })],
  [/^The model stopped answering in the middle: try again\.$/, (_m, t) => t("The model stopped answering in the middle: try again.")],
  [/^The turn failed\.$/, (_m, t) => t("The turn failed.")],
  // what to do about a refused key (engines/mod.rs key_hint): the commands below it stay as they are
  [/^To mend it, put the Z\.ai \(GLM\) key in its file\. On the computer that runs purrclaws, in its folder:$/, (_m, t) => t("To mend it, put the Z.ai (GLM) key in its file. On the computer that runs purrclaws, in its folder:")],
  [/^To mend it, put the Z\.ai \(GLM\) key in its file, and the next message works:$/, (_m, t) => t("To mend it, put the Z.ai (GLM) key in its file, and the next message works:")],
  // what a person meets in chats, rooms, tasks and signing in
  [/^could not answer: (.+)$/, (m, t) => t("could not answer: @why", { "@why": said(m[1], t) })],
  [/^one chat at a time: wait for your other answer to finish$/, (_m, t) => t("one chat at a time: wait for your other answer to finish")],
  [/^already running$/, (_m, t) => t("already running")],
  [/^the task is running$/, (_m, t) => t("the task is running")],
  [/^a task needs a title$/, (_m, t) => t("a task needs a title")],
  [/^the bot of this task is gone$/, (_m, t) => t("the bot of this task is gone")],
  [/^no such workspace$/, (_m, t) => t("no such workspace")],
  [/^no such bot( in this workspace)?$/, (_m, t) => t("no such bot")],
  [/^no such room$/, (_m, t) => t("no such room")],
  [/^no such task$/, (_m, t) => t("no such task")],
  [/^no such session(: .+)?$/, (_m, t) => t("no such session")],
  [/^no such folder(?: on this computer)?: (.+)$/, (m, t) => t("no such folder: @folder", { "@folder": m[1] })],
  [/^not found$/, (_m, t) => t("not found")],
  [/^sign in first$/, (_m, t) => t("sign in first")],
  [/^not your session$/, (_m, t) => t("not your session")],
  [/^empty (?:message|prompt)$/, (_m, t) => t("write something first")],
  [/^pick at least one bot of this workspace$/, (_m, t) => t("pick at least one bot of this workspace")],
  [/^file over 20 MB$/, (_m, t) => t("file over 20 MB")],
  [/^the current password is wrong$/, (_m, t) => t("the current password is wrong")],
  [/^too many people wait for approval: ask the admin$/, (_m, t) => t("too many people wait for approval: ask the admin")],
  [/^this invite link is not valid any more: ask for a new one$/, (_m, t) => t("this invite link is not valid any more: ask for a new one")],
  [/^that approval is no longer waiting$/, (_m, t) => t("that approval is no longer waiting")],
  [/^(.+) did not answer in (\d+) s$/, (m, t) => t("@who did not answer in @n s", { "@who": m[1], "@n": m[2] })],
];

// the model service's own sentence, behind ours: kept when it is English (it may say when a limit ends), dropped when it
// is Chinese, which nobody here asked for
const SAYS = /^([\s\S]*?) It says: ([\s\S]*)$/;
const HAN = /[㐀-鿿　-〿＀-￯]/;

function line(text: string, t: T): string {
  for (const [re, say] of RULES) {
    const m = text.match(re);
    if (m) return say([...m], t);
  }
  return text;
}

/** an error of the server as a person reads it */
export function said(message: string, t: T = now): string {
  return message
    .split("\n")
    .map((row) => {
      const m = row.match(SAYS);
      if (!m) return line(row, t);
      const [, head, own] = m;
      const words = own.split(/(?<=[。！？.])\s*/).filter((s) => !HAN.test(s)).join(" ").trim();
      return words ? `${line(head, t)} ${t("It says: @words", { "@words": words })}` : line(head, t);
    })
    .join("\n");
}

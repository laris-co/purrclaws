// What a session did, as lines for a terminal: peek, active, online and talk --wait. The server reads the transcripts
// (GET /api/sessions/<id>/tail); this turns its messages into events and finds the answer to a message in them.
import type { SessionTail, TailMessage } from "../../sdk";

export type Kind = "USER" | "->" | "<-" | "SAY" | "FAIL";
export type Ev = { at: number | null; kind: Kind; text: string };

/** one message as events, in order: a prompt, words, a tool call, what a tool gave back, why a turn failed */
export function eventsOf(m: TailMessage): Ev[] {
  const out: Ev[] = [];
  const add = (kind: Kind, text: string) => out.push({ at: m.at, kind, text });
  for (const b of m.blocks) {
    if (b.type === "text" && b.text?.trim()) add(m.failed ? "FAIL" : m.role === "user" ? "USER" : "SAY", b.text);
    else if (b.type === "tool_use") add("->", `${b.name} ${JSON.stringify(b.input ?? {})}`);
    else if (b.type === "tool_result") add("<-", `${b.isError ? "error: " : ""}${b.text ?? ""}`);
    else if (b.type === "image" && m.role === "user") add("USER", "(a picture)");
  }
  return out;
}
export const events = (t: Pick<SessionTail, "messages">): Ev[] => t.messages.flatMap(eventsOf);

/** the same event told twice has the same key: an id is not enough, since a session's end may come from its engine's own
 *  file while a pane works, and from our transcript afterwards */
export const keyOf = (e: Ev) => `${e.at ?? ""}|${e.kind}|${e.text}`;

export const oneLine = (x: string) => x.replace(/\s+/g, " ").trim();
const two = (n: number) => String(n).padStart(2, "0");
/** local time, HH:MM:SS */
export function clock(at: number | null): string {
  if (at === null) return "--:--:--";
  const d = new Date(at);
  return `${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`;
}

/** the events from the last prompt that holds the text, or from HH:MM today; [] when there is none */
export function since(evs: Ev[], from: string, now = new Date()): Ev[] {
  const hm = from.match(/^(\d{1,2}):(\d{2})$/);
  const at = hm
    ? evs.findIndex((e) => e.at !== null && new Date(e.at).toDateString() === now.toDateString() && clock(e.at).slice(0, 5) >= `${two(Number(hm[1]))}:${hm[2]}`)
    : evs.map((e) => e.kind === "USER" && e.text.includes(from)).lastIndexOf(true);
  return at < 0 ? [] : evs.slice(at);
}

/** the answer to a message we sent into a live session: what is said after it, until the next message of somebody else */
export type Answered = {
  /** our message is in the transcript */
  heard: boolean;
  /** the last words since then */
  text: string;
  /** the tools it used, in order */
  tools: { key: string; name: string }[];
  /** somebody wrote the next message: what comes now is no answer to ours */
  over: boolean;
};
/** ours: a part of our message, any white space (it is typed into a pane, and a pane has no newlines). sentAt: an older
 *  copy of the same words is not ours */
export function answerTo(t: Pick<SessionTail, "messages">, ours: string, sentAt: number): Answered {
  const want = oneLine(ours);
  const r: Answered = { heard: false, text: "", tools: [], over: false };
  for (const m of t.messages) {
    if (m.role === "user") {
      const said = m.blocks.filter((b) => b.type === "text").map((b) => b.text ?? "");
      if (!said.length) continue; // what a tool gave back
      if ((m.at === null || m.at >= sentAt - 5000) && oneLine(said.join(" ")).includes(want)) Object.assign(r, { heard: true, text: "", tools: [], over: false });
      else if (r.heard && r.text) r.over = true;
      continue;
    }
    if (!r.heard || r.over || m.role !== "assistant") continue;
    m.blocks.forEach((b, n) => {
      if (b.type === "tool_use") r.tools.push({ key: b.id ?? `${m.uuid}-${n}`, name: b.name ?? "tool" });
      if (b.type === "text" && b.text?.trim()) r.text = b.text.trim();
    });
  }
  return r;
}

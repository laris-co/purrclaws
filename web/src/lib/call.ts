// A tool call as a card shows it. A person says yes to what they see, so nothing in the call may hide, turn round or push
// away another part of it: a character that has no picture of its own is written out, a long gap is counted, and the short
// arguments (the path, the command's folder) stand in front of a long text.

/** What the server adds to a card when the call does not show it. */
export type Hints = { leadsTo?: { path: string; to: string | null }[]; startsPrograms?: string[] };
export const hintsOf = (x: unknown): Hints => {
  const { leadsTo, startsPrograms } = (x ?? {}) as Hints;
  return { ...(leadsTo?.length ? { leadsTo } : {}), ...(startsPrograms?.length ? { startsPrograms } : {}) };
};

// controls (but not line ends and tabs), soft hyphen, fillers, the empty braille cell, variation selectors (but the one
// that draws an emoji), marks that turn the direction, joiners, invisible operators,
// tags. The joiner inside an emoji (a family, a flag) stays
const HIDDEN = /(?<!\p{Extended_Pictographic}\ufe0f?)\u200d|[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b\u200c\u200e\u200f\u2028-\u202e\u2060-\u206f\u2800\u3164\ufe00-\ufe0e\ufeff\uffa0\ufff0-\ufffb]|[\u{e0000}-\u{e0fff}]/gu;
const GAP = /[^\S\r\n]{24,}|(?:\\n|\n){6,}|(?:\\t|\t){12,}/g;

const code = (c: string) => `\\u{${c.codePointAt(0)!.toString(16)}}`;

export type Shown = { text: string; hidden: number; gaps: number };
export function shown(raw: string): Shown {
  let hidden = 0, gaps = 0;
  const text = raw
    .replace(HIDDEN, (c) => (hidden++, code(c)))
    .replace(GAP, (g) => (gaps++, /n/.test(g) || g.includes("\n") ? ` ⟨${g.includes("\n") ? g.length : g.length / 2} line ends⟩ ` : ` ⟨${g.length} spaces⟩ `));
  return { text, hidden, gaps };
}

/** The arguments of a call, the short ones first. */
export function callText(input: unknown): Shown {
  const long = (v: unknown) => (typeof v === "string" ? v.length : (JSON.stringify(v)?.length ?? 0)) > 200;
  const plain = input && typeof input === "object" && !Array.isArray(input);
  const entries = plain ? Object.entries(input) : [];
  const ordered = plain ? Object.fromEntries([...entries.filter(([, v]) => !long(v)), ...entries.filter(([, v]) => long(v))]) : input;
  return shown(JSON.stringify(ordered, null, 2) ?? String(input));
}

/** One line for the head of a card: the argument a reader looks for first, and how much of it is not on this line. */
export function callLine(input: unknown): string {
  const o = (input ?? {}) as Record<string, unknown>;
  const pick = o.command ?? o.file_path ?? o.path ?? o.pattern ?? o.url ?? o.query ?? o.description ?? o.prompt;
  if (typeof pick !== "string") return shown(JSON.stringify(input ?? "")).text.slice(0, 160);
  const lines = pick.split("\n");
  const first = shown(lines[0]!).text;
  // the end of a path says more than its beginning
  const cut = first.length > 160 ? (pick === o.command ? `${first.slice(0, 159)}…` : `…${first.slice(-159)}`) : first;
  return lines.length > 1 ? `${cut}  (+${lines.length - 1})` : cut;
}

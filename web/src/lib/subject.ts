// What a session that a task or a room began is about. Their first words are the brief for the bot (the server's
// workspaces/tasks.rs and rooms.rs): in a list of chats a person wants the task's title and the room's name.
// Only the page shortens them. The server's `summary` stays the first words: the iOS app finds who answers in a room by
// them (apps/ios Loading.swift `speaker`), until the room has the session.
// "purrbot" is how sessions of before began: they keep their words
const BRIEFS = [/^Task from [^\n]*? \((?:purrclaws|purrbot) task [^)\n]*\): ([^\n]+)/, /^You are [^\n]*? in the (?:purrclaws|purrbot) room "([^\n]*?)"\. People in the room/];

/** the task's title or the room's name, when these words are such a brief */
export const subjectOf = (words: string): string | undefined => BRIEFS.map((b) => words.match(b)?.[1]?.trim()).find(Boolean);

/** what a list calls a session: its own title, else the subject of a brief, else its first words; "" when it has none */
export function sessionWords(s: { customTitle?: string; summary?: string; firstPrompt?: string }): string {
  if (s.customTitle) return s.customTitle;
  const words = s.summary || s.firstPrompt || "";
  // the server cuts `summary` shorter than `firstPrompt`: a long room name is whole only in the longer one
  return subjectOf(s.firstPrompt?.startsWith(words) ? s.firstPrompt : words) ?? words;
}

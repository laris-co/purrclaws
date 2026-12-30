// Whom New chat talks to, and in which folder (#59). In a team it is the team's lead until a person picks somebody else;
// "nobody" (#/new?bot=) is a chat without the team. Free of the DOM, so it can be tested.
import type { Workspace, WsBot } from "../lib/api";

const clean = (p: string) => p.replace(/\/+$/, "");

/** the members a chat can start with here: a member of another machine is answered there */
export const membersHere = (ws: Workspace | null, machine: string | null): WsBot[] => (ws?.bots ?? []).filter((b) => b.cwd && (!b.machine || !machine || b.machine === machine));

/** the one member whose own folder this is; a folder that several share is nobody's (the server's rule too: `store::lives_in`) */
export function livesIn(ws: Workspace | null, folder: string): WsBot | undefined {
  const here = folder ? (ws?.bots ?? []).filter((b) => clean(b.cwd) === clean(folder)) : [];
  return here.length === 1 ? here[0] : undefined;
}

export type NewChat = {
  bot: WsBot | undefined;
  cwd: string; // where it runs; with nothing picked that is the home folder
  nobody: boolean; // a chat without the team was picked
  chosen: boolean; // false: the page still asks where
};

/** asked: the address's `bot` ("" is nobody, undefined names none); typed: the folder picked, or "" */
export function newChatWith(ws: Workspace | null, info: { machine?: string | null; home?: string } | null, asked: string | undefined, typed: string): NewChat {
  const home = info?.home ?? "";
  // a typed ~/x is the server's own folder from here on: what is remembered per folder (engine, permissions, model) is kept
  // under that name
  const folder = home ? typed.trim().replace(/^~(?=\/|$)/, home) : typed;
  const named = asked ? ws?.bots.find((b) => b.id === asked) : undefined;
  if (named) return { bot: named, cwd: folder || named.cwd, nobody: false, chosen: true };
  if (folder) return { bot: livesIn(ws, folder), cwd: folder, nobody: false, chosen: true };
  const lead = asked === "" ? undefined : membersHere(ws, info?.machine ?? null).find((b) => b.chief);
  return { bot: lead, cwd: lead?.cwd ?? home, nobody: asked === "", chosen: Boolean(lead) || asked === "" };
}

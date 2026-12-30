// The signed-in workspace as React context: which one is open, its bots, the list, switching. One owner for
// the saved choice (localStorage) and the loaded workspace.
import { createContext, useContext, useEffect, useState } from "react";
import { t } from "../lib/i18n";
import { getWorkspace, getWorkspaces, type SessionInfo, type Workspace, type WorkspaceItem } from "../lib/api";

const KEY = "purrbot-workspace";
type Ctx = { id: string; ws: Workspace | null; list: WorkspaceItem[]; switchTo: (id: string, opts?: { stay?: boolean }) => void; reload: () => void };
const WorkspaceContext = createContext<Ctx>({ id: "local", ws: null, list: [], switchTo: () => {}, reload: () => {} });
export const useWorkspace = () => useContext(WorkspaceContext);

export function WorkspaceProvider({ children }: { children: React.ReactNode }) {
  const [id, setId] = useState(() => localStorage.getItem(KEY) || "local");
  const [ws, setWs] = useState<Workspace | null>(null);
  const [list, setList] = useState<WorkspaceItem[]>([]);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    getWorkspaces()
      .then((all) => {
        // the server names this one in English
        setList(all.map((w) => (w.kind === "local" ? { ...w, name: t("This computer") } : w)));
        // nobody chose a workspace in this browser yet: the team that came with the app (a charter) is the first page,
        // not an empty "This computer". Choosing one, This computer too, is kept from then on.
        const team = localStorage.getItem(KEY) ? undefined : all.find((w) => w.source?.type === "charter");
        if (!team) return;
        localStorage.setItem(KEY, team.id);
        setId(team.id);
      })
      .catch(() => {});
  }, [tick]);
  useEffect(() => {
    if (id === "local") return setWs(null);
    getWorkspace(id)
      .then(setWs)
      .catch(() => {
        localStorage.setItem(KEY, "local");
        setId("local");
      });
  }, [id, tick]);
  // stay: switch the workspace (the sidebar reloads with its bots) but keep the page, e.g. on the Workspaces page
  const switchTo = (next: string, opts?: { stay?: boolean }) => {
    localStorage.setItem(KEY, next);
    setId(next);
    if (!opts?.stay) location.hash = "#/";
  };
  return (
    <WorkspaceContext.Provider value={{ id, ws, list, switchTo, reload: () => setTick((t) => t + 1) }}>{children}</WorkspaceContext.Provider>
  );
}

// Sessions that belong to the current workspace: all of them on "This computer", only tagged ones in a team.
export const tagPrefix = (wsId: string) => `purrbot:${wsId}:`;
export function sessionsOf(sessions: SessionInfo[] | null, wsId: string): SessionInfo[] | null {
  if (!sessions || wsId === "local") return sessions;
  return sessions.filter((s) => s.tag?.startsWith(tagPrefix(wsId)));
}
// ... and in a team, a person's chats that belong to no team at all (or to one that is gone): the History keeps them under a
// line of their own (#59), so that a chat with nobody is not lost
export function withoutTeam(sessions: SessionInfo[] | null, wsId: string, list: Pick<WorkspaceItem, "id">[]): SessionInfo[] {
  if (!sessions || wsId === "local") return [];
  const teams = new Set(list.map((w) => w.id));
  return sessions.filter((s) => {
    const team = s.tag?.match(/^purrbot:([^:]+):/)?.[1];
    return !team || (teams.size > 0 && !teams.has(team));
  });
}
export const botOfSession = (s: SessionInfo | undefined, ws: Workspace | null) =>
  ws && s?.tag?.startsWith(tagPrefix(ws.id)) ? ws.bots.find((b) => b.id === s.tag!.slice(tagPrefix(ws.id).length)) : undefined;

// Loading a session's transcript: on a route change (or a reset for a new one), and back from the terminal.
import { useCallback, useEffect } from "react";
import { cachedHistory, loadSession } from "../lib/api";
import { useBus } from "../lib/data";
import { type Route, type View } from "../lib/lib";
import { t } from "../lib/i18n";
import { fromHistory, lastModel } from "../lib/transcript";
import { viewOf } from "./routing";
import { type AppState } from "./useAppState";

type Deps = Pick<AppState, "setLoading" | "setItems" | "setModel" | "abort" | "turn" | "busy" | "setBusy" | "setNewCwd" | "setView" | "refreshInfo"> & {
  route: Route;
  view: View;
  sessionId: string | null;
};

export function useRouteHistory({ setLoading, setItems, setModel, abort, turn, busy, setBusy, route, setNewCwd, setView, view, sessionId, refreshInfo }: Deps) {
  const loadHistory = useCallback(async (id: string) => {
    // what this page already has of it is shown at once; the load below replaces it with the latest
    const cached = cachedHistory(id);
    if (cached) {
      setItems(fromHistory(cached));
      setModel(lastModel(cached));
    } else setLoading(true);
    try {
      const msgs = await loadSession(id);
      // a first turn that failed (no key) opens its session. Why stands in thClaws' transcript in the same words, in omp's
      // in part or not at all: it is said once, as the error it is
      const items = fromHistory(msgs), last = items.at(-1);
      const why = turn.current?.sessionId === id ? turn.current.failed : undefined;
      const told = why && last?.kind === "assistant" && (why.includes(last.text) || last.text.includes(why));
      setItems([...(told ? items.slice(0, -1) : items), ...(why ? [{ kind: "meta" as const, id: "failed", text: why, tone: "error" as const }] : []), ...(turn.current?.sessionId === id && turn.current.stopped ? [{ kind: "meta" as const, id: "stopped", text: t("Stopped") }] : [])]);
      setModel(lastModel(msgs));
    } catch (e) {
      setItems([{ kind: "meta", id: "err", text: t("Could not load this session: @error", { "@error": (e as Error).message }), tone: "error" }]);
    } finally {
      setLoading(false);
    }
  }, []);

  // the server came back (a restart): the open session is read again, unless this page streams a turn of it
  useBus([], (e) => e.type === "reconnected" && route.page === "session" && !busy && void loadHistory(route.id));

  // route changes: load the session, or reset for a new one
  useEffect(() => {
    abort.current?.abort();
    setBusy(false);
    if (route.page === "session") loadHistory(route.id);
    else {
      setItems([]);
      setModel(undefined);
    }
    if (route.page === "new") setNewCwd(route.cwd || "");
    setView(route.page === "session" || route.page === "new" ? viewOf() : "chat");
  }, [route, loadHistory]);

  // coming back from the terminal: the TUI may have added turns
  useEffect(() => {
    refreshInfo();
    if (view === "chat" && sessionId) loadHistory(sessionId);
  }, [view]); // eslint-disable-line react-hooks/exhaustive-deps
}

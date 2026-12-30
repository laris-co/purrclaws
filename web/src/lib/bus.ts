// The server's event bus (GET /api/events) in this page: ONE stream, shared by every hook that listens. Opened on the
// first listener, closed with the last. After a reconnect every listener hears { type: "reconnected" }: whatever changed
// while the stream was down is fetched again.
//
// It is a WebSocket: without TLS (http://localhost) a browser opens six connections to one server at most, for all its
// tabs together, and a stream of events per tab left no room for the chats: the fourth one at the same time waited until
// another had ended. A server or a proxy that does not take the WebSocket gets the EventSource it was before.
import type { BusEvent, BusEventType } from "../../../server/core/bus";
import { apiUrl, backend, wsUrl } from "./host";

export type { BusEvent, BusEventType };
/** what a listener hears: a server event, or that the stream came back after a gap */
export type BusMessage = BusEvent | { type: "reconnected" };
export type BusHandler = (e: BusMessage) => void;

const handlers = new Set<BusHandler>();
let socket: WebSocket | null = null;
let source: EventSource | null = null;
let again: ReturnType<typeof setTimeout> | undefined;
let hellos = 0;
let spoke = false; // the WebSocket works here
let plain = false; // it does not
let waits = 0; // reconnects in a row that failed

function hear(data: string) {
  let e: BusEvent | { type: "hello" };
  try {
    e = JSON.parse(data);
  } catch {
    return;
  }
  if (e.type === "hello") {
    spoke ||= !source;
    waits = 0;
    if (hellos++ > 0) for (const h of [...handlers]) h({ type: "reconnected" });
    return;
  }
  for (const h of [...handlers]) h(e);
}

function open() {
  if (socket || source || !handlers.size) return;
  if (plain || typeof WebSocket === "undefined") return openSource();
  const ws = (socket = new WebSocket(wsUrl("/api/events")));
  ws.onmessage = (m) => hear(m.data);
  ws.onclose = () => {
    if (socket !== ws) return; // closed here
    socket = null;
    // it never got as far as "hello": this way is closed, now and later
    if (!spoke) plain = true;
    // the server restarts, or this computer slept: soon again, and less often when that goes on
    again = setTimeout(open, plain ? 0 : Math.min(2000 * 2 ** waits++, 30_000));
  };
}

function openSource() {
  if (typeof EventSource === "undefined") return;
  source = new EventSource(apiUrl("/api/events"), { withCredentials: Boolean(backend()) });
  source.onmessage = (m) => hear(m.data);
}

function close() {
  clearTimeout(again);
  const ws = socket;
  socket = null;
  ws?.close();
  source?.close();
  source = null;
  hellos = 0;
}

/** listen to the events of these types (and to reconnects); returns the function that stops it */
export function onBus(types: readonly BusEventType[], h: BusHandler): () => void {
  const want = new Set<string>(types);
  const one: BusHandler = (e) => (e.type === "reconnected" || want.has(e.type)) && h(e);
  handlers.add(one);
  open();
  return () => {
    handlers.delete(one);
    if (!handlers.size) close();
  };
}

// One open room: polls it, scrolls to the newest message, sends yours; Classic draws it here, the newer looks in
// SiteRoomView.
import { said } from "../lib/errors";
import { useCallback, useEffect, useRef, useState } from "react";
import { useLive } from "../lib/data";
import type { BusEventType } from "../lib/bus";
import { getWaitingInfo, type WsBot } from "../lib/api";
import { markdown } from "../lib/util";
import { type RoomFull } from "./types";
import { SiteRoomView } from "./SiteRoomView";
import { t } from "../lib/i18n";

export const Markdown = ({ text }: { text: string }) => <div className="md [overflow-wrap:anywhere]" dangerouslySetInnerHTML={{ __html: markdown(text, { breaks: true }) }} />;

export const when = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

const EVENTS: BusEventType[] = ["rooms.changed"];
const ASKS: BusEventType[] = ["approvals.changed", "rooms.changed"];
export type Asking = Awaited<ReturnType<typeof getWaitingInfo>>[number];

export function RoomView({ roomId, bots, onChange }: { roomId: string; bots: WsBot[]; onChange: () => void }) {
  const [room, setRoom] = useState<RoomFull | null>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const end = useRef<HTMLDivElement>(null);
  const count = useRef(0);
  const load = useCallback(async () => {
    const r = await fetch(`/api/rooms/${roomId}`);
    if (r.ok) setRoom(await r.json());
    else setError(t("room not found"));
  }, [roomId]);
  // fetched again when the server's bus says it changed (lib/data.ts useLive), on focus, and on a slow safety poll
  useLive(EVENTS, () => void load(), { key: roomId, match: (e) => e.type !== "rooms.changed" || !e.room || e.room === roomId });
  // The member that answers now may ask before a tool (Ask me). Its card is here, to answer in the room: it used to be
  // only in the member's own session and behind the bell, and the room said "is answering" until the question ran out.
  const [waiting, setWaiting] = useState<Asking[]>([]);
  const at = room?.busy ? bots.find((b) => b.id === room.busy)?.cwd : undefined;
  useLive(ASKS, () => void getWaitingInfo().then(setWaiting).catch(() => {}), { key: `${roomId} ${at ?? ""}`, enabled: Boolean(at) });
  const session = room?.busy ? room.sessions[room.busy] : undefined; // known from its second answer in this room on
  const asking = at ? waiting.filter((a) => (session ? a.session === session : a.cwd === at)) : [];
  useEffect(() => {
    const rows = (room?.messages.length ?? 0) + asking.length;
    if (room && rows !== count.current) {
      count.current = rows;
      end.current?.scrollIntoView({ block: "end" });
    }
  }, [room, asking.length]);
  const send = async () => {
    const trimmed = text.trim();
    if (!trimmed) return;
    setText("");
    const r = await fetch(`/api/rooms/${roomId}/messages`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ text: trimmed }) });
    if (!r.ok) setError(said((await r.json()).error ?? t("HTTP @status", { "@status": r.status })));
    void load();
    onChange();
  };
  if (!room) return <div className="grid flex-1 place-items-center text-soft">{error ?? "…"}</div>;
  const members = room.members.map((m) => bots.find((b) => b.id === m)).filter((b): b is WsBot => Boolean(b));
  const busy = room.busy ? bots.find((b) => b.id === room.busy) : null;
  return <SiteRoomView room={room} members={members} busy={busy} asking={asking} bots={bots} text={text} setText={setText} error={error} send={send} end={end} />;
}

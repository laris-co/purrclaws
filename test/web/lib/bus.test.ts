// The page's one stream of server events: a WebSocket, an EventSource where that does not get through, and every listener
// told when the stream came back.
import { afterEach, beforeEach, expect, test } from "bun:test";

type Fake = { url: string; onmessage?: (m: { data: string }) => void; onclose?: () => void; close(): void; closed: boolean };
const made: { sockets: Fake[]; sources: Fake[] } = { sockets: [], sources: [] };
const fake = (list: Fake[]) =>
  class {
    closed = false;
    onmessage?: (m: { data: string }) => void;
    onclose?: () => void;
    constructor(public url: string) {
      list.push(this);
    }
    close() {
      this.closed = true;
      this.onclose?.();
    }
  };
const real = { WebSocket: globalThis.WebSocket, EventSource: globalThis.EventSource, location: Object.getOwnPropertyDescriptor(globalThis, "location") };
beforeEach(() => {
  made.sockets.length = made.sources.length = 0;
  Object.assign(globalThis, { WebSocket: fake(made.sockets), EventSource: fake(made.sources) });
  Object.defineProperty(globalThis, "location", { value: { origin: "http://localhost:4747", href: "http://localhost:4747/" }, configurable: true, writable: true });
});
afterEach(() => {
  Object.assign(globalThis, { WebSocket: real.WebSocket, EventSource: real.EventSource });
  if (real.location) Object.defineProperty(globalThis, "location", real.location);
  else delete (globalThis as { location?: unknown }).location;
});
const fresh = async () => (await import(`../../../web/src/lib/bus.ts?${Math.random()}`)) as typeof import("../../../web/src/lib/bus");
const say = (f: Fake, e: object) => f.onmessage?.({ data: JSON.stringify(e) });

test("one WebSocket for all listeners, closed with the last", async () => {
  const { onBus } = await fresh();
  const heard: string[] = [];
  const a = onBus(["tasks.changed"], (e) => heard.push(`a ${e.type}`));
  const b = onBus(["rooms.changed"], (e) => heard.push(`b ${e.type}`));
  expect([made.sockets.length, made.sources.length]).toEqual([1, 0]);
  say(made.sockets[0], { type: "hello" });
  say(made.sockets[0], { type: "tasks.changed" });
  say(made.sockets[0], { type: "rooms.changed" });
  expect(heard).toEqual(["a tasks.changed", "b rooms.changed"]);
  // the server dropped events for this page, or restarted: read everything again
  say(made.sockets[0], { type: "hello" });
  expect(heard.slice(2)).toEqual(["a reconnected", "b reconnected"]);
  a();
  expect(made.sockets[0].closed).toBe(false);
  b();
  expect(made.sockets[0].closed).toBe(true);
});

test("a WebSocket that never says hello gives way to an EventSource", async () => {
  const { onBus } = await fresh();
  const heard: string[] = [];
  const off = onBus(["tasks.changed"], (e) => heard.push(e.type));
  made.sockets[0].onclose?.();
  await Bun.sleep(5);
  expect([made.sockets.length, made.sources.length]).toEqual([1, 1]);
  say(made.sources[0], { type: "hello" });
  say(made.sources[0], { type: "tasks.changed" });
  expect(heard).toEqual(["tasks.changed"]);
  off();
  expect(made.sources[0].closed).toBe(true);
});

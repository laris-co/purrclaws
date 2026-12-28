// Reading a transcript that may be huge. A Claude Code session that lives for weeks passes 2 GB, and then a read of the
// whole file fails: readFileSync throws ENOMEM, and the SDK's getSessionMessages() never comes back (2.2 GB, Bun 1.4.5,
// SDK 0.3.309, 2026-12-28: one core busy, 11 GB of memory after 25 s, no answer). That is how the live server stood
// still on 2026-12-26. So nothing here reads more of a file than it was told to, and what is wanted is at the end.
import { closeSync, fstatSync, openSync, readSync, statSync } from "node:fs";
import { getSessionMessages, type SessionMessage, type SessionStore, type SessionStoreEntry } from "@anthropic-ai/claude-agent-sdk";
import { dlog } from "../core/debug";

/** up to this size the SDK reads the whole transcript, as always (a 513 MB one took it 3 s) */
export const WHOLE_MAX = 512 * 1024 * 1024;
/** of a larger one, only this much of its end is read */
export const TAIL_BYTES = 64 * 1024 * 1024;

const NEWLINE = 10;

/**
 * The newest line of a file that `pick` answers for, read backwards in windows: one window for most files. At most
 * `max` bytes are read; null when nothing was found in them, or the file cannot be read.
 */
export function lastLine<T>(file: string, pick: (line: string) => T | null, max: number, window = 1024 * 1024): T | null {
  let fd: number;
  try {
    fd = openSync(file, "r");
  } catch {
    return null;
  }
  try {
    let end = fstatSync(fd).size;
    const stop = Math.max(0, end - max);
    let rest: Buffer[] = []; // the end of a line whose start is in an earlier window
    while (end > stop) {
      const start = Math.max(stop, end - window);
      const buf = Buffer.alloc(end - start);
      const got = readSync(fd, buf, 0, buf.length, start);
      if (got < buf.length) return null; // the file got shorter meanwhile
      end = start;
      let to = buf.length;
      for (let nl = buf.lastIndexOf(NEWLINE); nl !== -1; nl = nl > 0 ? buf.lastIndexOf(NEWLINE, nl - 1) : -1) {
        const found = pick(Buffer.concat([buf.subarray(nl + 1, to), ...rest]).toString("utf8"));
        if (found !== null) return found;
        rest = [];
        to = nl;
      }
      rest.unshift(buf.subarray(0, to));
    }
    // the first line has no newline before it; a line cut by `max` is not whole, so it is not asked
    return stop === 0 ? pick(Buffer.concat(rest).toString("utf8")) : null;
  } catch {
    return null;
  } finally {
    closeSync(fd);
  }
}

/** the whole lines in the last `bytes` of a file, parsed; a line that is not JSON is left out */
export function tailEntries(file: string, bytes: number): SessionStoreEntry[] {
  const fd = openSync(file, "r");
  try {
    const size = fstatSync(fd).size;
    const start = Math.max(0, size - bytes);
    const buf = Buffer.alloc(size - start);
    const got = readSync(fd, buf, 0, buf.length, start);
    const from = start === 0 ? 0 : buf.indexOf(NEWLINE) + 1;
    if (start > 0 && from === 0) return []; // one line longer than all of it
    return buf.subarray(from, got).toString("utf8").split("\n").flatMap((l) => {
      try {
        return l.trim() ? [JSON.parse(l) as SessionStoreEntry] : [];
      } catch {
        return [];
      }
    });
  } finally {
    closeSync(fd);
  }
}

/**
 * A session's messages, as the SDK's getSessionMessages() gives them. Of a transcript over `wholeMax` bytes only the
 * newest `tail` bytes count: the SDK gets them through a store, so it follows the conversation by its own rules.
 */
export async function sessionMessages(id: string, file: string | null, dir?: string, wholeMax = WHOLE_MAX, tail = TAIL_BYTES): Promise<SessionMessage[]> {
  const size = file ? (statSync(file, { throwIfNoEntry: false })?.size ?? 0) : 0;
  if (!file || size <= wholeMax) return getSessionMessages(id, dir ? { dir } : undefined);
  dlog("transcript.tail", id, { size, read: tail });
  const store: SessionStore = { append: async () => {}, load: async () => tailEntries(file, tail) };
  return getSessionMessages(id, { ...(dir ? { dir } : {}), sessionStore: store });
}

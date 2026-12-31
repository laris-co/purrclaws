// Which programs of a test run still live (scripts/steady.ts). Linux: it looks into /proc.
import { readdirSync, readFileSync, readlinkSync } from "node:fs";

const read = (f: () => string) => {
  try {
    return f();
  } catch {
    return "";
  }
};
/** the session a process is in: the 4th field after the name, which may hold spaces and brackets itself */
const sessionOf = (pid: string) => Number(read(() => readFileSync(`/proc/${pid}/stat`, "utf8")).split(") ").at(-1)!.split(" ")[3]);

/** Programs of a run that still live: they have its variable, stand in its temporary folder, or are still in the session
 *  of a program the run started. One that made a session of its own, with no variables and in another folder, is not
 *  seen: `ps` before and after shows that one. */
export function left(tmp: string, mark: string, sessions: Set<number>): string[] {
  return readdirSync("/proc")
    .filter((p) => /^\d+$/.test(p) && Number(p) !== process.pid)
    .filter((p) => sessions.has(sessionOf(p)) || read(() => readFileSync(`/proc/${p}/environ`, "utf8")).includes(mark) || read(() => readlinkSync(`/proc/${p}/cwd`)).startsWith(tmp))
    .map((p) => read(() => readFileSync(`/proc/${p}/cmdline`, "utf8")).replaceAll("\0", " ").trim())
    .filter(Boolean);
}
/** end everything that is still in a session */
left.stop = (session: number) => {
  for (const p of readdirSync("/proc").filter((p) => /^\d+$/.test(p) && sessionOf(p) === session))
    try {
      process.kill(Number(p), "SIGKILL");
    } catch {}
};

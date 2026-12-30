// For tests: wait for the thing itself, never for a time in which it "should" have happened. A machine that builds four
// things at once can stand still for seconds, and a test that sleeps and then looks fails there with nothing broken.
// A test file that waits sets setDefaultTimeout(60_000) at its top: bun's own limit of 5 s would come first.

/** So long may take what only has to happen. It is reached when something is broken. */
export const LONG = 30_000;

/** Look until it is there (anything true); `what` is named when it never comes. */
export async function until<T>(what: string, look: () => T | Promise<T>): Promise<Exclude<T, false | 0 | "" | null | undefined>> {
  for (const end = performance.now() + LONG; ; await Bun.sleep(20)) {
    // the clock first: after a standstill it looks once more before it gives up
    const last = performance.now() >= end;
    const v = await look();
    if (v) return v as Exclude<T, false | 0 | "" | null | undefined>;
    if (last) throw new Error(`it never came: ${what}`);
  }
}

/** A port that nobody has: the system names one. */
export function freePort(): number {
  const s = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
  const { port } = s;
  s.stop(true);
  return port!;
}

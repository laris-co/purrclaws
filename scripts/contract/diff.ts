// The differences between the recorded answer and the one that came, in words a person reads: where, what was recorded,
// what came. The order of an object's keys does not count, the order of a list does. Rows of a list are matched by what
// they are (their id, session, route ...), so one missing row is one line and not a change in every row after it.
export type Difference = { at: string; was?: unknown; now?: unknown; say?: string };

const KEYS = ["sessionId", "id", "trace", "uuid", "route", "session", "login", "path", "key", "name", "what", "bot"];
const isObject = (v: unknown): v is Record<string, unknown> => Boolean(v) && typeof v === "object" && !Array.isArray(v);
const step = (at: string, k: string) => (/^[\w-]+$/.test(k) ? (at ? `${at}.${k}` : k) : `${at}[${JSON.stringify(k)}]`);

/** the key that tells the rows of both lists apart, if there is one */
function rowKey(a: unknown[], b: unknown[]): string | null {
  const all = [...a, ...b];
  if (!all.length || !all.every(isObject)) return null;
  const different = (rows: unknown[], k: string) => new Set(rows.map((r) => (r as Record<string, unknown>)[k])).size === rows.length;
  return KEYS.find((k) => all.every((r) => typeof (r as Record<string, unknown>)[k] === "string") && different(a, k) && different(b, k)) ?? null;
}

export function compare(was: unknown, now: unknown, at = ""): Difference[] {
  if (Object.is(was, now)) return [];
  // a fraction may be rounded another way in its last digits; a whole number, a time in ms for one, is exact
  if (typeof was === "number" && typeof now === "number" && Math.abs(was - now) <= Math.min(1e-6, Math.abs(was) * 1e-9)) return [];
  if (Array.isArray(was) && Array.isArray(now)) return compareLists(was, now, at);
  if (isObject(was) && isObject(now))
    return [...new Set([...Object.keys(was), ...Object.keys(now)])].flatMap((k) =>
      k in was ? (k in now ? compare(was[k], now[k], step(at, k)) : [{ at: step(at, k), was: was[k] }]) : [{ at: step(at, k), now: now[k] }],
    );
  return [{ at, was, now }];
}

type Pair = [was: number | null, now: number | null];
const typeOf = (v: unknown) => (isObject(v) && typeof v.type === "string" ? v.type : null);
/** which row of a list without ids belongs to which, so that one row more does not move all the others: rows that are the
 *  same, then events of one type; what is left between two of those in the order it stands */
function beside(was: unknown[], now: unknown[]): Pair[] {
  const [n, m] = [was.length, now.length], out: Pair[] = [];
  const left = (i0: number, i1: number, j0: number, j1: number) => {
    // events of different types are no pair: one is gone, the other is new
    const pair = (i: number, j: number) => i < i1 && j < j1 && !(typeOf(was[i]) && typeOf(now[j]));
    let [i, j] = [i0, j0];
    while (i < i1 || j < j1) out.push(pair(i, j) ? [i++, j++] : i < i1 ? [i++, null] : [null, j++]);
  };
  if (n * m > 250_000) return left(0, n, 0, m), out;
  const worth = was.map((a) => now.map((b) => (!compare(a, b).length ? 3 : typeOf(a) !== null && typeOf(a) === typeOf(b) ? 1 : 0)));
  // the best that rows from i and j on can do
  const best = Array.from({ length: n + 1 }, () => new Array<number>(m + 1).fill(0));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) best[i][j] = Math.max(best[i + 1][j], best[i][j + 1], worth[i][j] ? best[i + 1][j + 1] + worth[i][j] : 0);
  let [i, j, i0, j0] = [0, 0, 0, 0];
  while (i < n && j < m)
    if (worth[i][j] && best[i][j] === best[i + 1][j + 1] + worth[i][j]) left(i0, i, j0, j), out.push([i++, j++]), ([i0, j0] = [i, j]);
    else if (best[i][j] === best[i + 1][j]) i++;
    else j++;
  left(i0, n, j0, m);
  return out;
}
function compareLists(was: unknown[], now: unknown[], at: string): Difference[] {
  const key = rowKey(was, now);
  if (!key) {
    // a few rows more or less are told one by one, below; of many it is good to know how many
    const out: Difference[] = Math.abs(was.length - now.length) > 3 ? [{ at, say: `${was.length} in the list, ${now.length} came` }] : [];
    for (const [i, j] of beside(was, now)) out.push(...(j === null ? [{ at: `${at}[${i}]`, was: was[i!] }] : i === null ? [{ at: `${at}[${j}]`, now: now[j] }] : compare(was[i], now[j], `${at}[${i}]`)));
    return out;
  }
  const id = (r: unknown) => (r as Record<string, string>)[key];
  const inNow = new Map(now.map((r) => [id(r), r])), inWas = new Set(was.map(id));
  const name = (r: unknown) => `${at}[${key}=${id(r)}]`;
  const out: Difference[] = [];
  for (const r of was) out.push(...(inNow.has(id(r)) ? compare(r, inNow.get(id(r)), name(r)) : [{ at: name(r), was: r }]));
  for (const r of now) if (!inWas.has(id(r))) out.push({ at: name(r), now: r });
  const common = (rows: unknown[], other: Set<string>) => rows.map(id).filter((x) => other.has(x));
  const a = common(was, new Set(inNow.keys())), b = common(now, inWas);
  if (a.join("\n") !== b.join("\n")) out.push({ at, say: `another order: ${b.join(", ")}`, was: a.join(", ") });
  return out;
}

const one = (v: unknown, max: number) => {
  const s = typeof v === "string" ? JSON.stringify(v) : (JSON.stringify(v) ?? "nothing");
  return s.length > max ? `${s.slice(0, max - 1)}…` : s;
};
/** two long texts, from a little before the place where they part */
function around(a: string, b: string, max: number): [string, string] {
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  if (i < 40) return [a, b];
  const cut = (s: string) => `…${s.slice(i - 20)}`;
  return a.length > max || b.length > max ? [cut(a), cut(b)] : [a, b];
}

/** a difference as lines of text; `paint` colours the minus and the plus line */
export function lines(d: Difference, paint: { was: (s: string) => string; now: (s: string) => string; at: (s: string) => string }, max = 150): string[] {
  const where = paint.at(d.at || "the answer");
  if (d.say) return [...(d.at ? `${where}: ${d.say}` : d.say).split("\n"), ...(d.was !== undefined ? [paint.was(`- ${one(d.was, max)}`)] : [])];
  if (!("now" in d)) return [`${where} is missing`, paint.was(`- ${one(d.was, max)}`)];
  if (!("was" in d)) return [`${where} is new`, paint.now(`+ ${one(d.now, max)}`)];
  const [was, now] = typeof d.was === "string" && typeof d.now === "string" ? around(d.was, d.now, max) : [d.was, d.now];
  return [where, paint.was(`- ${one(was, max)}`), paint.now(`+ ${one(now, max)}`)];
}

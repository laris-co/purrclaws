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
  if (typeof was === "number" && typeof now === "number" && Math.abs(was - now) <= Math.abs(was) * 1e-9) return [];
  if (Array.isArray(was) && Array.isArray(now)) return compareLists(was, now, at);
  if (isObject(was) && isObject(now))
    return [...new Set([...Object.keys(was), ...Object.keys(now)])].flatMap((k) =>
      k in was ? (k in now ? compare(was[k], now[k], step(at, k)) : [{ at: step(at, k), was: was[k] }]) : [{ at: step(at, k), now: now[k] }],
    );
  return [{ at, was, now }];
}

function compareLists(was: unknown[], now: unknown[], at: string): Difference[] {
  const key = rowKey(was, now);
  if (!key) {
    const out: Difference[] = was.length === now.length ? [] : [{ at, say: `${was.length} in the list, ${now.length} came` }];
    for (let i = 0; i < Math.max(was.length, now.length); i++) out.push(...(i < was.length ? (i < now.length ? compare(was[i], now[i], `${at}[${i}]`) : [{ at: `${at}[${i}]`, was: was[i] }]) : [{ at: `${at}[${i}]`, now: now[i] }]));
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

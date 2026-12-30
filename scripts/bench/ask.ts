// Asks one address again and again, `many` at once, for so many seconds; what it took goes to stdout as JSON.
// A process of its own (several of them for many at once), so the asking does not measure itself:
//   bun scripts/bench/ask.ts <url> <many> <ms> [<method> <body>]
import { drain } from "./server";

const [url, many, ms, method = "GET", body] = process.argv.slice(2) as [string, string, string, string?, string?];
const took: number[] = [], bad: Record<string, number> = {};
let bytes = 0;
const until = performance.now() + Number(ms);
await Promise.all(Array.from({ length: Number(many) }, async () => {
  while (performance.now() < until) {
    const t = performance.now();
    try {
      const r = await fetch(url, { method, ...(body ? { body, headers: { "content-type": "application/json" } } : {}), signal: AbortSignal.timeout(60_000) });
      bytes += await drain(r);
      if (!r.ok) bad[r.status] = (bad[r.status] ?? 0) + 1;
    } catch (e) {
      const n = (e as Error).name;
      bad[n] = (bad[n] ?? 0) + 1;
    }
    took.push(performance.now() - t);
  }
}));
console.log(JSON.stringify({ took: took.map((x) => Math.round(x * 1000) / 1000), bad, bytes }));

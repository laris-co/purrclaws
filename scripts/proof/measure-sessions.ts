// How long the session routes take on this server (make-sessions.ts many 5000, huge 300 made what is read).
//   bun scripts/proof/measure-sessions.ts
const base = process.env.BASE ?? "http://127.0.0.1:4747";
const median = (xs: number[]) => xs.sort((a, b) => a - b)[Math.floor(xs.length / 2)]!;
async function time(what: string, path: string, headers: Record<string, string> = {}, times = 15, post = false) {
  const all: number[] = [];
  let bytes = 0, status = 0;
  for (let i = 0; i < times; i++) {
    const t = performance.now();
    const r = await fetch(base + path, { headers, ...(post ? { method: "POST", body: "{}" } : {}) });
    bytes = (await r.arrayBuffer()).byteLength;
    all.push(performance.now() - t);
    status = r.status;
  }
  const f = (n: number) => `${n.toFixed(1)} ms`.padStart(10);
  console.log(`${what.padEnd(52)} ${status} ${f(median([...all]))} ${f(Math.max(...all))} ${(bytes / 1024).toFixed(0).padStart(8)} KB`);
}
const HUGE = "/api/sessions/5e550001-0003-4000-8000-000000000001", ONE = "/api/sessions/5e550007-0002-4000-8000-000000000007";
const etag = async (p: string) => (await fetch(base + p)).headers.get("etag")!;

console.log(`${"".padEnd(56)}    middle    slowest     answer`);
await time("first list after the start", "/api/sessions", {}, 1);
await time("the list, 50 rows", "/api/sessions");
await time("the list, all rows", "/api/sessions?limit=10000");
await time("the Sessions page's table, 1000 rows", "/api/sessions/table");
await time("the table, everything looked at again", "/api/sessions/table?refresh=1");
await time("one folder's list (84 sessions)", "/api/sessions?dir=/srv/made-up/project-7&limit=5");
await time("one session's folder and title", `${ONE}/meta`);
await time("300 MB talk, opened the first time", HUGE, {}, 1);
await time("300 MB talk, unchanged (304)", HUGE, { "if-none-match": await etag(HUGE) });
await time("a talk of 40 messages", ONE);
await time("the same, unchanged (304)", ONE, { "if-none-match": await etag(ONE) });
const t = performance.now();
const lists = await Promise.all(Array.from({ length: 100 }, () => fetch(`${base}/api/sessions`).then((r) => r.arrayBuffer())));
console.log(`${`${lists.length} lists asked at once`.padEnd(52)}     ${(performance.now() - t).toFixed(1).padStart(7)} ms for all`);

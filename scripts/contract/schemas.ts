// Write docs/contract/schemas.json: what each route of the Bun server accepts (params, query, body, how it reads a
// body), taken from the running app's own route table. The Rust server checks requests against this file, so both
// refuse the same requests with the same words.   PURRBOT_PORT=0 bun scripts/contract/schemas.ts <out.json>
export {}; // a module: it awaits below
const out = process.argv[2] ?? "docs/contract/schemas.json";
const { app } = await import("../../server/app");
type Any = Record<string, any>;
const a = app as unknown as Any;
const models: Any = { ...(a.definitions?.type ?? {}), ...(a["~ext"]?.models ?? {}), ...(a.models ?? {}) };
const plain = (s: unknown): unknown => {
  if (s === undefined || s === null) return undefined;
  if (typeof s === "string") {
    const m = models[s];
    if (!m) throw new Error(`no model "${s}" (have ${Object.keys(models).slice(0, 5).join(", ")} ...)`);
    return plain(m);
  }
  return JSON.parse(JSON.stringify(s));
};
const rows: Any = {};
const routes = (a.routes as Any[]) ?? [];
if (process.env.PEEK) {
  const r = routes.find((x) => x.path === "/api/turn" && x.method === "POST");
  console.log("route keys", Object.keys(r ?? {}), "hooks", Object.keys(r?.hooks ?? r?.hook ?? {}));
  console.log("app keys", Object.keys(a).slice(0, 60), "models", Object.keys(models).length);
  console.log(JSON.stringify(r?.hooks?.body ?? r?.hook?.body)?.slice(0, 300));
  process.exit(0);
}
for (const r of routes) {
  if (r.method === "HEAD" || r.method === "OPTIONS" || r.path === "/*" || r.path === "/api/*") continue;
  const h: Any = r.hooks ?? r.hook ?? {};
  const row: Any = {};
  for (const k of ["params", "query", "body", "headers"] as const) {
    const s = plain(h[k]);
    if (s) row[k] = s;
  }
  const parse = Array.isArray(h.parse) ? h.parse.map((p: unknown) => (typeof p === "string" ? p : ((p as Any)?.fn ?? "fn"))).filter((p: unknown) => typeof p === "string") : typeof h.parse === "string" ? [h.parse] : [];
  if (parse.length) row.parse = parse[parse.length - 1];
  rows[`${r.method} ${r.path}`] = row;
}
// what only the Rust server has: this app cannot say it, and without a row its body would go unchecked
rows["POST /api/brain/build/stop"] = {
  body: { type: "object", properties: { cwd: rows["GET /api/brain"].query.properties.cwd }, required: [] },
  parse: "strict400",
};
rows["GET /api/sessions/:id/tail"] = {
  query: { type: "object", properties: { last: { description: "messages at most, the newest ones (default 25, at most 2000)", examples: [25], type: "number" } }, required: [] },
};
const sorted = Object.fromEntries(Object.entries(rows).sort(([x], [y]) => x.split(" ")[1].localeCompare(y.split(" ")[1]) || x.localeCompare(y)));
await Bun.write(out, JSON.stringify(sorted, null, 1) + "\n");
console.log(`${Object.keys(sorted).length} routes, ${Object.values(sorted).filter((r: any) => r.body).length} with a body schema -> ${out}`);
process.exit(0);

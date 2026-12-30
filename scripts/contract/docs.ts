// The two tables of docs/contract/README.md, written from the cases and the routes so they cannot be out of date:
// `record` writes them, `bun scripts/contract docs` does only that.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { groups } from "./cases/index";
import { DOCS } from "./paths";
import { routeOf, routes } from "./routes";

const README = join(DOCS, "README.md");
/** how many cases of each group ask a route (a row of a table is one) */
function asked(): Map<string, Map<string, number>> {
  const out = new Map<string, Map<string, number>>();
  for (const g of groups)
    for (const c of g.cases)
      for (const r of c.kind === "one" ? [routeOf(c.method, c.path)] : c.kind === "table" ? c.rows.map(([m, p]) => routeOf(m, p)) : c.routes) {
        const by = out.get(r) ?? out.set(r, new Map()).get(r)!;
        by.set(g.name, (by.get(g.name) ?? 0) + 1);
      }
  return out;
}
const rowsOf = (g: (typeof groups)[number]) => g.cases.reduce((n, c) => n + (c.kind === "table" ? c.rows.length : 1), 0);

function groupTable(): string {
  const all = groups.reduce((n, g) => n + rowsOf(g), 0);
  return ["| group | what | issue | cases |", "|---|---|---|--:|", ...groups.map((g) => `| \`${g.name}\` | ${g.title} | ${g.issues.map((n) => `#${n}`).join(", ")} | ${rowsOf(g)} |`), `| | **all ${groups.length} groups** | | **${all}** |`].join("\n");
}
function routeTable(): string {
  const by = asked();
  const line = (r: (typeof list)[number]) => {
    const [method, path] = r.route.split(" ");
    const own = [...(by.get(r.route) ?? [])].filter(([g]) => g !== "roles" || r.route === "GET /api/roles").sort((a, b) => b[1] - a[1]);
    return `| ${method === "*" ? "any" : method} | \`${path}\` | ${r.role} | [${r.file.replace("server/", "")}](../../${r.file}) | ${own.map(([g, n]) => `${g} ${n}`).join(", ") || "only who may call it"} |`;
  };
  const list = [...routes()].sort((a, b) => a.route.split(" ")[1].localeCompare(b.route.split(" ")[1]) || a.route.localeCompare(b.route));
  return ["| method | path | role | defined in `server/` | asked in (cases) |", "|---|---|---|---|---|", ...list.map(line)].join("\n");
}

export function writeTables() {
  const had = readFileSync(README, "utf8");
  const put = (s: string, name: string, table: string) => s.replace(new RegExp(`(<!-- ${name} -->\\n)[\\s\\S]*?(<!-- end -->)`), (_all, a, b) => `${a}\n${table}\n\n${b}`);
  const now = put(put(had, "groups", groupTable()), "routes", routeTable());
  if (now !== had) writeFileSync(README, now), console.log("wrote docs/contract/README.md");
}

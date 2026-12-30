// Prints what GET /api/sessions/:id/health says of sessions, for a picture (scripts/proof/text.sh):
//   bun scripts/proof/health.ts <session>=<what was done to it> ...
const colour = { ok: "\x1b[32m", warn: "\x1b[33m", bad: "\x1b[31m" } as Record<string, string>;
type Check = { key: string; level: string; text: string; from: string; proof: string; at?: string };
for (const arg of process.argv.slice(2)) {
  const [id, ...what] = arg.split("=");
  const h = (await (await fetch(`${process.env.BASE ?? "http://127.0.0.1:4747"}/api/sessions/${id}/health`)).json()) as { level: string; checks: Check[]; pane?: string };
  console.log(`# ${what.join("=")}${h.pane ? ` · herdr ${h.pane}` : ""}`);
  for (const c of h.checks) {
    console.log(`${colour[c.level]}${c.level.padEnd(5)}\x1b[0m\x1b[1m${c.key.padEnd(9)}\x1b[0m${c.text}`);
    if (c.level !== "ok") console.log(`\x1b[90m              ${c.from}: ${c.proof}${c.at ? ` · ${c.at}` : ""}\x1b[0m`);
  }
  console.log("");
}

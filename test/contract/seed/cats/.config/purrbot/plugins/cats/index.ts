// An engine plugin of the test home: this process says that it is there and which models it has; acp.ts runs the turns.
const say = (o: unknown) => process.stdout.write(JSON.stringify(o) + "\n");
say({ type: "status", state: "on", summary: "nine lives" });
let buf = "";
for await (const c of Bun.stdin.stream()) {
  buf += new TextDecoder().decode(c);
  for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
    const m = JSON.parse(buf.slice(0, i));
    buf = buf.slice(i + 1);
    if (m.type === "stop") process.exit(0);
    if (m.type === "call") say(m.method === "engine/models" ? { type: "result", id: m.id, ok: true, value: [{ value: "cats/tabby", displayName: "Tabby", description: "sleeps a lot" }, { value: "cats/black" }, { displayName: "no value: left out" }] } : { type: "result", id: m.id, ok: false, error: `no method ${m.method}` });
  }
}

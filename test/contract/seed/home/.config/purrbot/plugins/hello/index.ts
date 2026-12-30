// A purrbot plugin with no library: JSON lines on stdin and stdout, as plugins/README.md describes them.
const settings = JSON.parse(process.env.PURRBOT_PLUGIN_SETTINGS || "{}");
const say = (o: unknown) => process.stdout.write(JSON.stringify(o) + "\n");
const secret = process.env.PURRBOT_SECRET_SECRET;
say({ type: "status", state: "on", summary: `ready to say ${settings.greeting ?? "Hello"}`, facts: [{ label: "Secret", value: secret ? "got one" : "none" }], actions: ["greet", "break"] });
say({ type: "log", line: "started" });
let buf = "";
for await (const c of Bun.stdin.stream()) {
  buf += new TextDecoder().decode(c);
  for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
    const m = JSON.parse(buf.slice(0, i));
    buf = buf.slice(i + 1);
    if (m.type === "stop") process.exit(0);
    if (m.type === "action") say({ type: "result", id: m.id, ok: m.action === "greet", message: m.action === "greet" ? `${settings.greeting ?? "Hello"} from the plugin` : "told to fail" });
    if (m.type === "call") say({ type: "result", id: m.id, ok: false, error: `no method ${m.method}` });
  }
}

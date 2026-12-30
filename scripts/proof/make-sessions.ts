// Made-up sessions for a server to show and to be measured with, in the format turns are kept in
// (~/.purrbot/projects/<folder>/<session>.jsonl).
//
//   bun scripts/proof/make-sessions.ts show              a few talks a person could have had, with their folders and origins
//   bun scripts/proof/make-sessions.ts many 5000         that many talks of 40 messages in 60 folders
//   bun scripts/proof/make-sessions.ts huge 300          one talk of 300 MB
import { appendFileSync, closeSync, mkdirSync, openSync, utimesSync, writeFileSync, writeSync, existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const [what = "show", n = "0"] = process.argv.slice(2);
const home = homedir();
const MIN = 60_000, HOUR = 60 * MIN;
const now = Date.now();
const id = (k: number, kind = "0000") => `5e55${k.toString(16).padStart(4, "0")}-${kind}-4000-8000-${k.toString(16).padStart(12, "0")}`;

type Say = [who: "user" | "assistant", content: unknown[]];
const text = (t: string) => ({ type: "text", text: t });
const line = (o: unknown) => JSON.stringify(o) + "\n";
const message = ([role, content]: Say, at: number, k: number) =>
  line({ type: role, uuid: id(k, "4444"), at, message: { role, content, ...(role === "assistant" ? { model: "zai/glm-5.4" } : {}) } });
function place(cwd: string, sid: string) {
  const dir = join(home, ".purrbot/projects", cwd.replace(/[^A-Za-z0-9]/g, "-"));
  mkdirSync(dir, { recursive: true });
  return join(dir, `${sid}.jsonl`);
}
const head = (engine: string, session: string, cwd: string, at: number) => line({ type: "engine-session", engine, session, cwd, at });

function show() {
  const code = join(home, "Code/github.com/demo-org");
  const origins: Record<string, unknown> = {};
  const talks: [cwd: string, engine: string, minutesAgo: number, title: string | null, by: { origin: string; via?: string; by?: string } | null, ...says: Say[]][] = [
    [`${code}/flower-shop`, "thclaws", 4, null, { origin: "human", via: "web", by: "local" }, ["user", [text("Make the opening hours bigger on the front page")]], ["assistant", [text("Done: they stand under the shop's name now, twice as large.")]]],
    [`${code}/flower-shop/wt/spring-sale`, "thclaws", 22, "The spring sale page", { origin: "human", via: "web", by: "local" }, ["user", [text("Start a page for the spring sale")]], ["assistant", [text("It is there, with three bunches and their prices.")]]],
    [`${code}/flower-shop/wt/old-cart`, "omp", 190, null, { origin: "agent", via: "cli" }, ["user", [text("Try the old cart once more")]], ["assistant", [text("It still loses the last item.")]]],
    [`${code}/weather-station`, "omp", 47, "Rain gauge reads twice", { origin: "human", via: "web", by: "local" }, ["user", [text("The rain gauge counts every drop twice, why?")]], ["assistant", [text("The switch bounces. I added 20 ms of quiet after each tip.")]]],
    [`${code}/weather-station`, "thclaws", 300, null, { origin: "agent", via: "room" }, ["user", [text("Report: what changed since yesterday?")]], ["assistant", [text("Two commits, both about the rain gauge.")]]],
    [`${code}/recipe-book`, "thclaws", 75, null, { origin: "human", via: "discord", by: "mali" }, ["user", [text("ช่วยแปลสูตรแกงเขียวหวานเป็นภาษาอังกฤษหน่อย")]], ["assistant", [text("เรียบร้อยค่ะ อยู่ในไฟล์ green-curry.en.md")]]],
    [`${code}/recipe-book`, "omp", 1500, "Shopping list for eight", null, ["user", [text("Turn the menu into a shopping list for eight people")]], ["assistant", [text("Twenty-three things, sorted by shelf.")]]],
  ];
  talks.forEach(([cwd, engine, ago, title, by, ...says], k) => {
    const at = now - ago * MIN, sid = id(k + 1, "0001");
    if (!cwd.endsWith("old-cart")) mkdirSync(cwd, { recursive: true });
    const f = place(cwd, sid);
    writeFileSync(f, head(engine, sid, cwd, at - 5 * MIN) + says.map((s, i) => message(s, at + i, k * 100 + i)).join("") + (title ? line({ type: "title", title, at }) : ""));
    utimesSync(f, at / 1000, at / 1000);
    if (by) origins[sid] = { ...by, at, ...(by.origin === "human" ? { human: at } : { agent: at }) };
  });
  // a long one, with tools
  const cwd = `${code}/weather-station`, sid = id(99, "0001");
  let out = head("thclaws", sid, cwd, now - 9 * HOUR);
  const files = ["gauge.py", "wind.py", "store.py", "page.html", "alarm.py"];
  for (let i = 0; i < 400; i++) {
    const f = files[i % files.length]!, call = `call_${i}`, at = now - 9 * HOUR + i * MIN;
    out += message(["user", [text(`Step ${i + 1}: look at ${f} and say what is missing there.`)]], at, 5000 + i * 4);
    out += message(["assistant", [{ type: "thinking", thinking: `The file is short, I read all of ${f}.` }, { type: "tool_use", id: call, name: "Read", input: { file_path: `${cwd}/${f}` } }]], at + 1, 5001 + i * 4);
    out += message(["user", [{ type: "tool_result", tool_use_id: call, content: [text(`# ${f}\nEVERY = ${i % 7 + 1}  # minutes\n`.repeat(12))] }]], at + 2, 5002 + i * 4);
    out += message(["assistant", [text(`**${f}** is fine but for one thing: it reads every ${i % 7 + 1} minutes and never says when a reading failed. I would add a line to the log.`)]], at + 3, 5003 + i * 4);
  }
  const f = place(cwd, sid);
  writeFileSync(f, out + line({ type: "title", title: "The whole station, file by file", at: now }));
  utimesSync(f, (now - 12 * MIN) / 1000, (now - 12 * MIN) / 1000);
  origins[sid] = { origin: "human", via: "web", by: "local", at: now, human: now - 12 * MIN };
  const data = process.env.PURRBOT_DATA_DIR || join(home, ".config/purrbot");
  mkdirSync(data, { recursive: true });
  // beside what the server has noted: written over, the chats made before lost whose they were and left the History
  const file = join(data, "origins.json");
  const had = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
  writeFileSync(file, JSON.stringify({ ...had, ...origins }, null, 2));
}

const WORDS = "the page shows a button and a list that nobody asked for but everybody wanted to see once more ".repeat(6);
function many(count: number) {
  for (let k = 0; k < count; k++) {
    const cwd = `/srv/made-up/project-${k % 60}`, sid = id(k, "0002"), at = now - k * 7 * MIN;
    let out = head(k % 3 ? "thclaws" : "omp", sid, cwd, at);
    for (let i = 0; i < 40; i++) out += message([i % 2 ? "assistant" : "user", [text(i ? WORDS : `Made-up task ${k}: look at the page`)]], at + i, i);
    const f = place(cwd, sid);
    writeFileSync(f, out);
    utimesSync(f, at / 1000, at / 1000);
  }
}
function huge(mb: number) {
  const cwd = "/srv/made-up/huge", sid = id(1, "0003");
  const f = place(cwd, sid);
  writeFileSync(f, head("thclaws", sid, cwd, now) + message(["user", [text("A talk that never ends")]], now, 0));
  const fd = openSync(f, "a");
  const some = Array.from({ length: 1000 }, (_, i) => message([i % 2 ? "assistant" : "user", [text(WORDS.repeat(2))]], now + i, i)).join("");
  for (let size = 0; size < mb * 1024 * 1024; size += some.length) writeSync(fd, some);
  closeSync(fd);
  appendFileSync(f, message(["assistant", [text("The very last words.")]], now, 1));
}

if (what === "show") show();
else if (what === "many") many(Number(n));
else if (what === "huge") huge(Number(n));
else throw new Error(`what is "${what}"? show, many <count> or huge <MB>`);

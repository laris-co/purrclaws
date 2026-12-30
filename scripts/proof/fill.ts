// Fills a fresh server with what a real one has after a week, so that no page is empty when its picture is taken
// (scripts/proof/pages.mjs). Run it inside the app's container, once, on a home of its own:
//   bun scripts/proof/fill.ts
// Made up, all of it. The chats of the team are real turns, short ones: about ten calls of the model. ENGINE=fake with
// PURRCLAWS_FAKE_ENGINE=1 on the server makes those chats scripted; the room and the task still ask the members' own
// engines, so they need a key.
import { $ } from "bun";
import { homedir } from "node:os";
import { join } from "node:path";

const base = process.env.BASE ?? "http://127.0.0.1:4747";
const engine = process.env.ENGINE; // "" = each member's own
const here = import.meta.dir;
const home = homedir();
const say = (what: string, r?: unknown) => console.log(`${what}${r === undefined ? "" : `: ${JSON.stringify(r).slice(0, 160)}`}`);
async function api<T = any>(path: string, body?: unknown, method = body === undefined ? "GET" : "POST", headers: Record<string, string> = {}): Promise<T> {
  const r = await fetch(`${base}${path}`, { method, headers: { ...(body === undefined ? {} : { "content-type": "application/json" }), ...headers }, body: body === undefined ? undefined : JSON.stringify(body) });
  const v = await r.json().catch(() => ({}));
  if (!r.ok) say(`! ${r.status} ${method} ${path}`, v);
  return v as T;
}
async function turn(prompt: string, more: Record<string, unknown>): Promise<string> {
  const r = await fetch(`${base}/api/turn`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ prompt, origin: "human", via: "web", ...(engine ? { engine } : {}), ...more }) });
  const lines = (await r.text()).trim().split("\n").map((l) => JSON.parse(l));
  const end = lines.at(-1) ?? {};
  say(`turn ${JSON.stringify(more).slice(0, 90)}`, end.error ?? end.subtype ?? end.type);
  return lines.find((l) => l.type === "init")?.sessionId ?? "";
}
const until = async (what: string, so: () => Promise<boolean>, s = 150) => {
  for (const end = Date.now() + s * 1000; Date.now() < end; await Bun.sleep(700)) if (await so()) return;
  say(`! ${what} never got there`);
};

// talks on this computer that belong to no team (their files: sessions/transcripts.rs has the format)
await $`bun ${join(here, "make-sessions.ts")} show`.quiet();

const all = await api<{ id: string; kind: string }[]>("/api/workspaces");
const team = all.find((w) => w.kind === "team");
if (!team) throw new Error("no team here: start the server with PURRBOT_CHARTER=<the repo>/charter");
const ws = team.id;
const { bots } = await api<{ bots: { id: string; name: string; cwd: string; engine?: string }[] }>(`/api/workspaces/${ws}`);
const by = (n: string) => bots.find((b) => b.name.toLowerCase() === n) ?? bots[0]!;
const [siam, supha, konja, manee] = ["siam", "supha", "konja", "manee"].map(by) as [typeof bots[0], typeof bots[0], typeof bots[0], typeof bots[0]];

// one member on the second engine, so that both are to be seen
await api(`/api/workspaces/${ws}/bots/${konja.id}`, { engine: "omp" }, "PUT");
await Bun.write(join(supha.cwd, "prices.txt"), "tea 40\ncoffee 55\ncake 90\n");

const chat = (b: { id: string; cwd: string }, prompt: string) => turn(prompt, { cwd: b.cwd, workspace: ws, bot: b.id });
const plan = await chat(siam, "We open a small flower shop on Monday. Three steps, one short line each. Use no tools.");
await api(`/api/sessions/${plan}/rename`, { title: "What the shop needs on Monday" });
await chat(supha, "Read prices.txt here. What does one of each cost together? One line.");
await chat(manee, "เขียนป้ายต้อนรับลูกค้าหน้าร้านดอกไม้ให้หน่อย สองบรรทัด ไม่ต้องใช้เครื่องมือ");
const disk = await chat(konja, "In one sentence: what do you look at first when a disk is nearly full? Use no tools.");
await turn("One sentence: why do cats purr? Use no tools.", { cwd: home });

await $`bash ${join(here, "brain-notes.sh")} ${manee.cwd}`.quiet();
say("brain", await api("/api/brain/build", { cwd: manee.cwd, name: manee.name, title: "Writes it down", workspace: ws }).catch(String));

const room = await api("/api/rooms", { workspace: ws, members: [siam.id, konja.id], name: "Moving day" });
await api(`/api/rooms/${room.id}/messages`, { text: "We move to a new machine tonight. One sentence from each of you, no tools: what do you look at first?" });
await until("the room", async () => ((r) => !r.busy && r.messages.length >= 3)(await api(`/api/rooms/${room.id}`)));
await api("/api/rooms", { workspace: ws, members: bots.map((b) => b.id), name: "Everyone" });

const task = (bot: string, title: string, detail: string, more = {}) => api("/api/tasks", { workspace: ws, bot, title, detail, ...more });
const sum = await task(supha.id, "Add up what one of each costs", "From prices.txt. One line.", { run: true });
await until("the task", async () => {
  // it asks before it runs a command: yes
  for (const a of await api("/api/approvals")) await api(`/api/approvals/${a.id}`, { allow: true, always: false });
  return (await api(`/api/tasks/${sum.id}`)).status !== "doing";
});
await task(manee.id, "Write a sign for the new cake price", "Two lines, friendly.");
await task(konja.id, "ลองกู้ข้อมูลสำรองของเดือนนี้", "จับเวลาไว้ด้วยว่าใช้กี่นาที");

for (const [login, name, role] of [["ada", "Ada", "admin"], ["mai", "Mai", "user"]]) await api("/api/users/invite", { login, name, role });
await fetch(`${base}/api/me`, { headers: { "x-forwarded-for": "198.51.100.7", "tailscale-user-login": "noi@example.com", host: "box.example.ts.net" } });

// awake in herdr, where the machine has it: one that waits for the next message, one that waits for a yes
if (Bun.which("herdr") && !engine) {
  const state = async (id: string) => (await api(`/api/sessions/${id}/status`)).status as string | undefined;
  for (const id of [plan, disk]) {
    await api(`/api/sessions/${id}/keep`, { sleep: "longrun" });
    await until(`${id} in herdr`, async () => (await state(id)) === "idle", 90);
  }
  await api(`/api/sessions/${disk}/send`, { text: "Run the shell command: df -h . > disk.txt. Then answer with one word.", origin: "human", via: "web" });
  await until("its question", async () => (await state(disk)) === "blocked", 90);
}

const sessions = await api<{ sessionId: string; engine?: string }[]>("/api/sessions?limit=200");
say(`${sessions.length} sessions, ${bots.length} members, 2 rooms, 3 tasks, 3 people`);

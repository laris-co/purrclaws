// The home both servers are measured on: 2,000 sessions, one transcript of 300 MB, 5 teams of 4, 20 rooms, 40 tasks.
import { copyFileSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const HERE = import.meta.dir, ROOT = join(HERE, "../..");
export const HUGE = "5e550001-0003-4000-8000-000000000001";
export const ONE = "5e550007-0002-4000-8000-000000000007";
export const TEAMS = 5, ROOMS = 20;
const T0 = Date.parse("2026-12-01T00:00:00Z");
const json = (file: string, o: unknown) => writeFileSync(file, JSON.stringify(o, null, 2));

/** made once and copied for every start, so no server sees what another one wrote */
export function template(dir: string, sessions: number, mb: number): string {
  const home = join(dir, `home-${sessions}-${mb}`);
  if (existsSync(join(home, ".made"))) return home;
  rmSync(home, { recursive: true, force: true });
  const config = join(home, ".config/purrbot");
  for (const d of ["workspaces", "rooms"]) mkdirSync(join(config, d), { recursive: true });
  const make = (...args: string[]) => {
    const r = Bun.spawnSync([process.execPath, join(ROOT, "scripts/proof/make-sessions.ts"), ...args], { env: { ...process.env, HOME: home, PURRBOT_DATA_DIR: config }, stderr: "inherit" });
    if (r.exitCode !== 0) throw new Error(`make-sessions.ts ${args.join(" ")} failed`);
  };
  make("many", String(sessions));
  make("huge", String(mb));
  mkdirSync(join(home, "work"));
  const bots = (t: number) => Array.from({ length: 4 }, (_, b) => {
    const cwd = join(home, `Code/github.com/demo-org/team-${t}-bot-${b}`);
    mkdirSync(cwd, { recursive: true });
    writeFileSync(join(cwd, "README.md"), `# bot ${b} of team ${t}\n`);
    return { id: `bot-${t}-${b}`, name: `Bot ${t}.${b}`, title: "Looks after one folder", team: "All", chief: b === 0, soul: `You are bot ${b} of team ${t}.`, cwd };
  });
  for (let t = 0; t < TEAMS; t++) json(join(config, "workspaces", `team-${t}.json`), { id: `team-${t}`, name: `Team ${t}`, kind: "team", source: { type: "manual", path: "" }, importedAt: new Date(T0).toISOString(), teams: [{ name: "All" }], bots: bots(t) });
  for (let r = 0; r < ROOMS; r++) {
    const t = r % TEAMS, members = [0, 1, 2, 3].map((b) => `bot-${t}-${b}`), id = `0a0b${r.toString(16).padStart(4, "0")}`;
    const messages = Array.from({ length: 60 }, (_, i) => ({ id: i.toString(16).padStart(8, "0"), at: T0 + i * 60_000, from: i % 3 ? members[i % 4] : "you", name: i % 3 ? `Bot ${t}.${i % 4}` : "you", text: "Something that was said in this room, long enough to look like a sentence." }));
    json(join(config, "rooms", `${id}.json`), { id, name: `Room ${r}`, workspace: `team-${t}`, members, messages, sessions: {}, seen: {}, busy: null, createdAt: T0 });
  }
  json(join(config, "tasks.json"), Array.from({ length: 40 }, (_, i) => ({ id: `0d0e${i.toString(16).padStart(4, "0")}`, title: `Task ${i}`, detail: "", workspace: `team-${i % TEAMS}`, bot: `bot-${i % TEAMS}-${i % 4}`, by: "you", status: ["todo", "doing", "done"][i % 3], createdAt: T0 + i })));
  json(join(config, "config.json"), { engine: "thclaws" });
  writeFileSync(join(home, ".made"), "");
  return home;
}

export function world(from: string, dir: string, name: string): { home: string; bin: string } {
  const at = join(dir, name), home = join(at, "home"), bin = join(at, "bin");
  rmSync(at, { recursive: true, force: true });
  mkdirSync(bin, { recursive: true });
  // -a keeps the times: the lists are sorted by them
  const r = Bun.spawnSync(["cp", "-a", "--reflink=auto", from, home], { stderr: "inherit" });
  if (r.exitCode !== 0) throw new Error(`could not copy ${from}`);
  for (const n of ["thclaws", "claude"]) copyFileSync(join(HERE, "bin/thclaws"), join(bin, n));
  return { home, bin };
}

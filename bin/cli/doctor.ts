// purrbot doctor: can a message be answered here? Every check only reads: GETs to the server through the purr SDK (it
// knows the engines, the model key, the charter, herdr and the tailnet; the command line looks at none of them itself)
// and the CLI's own config file. gatherFacts() does the I/O; evaluate() and renderDoctor() are pure
// (test/bin/cli/cli.test.ts).
import { existsSync, readFileSync } from "node:fs";
import { dirname } from "node:path";
import { Purr, PurrError } from "../../sdk";
import { humanBytes, padEnd, type Paint } from "./format";
import { tilde } from "./place";

export type ServerInfo = {
  port?: number;
  machine?: string;
  version?: string | null;
  /** the default engine and its version: `claude` is the page's old name for it */
  claude?: string;
  claudeVersion?: string | null;
  configFile?: string;
  gateway?: string | null;
  charter?: string | null;
  /** the model key: which file it is read from; from is null when there is none */
  glm?: { from: string | null; file: string | null };
};
// missing: the route is not on the server
type Probe<T> = { ok: true; value: T } | { ok: false; missing: boolean; error: string };
export type Peer = { name: string; machine: string | null; state: string };
export type Engine = { id: string; label: string; kind: string; ready: boolean; on?: boolean; note?: string; status?: string; default?: boolean };
type Team = { name: string; members: unknown[] };

export type DoctorFacts = {
  cli: { version: string; bun: string; path: string };
  url: string;
  urlFromEnv: boolean;
  server: { ok: true; ms: number; info: ServerInfo } | { ok: false; error: string; status?: number };
  engines?: Probe<Engine[]>;
  charter?: Probe<{ teams: Team[]; problems?: unknown[] }>;
  teams?: Probe<{ id: string; bots?: number }[]>;
  keep?: Probe<unknown>;
  data?: Probe<{ what: string; path: string; files: number; bytes: number }[]>;
  cliConfig: { path: string; exists: boolean; error?: string; workspace?: string; talk: number };
  workspace: { id: string; probe?: Probe<{ name: string; bots: unknown[] }> };
  herdr?: Probe<{ sessions: unknown[] }>;
  agents?: Probe<{ status: string }[]>;
  peers?: Probe<{ tailnet: { online: number; peers: Peer[] } | null }>;
  /** the phone link's address; never the link itself, it holds the key */
  phone?: Probe<{ address: string | null }>;
  maw: string | null;
};

export type Check = { name: string; status: "ok" | "warn" | "fail" | "info"; detail: string; hint?: string };

const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

export function evaluate(f: DoctorFacts): Check[] {
  const c: Check[] = [];
  const add = (name: string, status: Check["status"], detail: string, hint?: string) => c.push({ name, status, detail, ...(hint ? { hint } : {}) });
  const failed = (name: string, p: { missing: boolean; error: string }, status: Check["status"] = "warn") =>
    add(name, status, p.missing ? "this server cannot say: it is older than this command line" : p.error, p.missing ? "git pull && docker compose up -d --build" : undefined);
  add("cli", "ok", `${f.cli.version} · bun ${f.cli.bun} · ${tilde(f.cli.path)}`);
  if (!f.server.ok) {
    const { status, error } = f.server;
    // it is there, and it does not know who asks
    if (status === 401 || status === 403) add("server", "fail", `${f.url} does not let this command in: ${error}`, "from this computer: docker compose exec purrclaws purrclaws doctor · from another one: PURRBOT_TOKEN=<purrbot users token>");
    else add("server", "fail", `nothing answers at ${f.url}: ${error}`, f.urlFromEnv ? "check PURRBOT_URL, or start the server it names" : "start it: docker compose up -d · or point at another: PURRBOT_URL=http://host:port");
  } else {
    const { info, ms } = f.server;
    add("server", "ok", `${f.url} answers in ${ms} ms${info.version ? ` · version ${info.version}` : ""}${info.machine ? ` · machine ${info.machine}` : ""}`);
    if (f.engines?.ok) {
      // the built-in ones and what is switched on; a plugin that is off is nobody's problem
      const all = f.engines.value.filter((e) => e.kind === "builtin" || e.on);
      for (const e of all) add(e.id, e.ready ? "ok" : e.default ? "fail" : "warn", `${e.label}${e.default ? " (the default)" : ""}: ${[e.ready ? "ready" : "not ready", e.status ?? (e.id === info.claude ? info.claudeVersion : null), e.ready ? null : e.note].filter(Boolean).join(" · ")}`);
      if (!all.some((e) => e.ready)) add("engines", "fail", "no engine is ready: nobody can answer a message");
    } else if (f.engines) failed("engines", f.engines, "fail");
    const key = info.glm;
    // behind the fence the server is given the key on its input at the start and says "(standard input)": no file to name
    const read = key?.file?.startsWith("(") ? "the server got it at its start" : `read from ${key?.file ? tilde(key.file) : key?.from}`;
    if (key?.from) add("model key", "ok", `there, ${read} (not tried: ask somebody)${info.gateway ? ` · ${info.gateway}` : ""}`);
    else if (key) add("model key", "fail", `none${key.file ? ` in ${tilde(key.file)}` : ""}: no chat can answer yet`, "on the computer, in purrclaws' folder: (umask 077; cat > secrets/glm_key), paste the key, Enter, Ctrl-D, then docker compose restart");
    if (f.charter?.ok) {
      const { teams, problems = [] } = f.charter.value;
      const said = teams.map((t) => `${t.name} (${count(t.members.length, "member")})`).join(", ");
      if (!info.charter) add("charter", "info", "none in use: teams are made on the page or with purrbot ws new");
      else if (problems.length) add("charter", "warn", `${tilde(info.charter)} · ${said || "no team"} · ${count(problems.length, "problem")}`, "the page lists them: a team's settings, Read it again");
      else add("charter", teams.length ? "ok" : "warn", `${tilde(info.charter)} · ${said || "no team in it"}`);
    } else if (f.charter) failed("charter", f.charter);
    if (f.teams?.ok) {
      const mine = f.teams.value.filter((w) => w.id !== "local");
      if (mine.length) add("teams", "ok", `${mine.map((w) => w.id).join(", ")} (purrbot bots --ws <id>)`);
      else add("teams", "info", "none yet: purrbot ws new <name>");
    }
    if (f.herdr?.ok) {
      const agents = f.agents?.ok ? f.agents.value : [];
      const asks = agents.filter((a) => a.status === "blocked").length;
      if (f.herdr.value.sessions.length) add("herdr", "ok", `${count(f.herdr.value.sessions.length, "session")} · ${count(agents.length, "agent")} open${asks ? ` · ${asks} waiting at a question` : ""}`);
      else add("herdr", "info", "no session runs yet: wake and summon start one, where herdr is installed");
    } else if (f.herdr) failed("herdr", f.herdr);
    const missing = f.keep && !f.keep.ok && f.keep.missing;
    if (missing) add("features", "warn", "the server lacks keep (wake <session>, sleep, keep)", "it is older than this command line: git pull && docker compose up -d --build");
    if (f.data?.ok) {
      const d = f.data.value;
      add("data", "ok", `${info.configFile ? tilde(dirname(info.configFile)) : "?"} · ${count(d.length, "store")} · ${count(d.reduce((a, x) => a + x.files, 0), "file")} · ${humanBytes(d.reduce((a, x) => a + x.bytes, 0))}`);
    } else if (f.data) failed("data", f.data);
  }
  const cc = f.cliConfig;
  if (cc.error) add("cli config", "fail", `${tilde(cc.path)}: ${cc.error}`, "fix it or remove it (it only holds the CLI's default workspace and talk sessions)");
  else if (!cc.exists) add("cli config", "info", `${tilde(cc.path)} not made yet (purrbot ws use <id> or a talk makes it)`);
  else add("cli config", "ok", `${tilde(cc.path)} · default workspace ${cc.workspace ?? "local"} · ${count(cc.talk, "talk session")} remembered`);
  const ws = f.workspace;
  if (ws.id === "local") add("workspace", "ok", "local (This computer)");
  else if (ws.probe?.ok) add("workspace", "ok", `${ws.id}: ${ws.probe.value.name}, ${count(ws.probe.value.bots.length, "bot")}`);
  else if (ws.probe) add("workspace", "fail", `${ws.id}: ${ws.probe.error}`, "purrbot ws lists the workspaces · purrbot ws use local resets the CLI's default");
  if (f.maw) add("maw", "ok", `${tilde(f.maw)}: oracle names resolve (talk neo)`);
  if (f.server.ok) {
    if (f.phone?.ok) add("phone", f.phone.value.address ? "ok" : "info", f.phone.value.address ? `served at ${f.phone.value.address} (purrbot pair prints the link)` : "not on the tailnet: purrbot pair shows the one command");
    if (f.peers?.ok) {
      const t = f.peers.value.tailnet;
      const label = (x: Peer) => `${x.machine ?? x.name.trim()}${x.state === "ok" ? "" : x.state === "pair" ? " (needs pairing)" : ` (${x.state})`}`;
      if (t?.peers.length) add("peers", "ok", `${count(t.peers.length, "other server")} on the tailnet (${count(t.online, "machine")} online): ${t.peers.map(label).join(", ")}`);
      else if (t) add("peers", "info", `${count(t.online, "machine")} online on the tailnet, no other server answers`);
    } else if (f.peers) failed("peers", f.peers);
  }
  return c;
}

export function renderDoctor(checks: Check[], p: Paint, url: string, prog = "purrbot"): string {
  const col = Math.max(...checks.map((x) => x.name.length));
  const mark = { ok: p.ok, warn: p.warn, fail: p.fail, info: p.info };
  const markW = p.on ? 1 : 4;
  const lines = [`${p.bold(`${prog} doctor`)} ${p.dim("·")} ${url}`, ""];
  for (const x of checks) {
    lines.push(`  ${padEnd(mark[x.status], markW)} ${padEnd(x.name, col)}  ${x.detail}`);
    if (x.hint) lines.push(`  ${" ".repeat(markW)} ${" ".repeat(col)}  ${p.dim(`${p.on ? "→" : "hint:"} ${x.hint}`)}`);
  }
  const n = (s: Check["status"]) => checks.filter((x) => x.status === s).length;
  const fails = n("fail");
  const warns = n("warn");
  lines.push("", `${fails ? p.red(`${fails} failed`) : p.green("0 failed")} · ${warns ? p.yellow(`${warns} warning${warns === 1 ? "" : "s"}`) : "0 warnings"} · ${n("ok")} ok`);
  return lines.join("\n");
}

// ── the I/O: everything here only reads

// one read through the purr SDK, with a timeout: a failure is a value here, never thrown
async function probe<T>(call: (o: { timeout: number }) => Promise<unknown>, ms: number): Promise<Probe<T> & { status?: number }> {
  try {
    const value = await call({ timeout: ms });
    // a 200 that is not JSON (the SDK hands back its text): another program answers at that address
    if (typeof value === "string") return { ok: false, missing: false, error: "not a purrclaws answer (not JSON)" };
    return { ok: true, value: value as T };
  } catch (e) {
    if (!(e instanceof PurrError)) return { ok: false, missing: false, error: (e as Error).message };
    if (e.kind === "http") return { ok: false, missing: e.missingRoute || e.status === 501, error: e.error, status: e.status ?? undefined };
    if (e.kind === "timeout") return { ok: false, missing: false, error: `no answer in ${ms / 1000} s` };
    const err = e.cause as Error & { code?: string };
    const msg = `${err?.code ?? ""} ${err?.message ?? e.error}`;
    const error = /ECONNREFUSED|ConnectionRefused|Unable to connect/i.test(msg) ? "connection refused" : /ENOTFOUND|EAI_AGAIN/.test(msg) ? "no such host" : (err?.message ?? e.error);
    return { ok: false, missing: false, error };
  }
}

export async function gatherFacts(o: { purr: Purr; urlFromEnv: boolean; cliVersion: string; cliPath: string; cliConfigPath: string; workspace: string }): Promise<DoctorFacts> {
  const cliConfig: DoctorFacts["cliConfig"] = { path: o.cliConfigPath, exists: existsSync(o.cliConfigPath), talk: 0 };
  if (cliConfig.exists) {
    try {
      const j = JSON.parse(readFileSync(o.cliConfigPath, "utf8")) as { workspace?: string; talk?: Record<string, string> };
      cliConfig.workspace = j.workspace;
      cliConfig.talk = Object.keys(j.talk ?? {}).length;
    } catch (e) {
      cliConfig.error = `not valid JSON (${(e as Error).message})`;
    }
  }
  const purr = o.purr.with({ onError: undefined });
  const t0 = performance.now();
  const info = await probe<ServerInfo>((c) => purr.info(c), 4000);
  const ms = Math.round(performance.now() - t0);
  const facts: DoctorFacts = {
    cli: { version: o.cliVersion, bun: Bun.version, path: o.cliPath },
    url: purr.url,
    urlFromEnv: o.urlFromEnv,
    server: info.ok ? { ok: true, ms, info: info.value } : { ok: false, error: info.error, status: info.status },
    cliConfig,
    workspace: { id: o.workspace },
    maw: Bun.which("maw"),
  };
  if (!info.ok) return facts;
  const [engines, charter, teams, keep, data, ws, herdr, agents, peers, phone] = await Promise.all([
    probe<Engine[]>((c) => purr.engines.list(c), 15_000), // an engine may start for the first time to say its version
    probe<{ teams: Team[] }>((c) => purr.request("GET", "/api/teams", undefined, c), 6000),
    probe<{ id: string }[]>((c) => purr.workspaces.list(c), 4000),
    probe<unknown>((c) => purr.sessions.keeps(c), 4000),
    probe<{ what: string; path: string; files: number; bytes: number }[]>((c) => purr.data(c), 6000),
    o.workspace === "local" ? Promise.resolve(undefined) : probe<{ name: string; bots: unknown[] }>((c) => purr.workspaces.get(o.workspace, c), 4000),
    probe<{ sessions: unknown[] }>((c) => purr.request("GET", "/api/herdr/layout?fresh=1", undefined, c), 8000),
    probe<{ status: string }[]>((c) => purr.herdr.agents({ fresh: true }, c), 8000),
    probe<{ tailnet: { online: number; peers: Peer[] } | null }>((c) => purr.peers(c), 10_000),
    probe<{ address: string | null }>(async (c) => ({ address: ((await purr.pairLink(c)).link ?? "").split("/?")[0] || null }), 6000),
  ]);
  facts.workspace.probe = ws;
  return Object.assign(facts, { engines, charter, teams, keep, data, herdr, agents, peers, phone });
}

// The test home: test/contract/seed/home copied to a folder of its own, for one server to live in.
//
// The seed is a tree of plain files with a few marks in names and texts:
//   @HOME@      the home's path                      @HOME-@     the same, as ~/.purrbot/projects names folders (- for / and .)
//   @OMPHOME@   the same, as omp named folders once  @DOT@       a dot (git would obey or skip .gitignore and .envrc here)
//   @PSI@       ψ (this repo's .gitignore skips it)  @CLAUDE@    CLAUDE.md (an agent working here would read it as its own)
//   x.png.b64   the picture x.png, in base64
// What a tree of files cannot hold is made here: git repositories (fixed names and dates, so the same commit ids
// everywhere), file times, one huge empty picture. That is done once per version of the seed (a template); every server
// then gets a copy of the template with its own path written in, which takes a few milliseconds.
import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, existsSync, ftruncateSync, lstatSync, mkdirSync, openSync, closeSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync, constants } from "node:fs";
import { dirname, join } from "node:path";
import { forEnginesInside } from "./engines";
import { CONTRACT, ROOT, SEED_DIR, WORLDS } from "./paths";

export type World = { dir: string; home: string };

/** every file of the seed that no time below names is from this moment */
const T0 = Date.parse("2026-12-01T00:00:00Z");
const TIMES: Record<string, string> = {
  "Code/github.com/demo-org/alpha-oracle/ψ/memory/after-the-build.md": "2026-12-02T00:00:00Z",
};
/** all homes have paths of one length: a text cut at 200 characters is cut at the same place in each of them */
const HOME_LENGTH = 72;

const dashed = (p: string) => p.replace(/[^A-Za-z0-9]/g, "-");
const ompName = (p: string) => p.replace(/^\//, "").replaceAll("/", "-");
/** how the seed writes a home's path */
const marksOf = (home: string): [string, string][] => [["@HOME@", home], ["@HOME-@", dashed(home)], ["@OMPHOME@", ompName(home)]];
const NAMES: [string, string][] = [["@DOT@", "."], ["@PSI@", "ψ"], ["@CLAUDE@", "CLAUDE.md"]];

type File = { path: string; link?: boolean };
function walk(root: string, at = ""): File[] {
  return readdirSync(join(root, at), { withFileTypes: true }).flatMap((e) => {
    const path = at ? `${at}/${e.name}` : e.name;
    return e.isDirectory() ? walk(root, path) : [{ path, link: e.isSymbolicLink() }];
  });
}

const room = HOME_LENGTH - "/home".length - WORLDS.length - 1;
/** why no home can be made under WORLDS, or null */
export function noRoom(): string | null {
  const another = `Name another one:\n  CONTRACT_TMP=/var/tmp/contract bun scripts/contract ${process.argv.slice(2).join(" ")}`;
  // a name of 14, a dash, 6 random letters
  if (room < 21) return `the folder for the test homes has too long a path (${WORLDS.length} characters, ${WORLDS.length - 21 + room} at most): ${WORLDS}\n${another}`;
  // a folder of the test home that is in no repository would be in that one: a turn there works at its root, and writes there
  for (let d = WORLDS; dirname(d) !== d; d = dirname(d))
    if (existsSync(join(d, ".git"))) return `the folder for the test homes is inside a git repository (${d}), where the cases would write: ${WORLDS}\n${another}`;
  return null;
}
/** a path of the wanted length under WORLDS, so <path>/home is HOME_LENGTH long */
function place(name: string): World {
  const random = () => Math.random().toString(36).slice(2);
  let tail = `${name.slice(0, 14)}-${random()}`;
  while (tail.length < room) tail += random();
  const dir = join(WORLDS, tail.slice(0, room));
  return { dir, home: join(dir, "home") };
}

/** copy a tree, writing `to`'s own path wherever `from` stands in a text or a name; times are kept */
function copyTree(from: string, to: string, swaps: [string, string][], names = swaps) {
  const swap = (s: string, by: [string, string][]) => by.reduce((t, [a, b]) => t.replaceAll(a, b), s);
  const made = new Set<string>();
  for (const f of walk(from)) {
    const src = join(from, f.path), text = f.path.endsWith(".b64"), dst = join(to, swap(text ? f.path.slice(0, -4) : f.path, names));
    if (!made.has(dirname(dst))) mkdirSync(dirname(dst), { recursive: true }), made.add(dirname(dst));
    const st = lstatSync(src);
    const bytes = st.size < 4_000_000 ? readFileSync(src) : null;
    if (text) writeFileSync(dst, Buffer.from(String(bytes), "base64"));
    else if (bytes && !bytes.includes(0) && swaps.some(([a]) => bytes.includes(a))) writeFileSync(dst, swap(bytes.toString("utf8"), swaps));
    else copyFileSync(src, dst, constants.COPYFILE_FICLONE);
    chmodSync(dst, st.mode & 0o777);
    utimesSync(dst, st.atime, st.mtime);
  }
}

// ── the parts no file can hold ──
const git = (cwd: string, args: string[], date = "2026-12-01T09:00:00+07:00") => {
  const env = { PATH: process.env.PATH ?? "/usr/bin:/bin", HOME: cwd, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_SYSTEM: "/dev/null", GIT_AUTHOR_NAME: "Demo", GIT_AUTHOR_EMAIL: "demo@example.com", GIT_COMMITTER_NAME: "Demo", GIT_COMMITTER_EMAIL: "demo@example.com", GIT_AUTHOR_DATE: date, GIT_COMMITTER_DATE: date, TZ: "Asia/Bangkok" };
  const r = Bun.spawnSync(["git", ...args], { cwd, env, stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")} (in ${cwd}): ${r.stderr.toString().trim()}`);
};
function repositories(home: string) {
  const org = join(home, "Code/github.com/demo-org");
  const init = (repo: string, origin?: string) => {
    const dir = join(org, repo);
    git(dir, ["init", "-q", "-b", "main", "--template="]);
    // the server commits in the charter as whoever runs it: here that is always the same person
    for (const [k, v] of [["user.name", "Demo"], ["user.email", "demo@example.com"], ["commit.gpgsign", "false"], ...(origin ? [["remote.origin.url", origin]] : [])]) git(dir, ["config", k, v]);
    return dir;
  };
  const alpha = init("alpha-oracle", "git@github.com:demo-org/alpha-oracle.git");
  git(alpha, ["add", "README.md", "CLAUDE.md", ".gitignore"]);
  git(alpha, ["commit", "-q", "-m", "The shop's login page"]);
  git(alpha, ["add", "web", ".purrbot"], "2026-12-04T09:00:00+07:00");
  git(alpha, ["commit", "-q", "-m", "Two fields and a button"], "2026-12-04T09:00:00+07:00");
  git(alpha, ["worktree", "add", "-q", "-b", "login-fix", "wt/login-fix"]);
  git(join(alpha, "wt/login-fix"), ["commit", "-q", "--allow-empty", "-m", "A bigger button"], "2026-12-05T09:00:00+07:00");
  const beta = init("beta-app", "https://github.com/demo-org/beta-app");
  git(beta, ["add", "README.md", "src"]);
  git(beta, ["commit", "-q", "-m", "Count the stock"]);
  git(beta, ["checkout", "-q", "--detach"]);
  const charter = init("demo-charter");
  git(charter, ["add", "."]);
  git(charter, ["commit", "-q", "-m", "The demo charter"]);
}
/** a session's file is as old as its last line */
function lastLineTime(file: string): number | null {
  for (const l of readFileSync(file, "utf8").trim().split("\n").reverse()) {
    try {
      const d = JSON.parse(l) as { at?: number; timestamp?: string };
      return d.at ?? (d.timestamp ? Date.parse(d.timestamp) : null);
    } catch {}
  }
  return null;
}
function times(home: string, paths = walk(home)) {
  for (const { path, link } of paths) {
    if (link || path.includes("/.git/")) continue;
    const kept = /^\.(purrbot\/projects|omp\/agent\/sessions|claude\/projects)\/.*\.jsonl$/.test(path) ? lastLineTime(join(home, path)) : null;
    const t = (kept ?? (TIMES[path] ? Date.parse(TIMES[path]) : T0)) / 1000;
    utimesSync(join(home, path), t, t);
  }
}

/** the seed's own version: its files and this one */
function version(): string {
  const h = createHash("sha256");
  h.update(readFileSync(import.meta.path));
  for (const f of walk(join(SEED_DIR, "home")).sort((a, b) => (a.path < b.path ? -1 : 1))) h.update(f.path), h.update(readFileSync(join(SEED_DIR, "home", f.path)));
  return h.digest("hex").slice(0, 10);
}

let ready: Promise<World> | null = null;
/** the template: made once per version of the seed, shared by every run on this machine */
function template(): Promise<World> {
  return (ready ??= (async () => {
    mkdirSync(WORLDS, { recursive: true });
    const name = `template-${version()}`;
    const had = readdirSync(WORLDS).find((d) => d.startsWith(name) && existsSync(join(WORLDS, d, "ready")));
    if (had) {
      const now = new Date();
      utimesSync(join(WORLDS, had), now, now); // in use: sweep() of another checkout leaves it
      return { dir: join(WORLDS, had), home: join(WORLDS, had, "home") };
    }
    const w = place(name);
    w.dir = join(WORLDS, name.padEnd(room, String(process.pid)));
    w.home = join(w.dir, "home");
    copyTree(join(SEED_DIR, "home"), w.home, marksOf(w.home), [...marksOf(w.home), ...NAMES]);
    for (const f of [".config/purrbot/users.json", ".config/purrbot/user-sessions.json", ".config/purrbot/pair-token", ".config/purrclaws/glm.key"]) chmodSync(join(w.home, f), 0o600);
    repositories(w.home);
    // over 40 MB, which GET /api/file refuses; a hole in the disk, not 41 MB of it
    const fd = openSync(join(w.home, "Pictures/huge.png"), "w");
    ftruncateSync(fd, 41 * 1024 * 1024);
    closeSync(fd);
    times(w.home);
    writeFileSync(join(w.dir, "ready"), "");
    return w;
  })());
}

/** a home of its own for one server: { dir, home } with bin/ (its PATH) and library/ (the plugins that ship with it).
 *  `layer`: a folder of the seed that is laid over it; `inside`: for a server that has its engines inside (engines.ts) */
export async function newWorld(name: string, bun: string, layer?: string, inside = false): Promise<World> {
  const t = await template();
  const w = place(name);
  copyTree(t.home, w.home, [[t.home, w.home], [dashed(t.home), dashed(w.home)], [ompName(t.home), ompName(w.home)]]);
  if (layer) {
    const from = join(SEED_DIR, layer), names = [...marksOf(w.home), ...NAMES];
    copyTree(from, w.home, marksOf(w.home), names);
    times(w.home, walk(from).map((f) => ({ path: names.reduce((p, [a, b]) => p.replaceAll(a, b), f.path) })));
  }
  if (inside) forEnginesInside(w.home);
  writeFileSync(join(w.dir, MADE), "a copy of test/contract/seed; bun scripts/contract may ask its server anything\n");
  mkdirSync(join(w.dir, "bin"));
  for (const f of ["ghq", "direnv", "pass", "ps"]) symlinkSync(join(CONTRACT, "bin", f), join(w.dir, "bin", f));
  symlinkSync(join(CONTRACT, "bin", "omp.ts"), join(w.dir, "bin", "omp"));
  symlinkSync(join(ROOT, "test/fixtures/fake-thclaws.ts"), join(w.dir, "bin", "thclaws"));
  symlinkSync(bun, join(w.dir, "bin", "bun"));
  for (const tool of ["git", "sh", "env", "unzip", "du", "dirname", "grep", "sed", "tr", "cat"]) {
    const real = realTool(tool);
    if (real) symlinkSync(real, join(w.dir, "bin", tool));
  }
  symlinkSync(join(ROOT, "plugins"), join(w.dir, "library"));
  symlinkSync(join(SEED_DIR, "page"), join(w.dir, "page"));
  return w;
}
const tools = new Map<string, string | null>();
function realTool(name: string): string | null {
  if (!tools.has(name)) {
    let p = Bun.which(name);
    // a Mac's /usr/bin/git only looks for the real one, anew in every new temp folder
    if (name === "git" && process.platform === "darwin") p = Bun.spawnSync(["xcrun", "-f", "git"], { stdout: "pipe", stderr: "ignore" }).stdout.toString().trim() || p;
    tools.set(name, p);
  }
  return tools.get(name)!;
}

/** beside every home this tool made. `check <address>` asks a server on such a home, and no other */
const MADE = "made-by-scripts-contract";
export const isMade = (home: string) => existsSync(join(dirname(home), MADE));

/** take a home away; it is only ever one of ours */
export function removeWorld(w: World) {
  if (dirname(w.dir) === WORLDS) rmSync(w.dir, { recursive: true, force: true });
}
/** homes left behind by runs that were killed, and templates of older seeds */
export function sweep() {
  if (!existsSync(WORLDS)) return;
  const now = Date.now(), current = `template-${version()}`;
  for (const d of readdirSync(WORLDS)) {
    if (d.startsWith(current) || d === "serve") continue;
    // (another run may take its own away at this very moment)
    const age = now - (statSync(join(WORLDS, d), { throwIfNoEntry: false })?.mtimeMs ?? now);
    if (age > (d.startsWith("template-") ? 864e5 : 6 * 3600e3)) removeWorld({ dir: join(WORLDS, d), home: "" });
  }
}

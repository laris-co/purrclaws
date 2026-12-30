// Charter build (Nat 2026-11-29: "ตอนสร้าง bot ใหม่มันก็ต้องไปอัปเดตใน Charter File ด้วย ... จะได้ migrate ไปมาหรือ commit ได้").
// Adding a member writes it into the charter as a git commit, never into the charter's own checkout (other agents use
// it): a separate worktree on a new branch, the team file edited as text (comments and order kept), then
// oracles/<name>/config.yaml, one commit. The branch is left for the human to push / PR; nothing is pushed here.
import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "fs";
import { dirname, join, relative } from "path";
import { homedir } from "os";
import { git, hasCommit, identity } from "../core/git";

export type NewMember = { name: string; role?: string; body?: string; machine?: string; engine?: string; model?: string; soul?: string; token?: string };

// one value as YAML writes it on its own line: plain when it can only be a word or a path, quoted when it could be
// anything else to YAML (a number, a yes, a brace)
const scalar = (v: string) => (/^[A-Za-z/~][\w./@-]*$/.test(v) && !/^(true|false|null|yes|no|on|off|y|n|~)$/i.test(v) ? v : JSON.stringify(v));
// a pasted control character in a block of text makes the whole file unreadable (another program's line separators too)
const readable = (s: string) => s.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u2028\u2029]/g, " ");
// the member's own file (oracles/<name>/config.yaml)
export function memberConfig(m: NewMember, by: string, date: string): string {
  const soul = m.soul && readable(m.soul).trim().split("\n").map((l) => (l.trim() ? `  ${l.trimEnd()}` : "")).join("\n");
  return [
    `# ${m.name}: added by ${by} on ${date}`,
    ...(["body", "machine", "engine", "model"] as const).flatMap((k) => (m[k]?.trim() ? [`${k}: ${scalar(m[k]!.trim())}`] : [])),
    ...(m.token ? [`claude_token: ${scalar(m.token)}`] : []),
    "enabled: true",
    ...(soul ? ["soul: |", soul] : []),
    "",
  ].join("\n");
}

// insert "  - name: x\n    role: y" after the last line of the members: block (a line starting with "  -" or 4+ spaces)
export function addMemberText(yaml: string, m: NewMember): string {
  const lines = yaml.split("\n");
  const at = lines.findIndex((l) => /^members:\s*(#.*)?$/.test(l));
  if (at < 0) throw new Error("the team file has no members: block");
  if (lines.some((l) => new RegExp(`^\\s*-\\s*name:\\s*["']?${m.name}["']?\\s*(#.*)?$`).test(l))) throw new Error(`${m.name} is already a member`);
  let end = at;
  for (let i = at + 1; i < lines.length; i++) {
    if (/^\s{2,}\S/.test(lines[i]) || /^\s*-\s/.test(lines[i])) end = i;
    else if (lines[i].trim() === "" || /^\s*#/.test(lines[i])) continue;
    else break;
  }
  // as far in as the others stand: people write "- name" at the margin too
  const dash = lines.slice(at + 1, end + 1).find((l) => /^\s*-\s/.test(l))?.match(/^\s*/)?.[0] ?? "  ";
  lines.splice(end + 1, 0, `${dash}- name: ${scalar(m.name)}`, ...(m.role ? [`${dash}  role: ${JSON.stringify(m.role)}`] : []));
  const text = lines.join("\n");
  // never commit a file nobody can read: a list this simple edit does not understand is left to the person
  const list = (() => {
    try {
      return (Bun.YAML.parse(text) as { members?: unknown }).members;
    } catch {
      return null;
    }
  })();
  if (!Array.isArray(list) || !list.some((x) => x?.name === m.name)) throw new Error(`could not add ${m.name} to members: in the team file: write it in by hand`);
  return text;
}

export function charterAddMember(charter: string, teamFile: string, m: NewMember, by = "purrbot") {
  if (!/^[a-z0-9][a-z0-9-]{1,60}$/.test(m.name)) throw new Error("name: lowercase letters, digits and - only");
  // the team file may be a link into the team's own repo (nsm-team): commit where the file really lives
  const linkPath = join(charter, "teams", teamFile);
  const real = realpathSync(linkPath);
  const repo = git(dirname(real), ["rev-parse", "--show-toplevel"]);
  if (!hasCommit(repo)) throw new Error(`${repo} has no commit yet, so there is nothing to start a branch from: git -C ${repo} add -A && git -C ${repo} commit -m "The team charter"`);
  const rel = relative(repo, real);
  const date = new Date().toISOString().slice(0, 10);
  const branch = `purrbot/add-${m.name}-${date}`;
  const wt = join(homedir(), ".cache", "purrbot", `charter-${m.name}-${Date.now()}`);
  git(repo, ["worktree", "add", "-q", "-b", branch, wt, "HEAD"]);
  let done = false;
  try {
    const teamPath = join(wt, rel);
    if (!existsSync(teamPath)) throw new Error(`${rel} is not in the last commit of ${repo}, where a new member starts from: git -C ${repo} add -A && git -C ${repo} commit -m "Our team"`);
    writeFileSync(teamPath, addMemberText(readFileSync(teamPath, "utf8"), m));
    const files = [rel];
    // the member's own config: in the charter repo's oracles/ (laris-team convention), only when we are in that repo
    if (realpathSync(repo) === realpathSync(git(charter, ["rev-parse", "--show-toplevel"]))) {
      const cfgDir = join(wt, "oracles", m.name);
      if (!existsSync(join(cfgDir, "config.yaml"))) {
        mkdirSync(cfgDir, { recursive: true });
        writeFileSync(join(cfgDir, "config.yaml"), memberConfig(m, by, date));
        files.push(join("oracles", m.name, "config.yaml"));
      }
    }
    git(wt, ["add", ...files]);
    git(wt, [...identity(wt), "commit", "-q", "-m", `charter: add ${m.name}${m.role ? ` (${m.role})` : ""}\n\nAdded from purrbot (${by}). Push this branch and open a PR to make it part of the charter.`]);
    done = true;
    const sha = git(wt, ["rev-parse", "--short", "HEAD"]);
    const diff = git(wt, ["show", "--stat", "--format=", "HEAD"]);
    return { repo, branch, commit: sha, files, diff };
  } finally {
    Bun.spawnSync(["git", "-C", repo, "worktree", "remove", "--force", wt]);
    if (!done) Bun.spawnSync(["git", "-C", repo, "branch", "-d", branch]); // nothing is on it, and the next try needs its name
  }
}

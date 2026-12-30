// git for the team charter: a commit on a branch, a repository made from a folder. It is the git program: what a person
// sees in their own terminal, with their own hooks and identity, is what purrclaws did.
export function git(cwd: string, args: string[]): string {
  let r: ReturnType<typeof Bun.spawnSync<"ignore", "pipe", "pipe">>;
  try {
    r = Bun.spawnSync(["git", "-C", cwd, ...args], { stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: 30_000 });
  } catch (e) {
    throw new Error(`git did not start: ${(e as Error).message}`);
  }
  const what = args.find((a, i) => !a.startsWith("-") && args[i - 1] !== "-c") ?? "";
  if (r.exitCode !== 0) throw new Error(`git ${what}: ${r.stderr.toString().trim().split("\n").pop()}`);
  return r.stdout.toString().trim();
}

/** who commits, for a machine where git knows nobody (a container): a person's own name always goes first */
export function identity(cwd: string): string[] {
  const known = Bun.spawnSync(["git", "-C", cwd, "config", "user.email"], { stdout: "pipe", stderr: "ignore" }).stdout.toString().trim();
  return known ? [] : ["-c", "user.name=purrclaws", "-c", "user.email=purrclaws@example.invalid"];
}

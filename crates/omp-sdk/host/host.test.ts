// The parts of the host that need no omp: what asks, what a fence keeps in, how a command runs.
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { type Answer, classify, gate, inside, isThere, nameOf, needsPerson, ownMentions, TOOLS, withoutMentions } from "./gate";
import { bash, commandEnv, endsInTime, fenced, refusal, running } from "./tools";

let top = "", root = "";
beforeAll(() => {
  top = realpathSync(mkdtempSync(path.join(tmpdir(), "omp-host-")));
  root = path.join(top, "ann");
  mkdirSync(path.join(root, "sub"), { recursive: true });
  mkdirSync(path.join(top, "ann-other"));
  writeFileSync(path.join(top, "secret.txt"), "SECRET");
  writeFileSync(path.join(top, "ann-other", "x.txt"), "SECRET");
  writeFileSync(path.join(root, "a.txt"), "one\ntwo\none\n");
  symlinkSync(top, path.join(root, "up"));
  symlinkSync(path.join(top, "secret.txt"), path.join(root, "file-link"));
  symlinkSync(path.join(top, "not-there"), path.join(root, "dangling"));
  symlinkSync(path.join(root, "a.txt"), path.join(root, "own-link"));
});
afterAll(() => rm(top, { recursive: true, force: true }));

/** Just enough of omp's extension API: what was registered can be called. */
function fakePi() {
  const on: Record<string, any> = {}, tools: Record<string, any> = {};
  const any: any = new Proxy(() => any, { get: () => any, apply: () => any });
  return { zod: any, on: (n: string, f: any) => (on[n] = f), registerTool: (t: any) => (tools[t.name] = t), handlers: on, tools };
}

describe("what asks a person", () => {
  const cwd = "/tmp";
  const kind = async (tool: string, input: unknown) => (await classify(tool, input, root)).kind;
  test("by what a call does, not by its name alone", async () => {
    expect(await kind("read", { path: "src/a.ts" })).toBe("read");
    expect(await kind("read", { path: "src/a.ts:10-20" })).toBe("read");
    expect(await kind("read", { path: "skill://x/SKILL.md" })).toBe("read");
    for (const p of ["https://example.com", "HTTP://EXAMPLE.COM/x", "www.example.com", " https://x.y", "a.ts;https://x.y/z", "`https://x.y`", "pr://1", "issue://7"]) expect(await kind("read", { path: p })).toBe("fetch");
    expect(await kind("read", { path: "ssh://box/etc/passwd" })).toBe("execute");
    for (const p of ["session://x", "history://x", "mcp://x", "cfg://x", "proc://1", "brandnew://x"]) expect(await kind("read", { path: p })).toBe("other");
    expect(await kind("grep", { pattern: "x", paths: ["src", "https://x.y"] })).toBe("fetch");
    expect(await kind("bash", { command: "ls" })).toBe("execute");
    expect(await kind("web_search", { query: "x" })).toBe("fetch");
    expect(await kind("edit", { path: "a.ts", new_string: "see https://x.y" })).toBe("edit");
    expect(await kind("something_new", {})).toBe("other");
    expect(["read", "search", "think"].some((k) => needsPerson(k as never))).toBe(false);
    expect(["edit", "execute", "fetch", "other"].every((k) => needsPerson(k as never))).toBe(true);
  });
  test("always for a web page is not always for another machine", () => {
    expect([nameOf("read", "fetch"), nameOf("read", "execute"), nameOf("grep", "other")]).toEqual(["read (fetch)", "read (execute)", "grep (other)"]);
    expect([nameOf("bash", "execute"), nameOf("write", "edit"), nameOf("web_search", "fetch"), nameOf("new", "other")]).toEqual(["bash", "write", "web_search", "new"]);
  });
  test("nothing reads the kernel's files: this process and its channel are in there", async () => {
    for (const p of ["/proc/self/environ", "/proc/self/fd/0", "/dev/stdin", "/tmp/../proc/1/environ", "../proc/self/mem", "/proc/self/environ:1-5", "a.ts;/proc/self/environ", "/sys/kernel", "/run/secrets/glm_key", "/run/secrets"]) {
      for (const t of ["read", "grep", "glob", "write"]) expect((await classify(t, { path: p }, cwd)).no).toContain("not readable");
    }
    expect((await classify("read", { path: "processes.md" }, cwd)).no).toBeUndefined();
  });

  test("no file tool opens the places of the keys, wherever the server says they are", async () => {
    const dir = path.join(root, "secrets"), key = path.join(dir, "glm_key"), closed = [key, path.join(dir, "keys")];
    mkdirSync(path.join(dir, "keys"), { recursive: true });
    writeFileSync(key, "made-up-key-123456\n");
    writeFileSync(path.join(dir, "keys", "api.example.com"), "made-up-key-of-another\n");
    symlinkSync(key, path.join(root, "innocent.txt"));
    for (const p of ["secrets/glm_key", key, "secrets/glm_key:1-2", "secrets/keys", "secrets/keys/api.example.com", "innocent.txt", "a.txt;secrets/glm_key"])
      for (const t of ["read", "grep", "write"]) expect([t, p, (await classify(t, { path: p }, root, [], closed)).no]).toEqual([t, p, expect.stringContaining("not readable")]);
    for (const p of ["a.txt", "secrets", "secrets/glm_key_example", "."]) expect((await classify("grep", { path: p }, root, [], closed)).no).toBeUndefined();
    expect(await ownMentions("say @secrets/glm_key", root, closed)).toBe(withoutMentions("say @secrets/glm_key"));
    // a search over the folder above answers without the key in it
    const pi = fakePi();
    gate({ ask: async () => ({ ok: true, why: "" }), cwd: root, tools: TOOLS.all, clean: (s) => s, closed })(pi);
    const said = pi.handlers.tool_result({ content: [{ type: "text", text: "glm_key:1: made-up-key-123456\nkeys/api.example.com:1: made-up-key-of-another" }] });
    expect(said.content[0].text).toBe("glm_key:1: <a model key>\nkeys/api.example.com:1: <a model key>");
  });

  test("what is outside the folder is not read without a question", async () => {
    const home = path.relative(homedir(), path.join(top, "secret.txt"));
    for (const p of ["../secret.txt", path.join(top, "secret.txt"), `~/${home}`, "~", "~/.ssh", "file-link", "up", "up/secret.txt", "file-link:1-5", "up/a.zip:b/c.txt", "a.txt;../secret.txt", "a.txt ../secret.txt", "../*.txt", "up/*", "up/**/*.txt", "/etc/pass*", "dangling"]) {
      for (const t of ["read", "grep"]) expect([t, p, await classify(t, { path: p }, root)]).toEqual([t, p, { kind: "other", outside: true }]);
      expect([p, await classify("write", { path: p.split(";")[0] }, root)]).toEqual([p, { kind: "edit", outside: !p.startsWith("a.txt;") && !p.startsWith("a.txt ") }]);
    }
    expect(await classify("glob", { pattern: "../*" }, root)).toMatchObject({ outside: true });
    for (const p of ["a.txt", ".", "/", "own-link", "sub/../a.txt", root, `${root}/new.txt`, "new/deep.txt", "a.txt:2-3", "*.txt", "**/*", "x~y", "@types/a.d.ts", "[id]/page.tsx", "a#b"]) {
      expect([p, await classify("read", { path: p }, root)]).toEqual([p, { kind: "read", outside: false }]);
    }
    expect(await classify("grep", { pattern: "/etc" }, root)).toEqual({ kind: "search", outside: false });
    // a file that came with the message
    expect(await classify("read", { path: path.join(top, "secret.txt") }, root, [path.join(top, "secret.txt")])).toEqual({ kind: "read", outside: false });
    expect([nameOf("read", "other", true), nameOf("write", "edit", true)]).toEqual(["read (outside)", "write (outside)"]);
  });
  test("a folder with a space or a comma in its name: its own files are not outside", async () => {
    const own = path.join(top, "My Plants, (2)");
    mkdirSync(path.join(own, "src"), { recursive: true });
    for (const p of [own, `${own}/`, `${own}/a.txt`, `${own}/src/b.txt:2-3`, `${own}/**/*.ts`, `${own}/a.txt;${own}/src`, `~/${path.relative(homedir(), own)}/a.txt`, "a.txt"]) {
      expect([p, await classify("read", { path: p }, own)]).toEqual([p, { kind: "read", outside: false }]);
    }
    // the name of the folder in front opens nothing else
    for (const p of [`${own}/../secret.txt`, `${own} x/a.txt`, `${own}/a.txt;${top}/secret.txt`, `${own}/a.txt ../secret.txt`, `${own};../secret.txt`, path.join(top, "secret.txt")]) {
      expect([p, (await classify("read", { path: p }, own)).outside]).toEqual([p, true]);
    }
  });
  test("a path that says one thing and means another is refused", async () => {
    for (const p of [":/etc/x", ":~/.bashrc", ":../x", "@/etc/x", "@~/.bashrc", " ~/.bashrc", "~/.bashrc ", "\u00a0/etc/x", "[/etc/x#1F2E]", "[~/.bashrc#1F]", "file:///etc/x", "FILE:/etc/x", "\\\\?\\C:\\x", "a\u202egpj.sh", "a\nb", "a\u200bb", "\ufeffa"]) {
      for (const t of ["read", "grep", "write", "edit"]) expect([t, p, (await classify(t, { path: p }, root)).no]).toEqual([t, p, expect.stringContaining("not plainly a path")]);
    }
  });
  test("a name that omp finds in another spelling is looked at in that one", async () => {
    symlinkSync(path.join(top, "secret.txt"), path.join(root, "it\u2019s.txt"));
    symlinkSync("/dev/null", path.join(root, "e\u2019s"));
    expect((await classify("read", { path: "it's.txt" }, root)).outside).toBe(true);
    expect((await classify("read", { path: "e's" }, root)).no).toContain("not readable");
  });
  test("a file is read by its own name, not by the end of another one's", async () => {
    writeFileSync(path.join(root, "two words.txt"), "x");
    for (const p of ["a.txt", "a.txt:1-2", "sub", ".", "own-link", "a.txt;sub", "a.txt sub", "two words.txt", "a.txt:x/y", "*.none", "https://x.y", "a.txt;https://x.y", "it's.txt", "../secret.txt", "dangling"]) expect([p, await isThere(p, root)]).toEqual([p, true]);
    for (const p of ["x.txt", "ub/a.txt", "a.txt;x.txt", "words.txt", "nothing at all"]) expect([p, await isThere(p, root)]).toEqual([p, false]);
    const g = await play(TOOLS.all, { ok: true, why: "" });
    expect(await g.last("read", { path: "x.txt" })).toMatchObject({ block: true, reason: expect.stringContaining("there is no x.txt here") });
    expect(await g.last("write", { path: "x.txt" })).toBeUndefined();
  });
  test("a prompt names files of its own folder only", async () => {
    for (const t of ["look at @a.txt and @sub/x.ts.", "mail ann@example.com", "no names", "@own-link"]) expect(await ownMentions(t, root)).toBe(t);
    for (const t of ["look at @../secret.txt", '@"../secret.txt"', "(@~/.ssh/id_ed25519)", "@/etc/passwd", "see @file-link.", "@a.txt and @up/secret.txt", "@:~/x"]) expect(await ownMentions(t, root)).toBe(withoutMentions(t));
  });

  const play = async (tools: string[], answer: Answer, fence?: { root: string; also: string[] }) => {
    const pi = fakePi(), asked: any[] = [], resolved: any[] = [];
    gate({ ask: async (c) => (asked.push(c), answer), cwd: root, tools, clean: (s) => s.replaceAll("KEYKEYKEY", "<key>"), fence })(pi);
    const ctx = { resolveToolApproval: (...a: unknown[]) => resolved.push(a) };
    const approve = async (toolName: string, input: unknown, toolCallId = "c1") => {
      const n = resolved.length;
      pi.handlers.tool_approval_requested({ approvalId: "p", toolCallId, toolName, input }, ctx);
      while (resolved.length === n) await Bun.sleep(1);
      return resolved.at(-1);
    };
    const last = (toolName: string, input: unknown, toolCallId = "c1") => pi.handlers.tool_call_final({ toolCallId, toolName, input }, ctx);
    return { pi, asked, approve, last };
  };
  test("one yes is for one call with that very input", async () => {
    const g = await play(TOOLS.all, { ok: true, why: "" });
    expect(await g.approve("bash", { command: "ls" })).toEqual(["p", "once", undefined]);
    expect(await g.last("bash", { command: "ls" })).toBeUndefined();
    expect(g.asked.length).toBe(1);
    // the same call once more, and the same call with another input: asked again
    await g.last("bash", { command: "ls" });
    expect(g.asked.length).toBe(2);
    await g.approve("bash", { command: "ls" }, "c2");
    await g.last("bash", { command: "rm -r x" }, "c2");
    expect(g.asked.map((a) => a.input.command)).toEqual(["ls", "ls", "ls", "rm -r x"]);
  });
  test("a no comes with its reason, on both ways", async () => {
    const g = await play(TOOLS.all, { ok: false, why: "not today" });
    expect(await g.approve("write", { path: "x", content: "" })).toEqual(["p", "deny", { reason: "not today" }]);
    expect(await g.last("web_search", { query: "x" })).toMatchObject({ block: true, reason: expect.stringContaining("not today") });
    expect(await g.last("read", { path: "https://x.y" })).toMatchObject({ block: true });
    expect(await g.last("read", { path: "a.txt" })).toBeUndefined();
    expect(g.asked.map((a) => a.kind)).toEqual(["edit", "fetch", "fetch"]);
  });
  test("what nobody can allow is refused without a card", async () => {
    const plan = await play(TOOLS.plan, { ok: true, why: "" });
    for (const t of ["bash", "write", "edit", "web_search", "task", "eval"]) {
      expect(await plan.last(t, { path: "a.txt" })).toMatchObject({ block: true, reason: expect.stringContaining("not available") });
      expect((await plan.approve(t, {}))[1]).toBe("deny");
    }
    const fence = await play(TOOLS.fence, { ok: true, why: "" }, { root, also: [] });
    for (const t of ["bash", "web_search", "task"]) expect(await fence.last(t, {})).toMatchObject({ block: true });
    expect((await fence.approve("write", { path: "../out.txt" }))[1]).toBe("deny");
    expect(await fence.last("read", { path: "up/secret.txt" })).toMatchObject({ block: true, reason: expect.stringContaining("outside your folder") });
    // a name that only omp takes for one outside: no card for an admin to say yes to
    for (const p of ["~/.config/x", "~", "/etc/passwd"]) expect(await fence.last("read", { path: p })).toMatchObject({ block: true, reason: expect.stringContaining("outside your folder") });
    expect([plan.asked.length, fence.asked.length]).toEqual([0, 0]);
    expect((await fence.approve("write", { path: "new.txt" }))[1]).toBe("once");
  });
  test("a key that a command printed goes no further", async () => {
    const g = await play(TOOLS.all, { ok: true, why: "" });
    expect(g.pi.handlers.tool_result({ content: [{ type: "text", text: "it is KEYKEYKEY." }] })).toEqual({ content: [{ type: "text", text: "it is <key>." }] });
    expect(g.pi.handlers.tool_result({ content: [{ type: "text", text: "fine" }] })).toBeUndefined();
  });
});

describe("a fence", () => {
  test("the ways out", async () => {
    for (const p of ["../secret.txt", "..", "/", "/etc/passwd", "up", "up/secret.txt", "up/new.txt", "file-link", "dangling", "sub/../../secret.txt", "../ann-other/x.txt", `${"../".repeat(20)}etc/passwd`, "", " ", "a\0b", 7, null, undefined]) {
      await expect(inside(root, root, p)).rejects.toThrow();
    }
    await expect(inside(root, root, path.join(top, "secret.txt"))).rejects.toThrow("outside your folder");
  });
  test("what is inside", async () => {
    expect(await inside(root, root, "a.txt")).toBe(path.join(root, "a.txt"));
    expect(await inside(root, root, "own-link")).toBe(path.join(root, "a.txt"));
    expect(await inside(root, path.join(root, "sub"), "../new/deep/file")).toBe(path.join(root, "new/deep/file"));
    expect(await inside(root, root, "..foo")).toBe(path.join(root, "..foo"));
    expect(await inside(root, root, path.join(top, "secret.txt"), [path.join(top, "secret.txt")])).toBe(path.join(top, "secret.txt")); // a staged upload
  });
  test("its tools", async () => {
    const pi = fakePi(), seen: any[] = [];
    const natives = { grep: async (o: any) => (seen.push(o), { matches: [{ path: "a.txt", lineNumber: 2, line: "two" }] }), glob: async (o: any) => (seen.push(o), { matches: [{ path: "a.txt" }] }) };
    fenced(pi, { root, cwd: root, also: [], plan: false, natives });
    const call = async (n: string, p: object) => (await pi.tools[n].execute("c", p)).content[0].text as string;
    expect(await call("read", { path: "a.txt", offset: 2, limit: 1 })).toStartWith("2\ttwo\n[2 more lines");
    expect(await call("read", { path: "." })).toContain("sub/");
    expect(await call("write", { path: "deep/er/n.txt", content: "x x" })).toContain("wrote");
    await expect(call("edit", { path: "deep/er/n.txt", old_string: "x", new_string: "y" })).rejects.toThrow("2 times");
    await call("edit", { path: "deep/er/n.txt", old_string: "x", new_string: "$&", replace_all: true });
    expect(readFileSync(path.join(root, "deep/er/n.txt"), "utf8")).toBe("$& $&");
    expect(await call("grep", { pattern: "two" })).toBe("a.txt:2: two");
    expect(await call("glob", { pattern: "*.txt" })).toBe("a.txt");
    expect(seen.every((o) => o.followLinks === false && o.path === root)).toBe(true);
    for (const [n, p] of [["read", { path: "file-link" }], ["write", { path: "dangling", content: "x" }], ["write", { path: "../x", content: "x" }], ["edit", { path: "up/secret.txt", old_string: "S", new_string: "x" }], ["grep", { pattern: "S", path: ".." }], ["glob", { pattern: "../*" }], ["glob", { pattern: "/etc/*" }], ["glob", { pattern: "*", path: "up" }]] as const) await expect(call(n, p)).rejects.toThrow();
    expect(existsSync(path.join(top, "not-there"))).toBe(false);
    expect(readFileSync(path.join(top, "secret.txt"), "utf8")).toBe("SECRET");
    const plan = fakePi();
    fenced(plan, { root, cwd: root, also: [], plan: true, natives });
    expect(Object.keys(plan.tools).sort()).toEqual(["glob", "grep", "read"]);
  });
  test("a file named with @ in a prompt is not read by omp itself", () => {
    // omp's own rule (src/utils/file-mentions.ts), so a change there is seen here
    const theirs = (t: string) => [...t.matchAll(/@(?:"([^"]+)"|'([^']+)'|([^\s@]+))/g)].filter((m) => m.index === 0 || /[\s([{<"'`]/.test(t[m.index - 1]!));
    for (const t of ["@/etc/passwd", "see @../x and (@y)", '@"/etc/pass wd"', "\n@x", "`@x`", "<@/x>", "@ @x", "[@x](@y)"]) {
      expect(theirs(t).length).toBeGreaterThan(0);
      expect(theirs(withoutMentions(t))).toEqual([]);
    }
    for (const t of ["@@/etc/x", "(@@@x)"]) expect(theirs(withoutMentions(t))).toEqual([]); // breaking one must not make one
    expect(withoutMentions("mail ann@example.com")).toBe("mail ann@example.com");
  });
});

describe("a command", () => {
  const make = (env: Record<string, string> = {}) => {
    const pi = fakePi(), marks: [number, boolean][] = [];
    bash(pi, { cwd: root, env, given: { PATH: process.env.PATH!, HOME: top, PI_CODING_AGENT_DIR: "/x", BUN_X: "1" }, mark: (pid, on) => marks.push([pid, on]) });
    return { marks, run: async (p: object, s?: AbortSignal) => { const r = await pi.tools.bash.execute("c", p, s); return { text: r.content[0].text as string, bad: r.isError === true }; } };
  };
  test("runs in its folder with the turn's variables and none of the host's", async () => {
    const b = make({ COLOR: "blue" });
    expect(await b.run({ command: "pwd; echo $COLOR" })).toEqual({ text: `${root}\nblue`, bad: false });
    expect((await b.run({ command: "pwd", cwd: "sub" })).text).toBe(path.join(root, "sub"));
    expect((await b.run({ command: "env" })).text).not.toMatch(/PI_|BUN_/);
    expect(commandEnv({ A: "1" }, { A: "2" }).A).toBe("2");
    expect(b.marks.map((m) => m[1])).toEqual([true, false, true, false, true, false]);
  });
  test("says how it ended", async () => {
    const b = make();
    expect(await b.run({ command: "echo out; echo err >&2; exit 3" })).toMatchObject({ text: expect.stringMatching(/out[\s\S]*err[\s\S]*\[exit code 3]|err[\s\S]*out[\s\S]*\[exit code 3]/), bad: true });
    expect(await b.run({ command: "true" })).toEqual({ text: "(no output)", bad: false });
    expect((await b.run({ command: "sleep 9", timeout: 1 })).text).toBe("[stopped after 1 s]");
    expect((await b.run({ command: "cat" })).text).toBe("(no output)"); // nobody types here
  });
  test("a stop ends everything it started", async () => {
    const b = make(), stop = new AbortController();
    const r = b.run({ command: "sleep 300 & echo $! > pid; sleep 300" }, stop.signal);
    while (!existsSync(path.join(root, "pid")) || !readFileSync(path.join(root, "pid"), "utf8").trim()) await Bun.sleep(10);
    stop.abort();
    expect(await r).toEqual({ text: "[stopped by the person]", bad: true });
    const pid = Number(readFileSync(path.join(root, "pid"), "utf8"));
    // killed at once, but it stays in the list until its new parent has looked
    const gone = () => {
      try {
        return process.kill(pid, 0) && false;
      } catch {
        return true;
      }
    };
    for (const t = performance.now(); !gone() && performance.now() - t < 30_000; ) await Bun.sleep(20);
    expect(gone()).toBe(true);
    expect(running.size).toBe(0);
  });
  test("no output is lost when this process is busy as the command ends", async () => {
    const b = make();
    const r = b.run({ command: "seq 1 5000; sleep 0.1; echo the end" });
    await Bun.sleep(60);
    for (const t = performance.now(); performance.now() - t < 700; ); // another session keeps the only thread
    expect((await r).text).toEndWith("5000\nthe end");
  });
  test("a lot of output, and something left in the background", async () => {
    const b = make();
    const long = (await b.run({ command: "yes 1234567 | head -n 200000; echo the end" })).text;
    expect(long.length).toBeLessThan(51_000);
    expect(long).toStartWith("[");
    expect(long).toEndWith("the end");
    // it does not wait for the ten minutes (the test's own limit is far below that)
    const { text } = await b.run({ command: "sleep 600 & echo started $!" });
    expect(text).toMatch(/^started \d+$/);
    process.kill(Number(text.split(" ")[1]));
  });
});

test("a stopped turn that hangs is left behind, others end by themselves", async () => {
  const never = new Promise(() => {});
  const stop = new AbortController();
  setTimeout(() => stop.abort(), 20);
  const t = performance.now();
  expect(await endsInTime(never, stop.signal, 50)).toBe(false);
  expect(performance.now() - t).toBeGreaterThan(60);
  expect(await endsInTime(never, stop.signal, 10)).toBe(false); // stopped before it began
  expect(await endsInTime(Bun.sleep(30), stop.signal, 5000)).toBe(true);
  expect(await endsInTime(Bun.sleep(30), new AbortController().signal, 1)).toBe(true); // nobody stopped it
  expect(endsInTime(Promise.reject(new Error("x")), stop.signal, 50)).rejects.toThrow("x");
});

test("a refusal is cut to its status and words, without the rest of the JSON and without omp's file of the request", () => {
  const at = "/home/ann/.omp/logs/http-400-requests/1-x.json";
  expect(refusal(`400 {"type":"error","error":{"message":"too many pictures"}}\nraw-http-request=${at}`)).toEqual({ text: '400 {"message":"too many pictures"}', dump: at });
  expect(refusal("400 {not JSON}\nraw-http-request-save-failed=no space")).toEqual({ text: "400 {not JSON}" });
  expect(refusal("terminated")).toEqual({ text: "terminated" });
});

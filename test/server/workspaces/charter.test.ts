// The team charter (#4): what is read from it, the checker's errors, the homes it gives, and reading it again without
// losing what somebody changed in the app. Every charter here is written into a temp folder with homes beside it: no
// member of these tests has a folder in this machine's home.
import { beforeEach, describe, expect, setDefaultTimeout, test } from "bun:test";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { checkTeamFile } from "../../../server/herdr/team-check";
import { listImports } from "../../../server/workspaces/imports";
import { readTeams, soulText } from "../../../server/workspaces/teams";
import { readCharter, startCharter, takeCharter } from "../../../server/workspaces/charter-start";
import { addMemberText, charterAddMember } from "../../../server/workspaces/charter-write";
import { charterTeam, createBot, deleteWorkspace, getWorkspace, importWorkspace, joinMember, listWorkspaces, memberAt, placeFor, updateBot } from "../../../server/workspaces/workspaces";
setDefaultTimeout(60_000); // git and other servers' starts run in here: past bun's 5 s on a busy machine

const SHIPPED = join(import.meta.dir, "..", "..", "..", "charter");
let root = "", charter = "", team = "";
const put = (file: string, text: string) => (mkdirSync(dirname(file), { recursive: true }), writeFileSync(file, text));
const config = (name: string, text: string) => put(join(charter, "oracles", name, "config.yaml"), text);
const teamFile = (text: string, name = "cats") => put(join(charter, "teams", `${name}.yaml`), text);
const home = (name: string) => join(team, name);
const agents = (name: string) => readFileSync(join(home(name), "AGENTS.md"), "utf8");
const bot = (name: string, ws = "cats") => getWorkspace(ws)!.bots.find((b) => b.member === name || b.name === name)!;
const git = (dir: string, ...args: string[]) => Bun.spawnSync(["git", "-C", dir, ...args], { stdout: "pipe", stderr: "pipe" }).stdout.toString().trim();
const TWO = (more = "") => `name: Cats\npurpose: two cats\nlead: ada\nbodies: ${team}/{name}\n${more}members:\n  - name: ada\n    role: Leads\n  - name: bo\n    role: Builds\n`;

beforeEach(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "purr-charter-")));
  charter = join(root, "shipped");
  team = join(root, "team");
  process.env.PURRBOT_DATA_DIR = join(root, "config");
  delete process.env.PURRBOT_PLUGIN_DIRS; // purrclaws' own plugins: thClaws is one
  teamFile(TWO());
  config("ada", 'display: Ada\naliases: [เอดา]\nengine: thclaws\nmodel: zai/glm-test\nsoul: |\n  You are Ada.\n\n  You never guess.\n');
  config("bo", "engine: omp\nsoul: You are Bo, who builds.\n");
});

describe("reading", () => {
  test("a member's engine, model, soul, names and home", () => {
    const [t] = readTeams(charter).teams;
    expect(t).toMatchObject({ name: "Cats", lead: "ada", bodies: `${team}/{name}` });
    expect(t.members[0]).toMatchObject({ name: "ada", display: "Ada", aliases: ["เอดา"], engine: "thclaws", model: "zai/glm-test", soul: "You are Ada.\n\nYou never guess.", body: home("ada"), home: true, lead: true, exists: false });
    expect(t.members[1]).toMatchObject({ name: "bo", display: null, engine: "omp", model: null, soul: "You are Bo, who builds.", home: true, lead: false });
  });

  test("engine: the member's config wins over its line, the line over the team; the team's model goes with the team's engine", () => {
    teamFile(`name: Cats\nengine: omp\nmodel: zai/team\nbodies: ${team}/{name}\nmembers:\n  - name: ada\n    engine: omp\n  - name: bo\n    engine: thclaws\n  - name: cy\n`);
    config("bo", "soul: You are Bo.\n");
    const [ada, bo, cy] = readTeams(charter).teams[0].members;
    expect([ada.engine, ada.model]).toEqual(["thclaws", "zai/glm-test"]);
    expect([bo.engine, bo.model]).toEqual(["thclaws", null]);
    expect([cy.engine, cy.model]).toEqual(["omp", "zai/team"]);
  });

  test("what a person may write by hand: a number as a name, names on one line, a list with a dash too many, a file with nothing in it", () => {
    teamFile(`name: 42\npurpose: 2027\nbodies: ${team}/{name}\nmembers:\n  - name: 7\n  - name: ada\n    machine: 5\n  -\n  - just words\n`);
    config("ada", "aliases: เอดา, Ada of Cats\nsoul: [one, two]\n");
    config("7", "# nothing here yet\n");
    const [t] = readTeams(charter).teams;
    // a number that went on into a workspace file made the server refuse its own answer: the team could not be opened
    expect([t.name, t.purpose]).toEqual(["42", undefined]);
    expect(t.members.map((m) => [m.name, m.aliases, m.soul, m.machine])).toEqual([["7", [], null, null], ["ada", ["เอดา", "Ada of Cats"], null, null]]);
  });

  test("a fleet charter stays as it was: soul: is a repo there, no home is made, the soul is its CLAUDE.md", () => {
    const repo = join(root, "repo-oracle");
    put(join(repo, "CLAUDE.md"), "# Repo\n\nThe soul in the repo.\n");
    teamFile("name: Fleet\nbodies: repo\nmembers:\n  - name: repo-oracle\n    role: old\n", "fleet");
    config("repo-oracle", `soul: ${repo}\n`);
    expect(soulText("{ghq}/github.com/x/y-oracle")).toBeNull();
    expect(soulText("~/x")).toBeNull();
    expect(readTeams(charter).teams.find((t) => t.name === "Fleet")!.members[0]).toMatchObject({ body: repo, home: false, soul: null, engine: null });
    const ws = importWorkspace({ type: "charter", path: charter, team: "Fleet", save: true });
    expect(ws.bots[0]).toMatchObject({ soul: "# Repo\n\nThe soul in the repo.\n", cwd: repo });
    expect(existsSync(join(repo, "AGENTS.md"))).toBe(false);
    expect(existsSync(join(repo, ".purrbot"))).toBe(false);
  });

  test("the shipped charter: five members, three on thClaws and two on omp, each with a job in both languages and a soul that fits", () => {
    expect(checkTeamFile(SHIPPED)).toMatchObject({ type: "charter", ok: true, teams: 1, bots: 5, lines: [] });
    const [t] = readTeams(SHIPPED).teams;
    expect(t.members.map((m) => m.engine).sort()).toEqual(["omp", "omp", "thclaws", "thclaws", "thclaws"]);
    expect(t.members.filter((m) => m.lead).map((m) => m.name)).toEqual(["siam"]);
    for (const m of t.members) {
      expect(m.role).toMatch(/^[A-Za-z][^·]+ · .*[\u0E00-\u0E7F]/);
      expect(m.soul!.length).toBeGreaterThan(300);
      expect(m.soul!.length).toBeLessThan(2000);
      expect(m.soul).toContain(`You are ${m.display}`);
      expect(m.soul).toContain("You never");
      expect(m.home && existsSync(m.icon!)).toBe(true);
      expect(m.aliases[0]).toMatch(/[\u0E00-\u0E7F]/);
    }
  });
});

describe("the checker", () => {
  const texts = (dir = charter, t?: string) => checkTeamFile(dir, t).lines.map((l) => `${l.level} ${l.where}: ${l.text}`);

  test("an engine this server does not have is an error that lists the known ones, wherever it is written", () => {
    config("bo", "engine: gpt\nsoul: You are Bo.\n");
    const [line] = texts();
    expect(line).toMatch(/^error oracles\/bo\/config\.yaml engine: engine "gpt" is not one of: .*thclaws.*omp/);
    expect(checkTeamFile(charter).ok).toBe(false);
    expect(() => importWorkspace({ type: "charter", path: charter, team: "Cats" })).toThrow('engine "gpt" is not one of:');
    config("bo", "soul: You are Bo.\n");
    teamFile(TWO("engine: nope\n"));
    expect(texts()[0]).toStartWith('error teams/cats.yaml engine: engine "nope" is not one of:');
  });

  test("the same for a team file (fleet format), its bots and its defaults", () => {
    const f = join(root, "team.yaml");
    writeFileSync(f, "defaults: { engine: omp, model: zai/glm-test }\nbots:\n  - { name: A, soul: hi }\n  - { name: B, soul: hi, engine: thclaws }\n  - { name: C, soul: hi, engine: gpt }\n");
    const r = checkTeamFile(f);
    expect(r.ok).toBe(false);
    expect(r.lines).toHaveLength(1);
    expect(r.lines[0]).toMatchObject({ level: "error", where: "bots[2] C.engine" });
    expect(r.lines[0].text).toMatch(/^engine "gpt" is not one of: .*thclaws/);
    expect(() => importWorkspace({ type: "fleet", path: f })).toThrow('C: engine "gpt" is not one of:');
    writeFileSync(f, `defaults: { engine: omp, model: zai/glm-test }\nbots:\n  - { name: A, soul: hi, cwd: ${team}/a }\n  - { name: B, soul: hi, engine: thclaws, cwd: ${team}/b }\n`);
    expect(checkTeamFile(f).lines).toEqual([]);
    const ws = importWorkspace({ type: "fleet", path: f, name: "Fleet", save: true });
    expect(ws.bots.map((b) => [b.engine, b.model])).toEqual([["omp", "zai/glm-test"], ["thclaws", undefined]]);
    expect(readFileSync(join(team, "a", "AGENTS.md"), "utf8")).toContain("hi");
  });

  test("a Claude name as the model of thClaws, and a long run that cannot live in a pane, are warnings", () => {
    config("bo", "engine: thclaws\nmodel: sonnet\nsleep: longrun\nsoul: You are Bo.\n");
    const r = checkTeamFile(charter);
    expect(r.ok).toBe(true);
    expect(r.lines.map((l) => l.where)).toEqual(["oracles/bo/config.yaml model", "oracles/bo/config.yaml sleep"]);
  });

  test("broken YAML, a member twice, two members in one folder, nobody's folder, a team that is not there", () => {
    config("bo", "engine: [omp\n");
    expect(texts()[0]).toMatch(/^error oracles\/bo\/config\.yaml: YAML does not parse/);
    config("bo", `body: ${home("ada")}\n`);
    expect(texts()).toContain(`error teams/cats.yaml members[1] bo: has the same folder as ada: ${home("ada")}`);
    teamFile("name: Cats\nmembers:\n  - name: ada\n  - name: ada\n");
    expect(texts().some((l) => l.startsWith("warning teams/cats.yaml members[0] ada: has no folder"))).toBe(true);
    expect(texts()).toContain("error teams/cats.yaml members[1] ada: is in the list twice");
    expect(texts(charter, "Dogs")).toEqual([`error teams/: no team "Dogs" in ${charter}`]);
    expect(checkTeamFile(root).lines[0].text).toContain("not a charter: no teams/ in");
  });

  test("a dash with nothing behind it, a text that is a list, a folder that is no whole path, a name with a slash: said, never a crash", () => {
    teamFile(`name: Cats\nbodies: ${team}/{name}\nmembers:\n  - name: ada\n  -\n  - name: ../oops\n  - role: nobody\n`);
    config("ada", "soul: [one, two]\nmodel: 5\n");
    expect(texts()).toEqual([
      "error oracles/ada/config.yaml soul: must be text",
      "error oracles/ada/config.yaml model: must be text",
      "error teams/cats.yaml members[1]: must be a map (name:, role:, ...)",
      "error teams/cats.yaml members[2] ../oops: a member's name is a folder's name too: no / in it, and not only dots",
      "error teams/cats.yaml members[3]: needs a name",
    ]);
    teamFile("name: Cats\nbodies: team/{name}\nmembers:\n  - name: bo\n");
    expect(texts()).toEqual(['error teams/cats.yaml members[0] bo: its folder "team/bo" is not an absolute path (/... or ~/...)']);
    // every key of a member is optional, so a file without any is no mistake
    teamFile(TWO());
    config("ada", "");
    config("bo", "# later\n");
    expect(texts()).toEqual([]);
  });

  test("the fleet's teams/ is no mistake: a file that is no team, a team with nobody yet, one member in two teams", () => {
    teamFile("projects:\n  - one\n", "a-list");
    teamFile("name: Later\nmembers: []\n", "later");
    teamFile(`name: Dogs\nbodies: ${team}/{name}\nmembers:\n  - name: bo\n  - name: rex\n`, "dogs");
    expect(texts()).toEqual(["warning teams/a-list.yaml members: no members: list", "warning teams/later.yaml members: must be a list with somebody in it"]);
    const all = importWorkspace({ type: "charter", path: charter, name: "Fleet" });
    expect(all.bots.map((b) => b.id)).toEqual(["cats-ada", "cats-bo", "dogs-bo", "dogs-rex"]);
    // somebody asks for that team: then it is one
    expect(texts(charter, "Later")).toEqual(["error teams/later.yaml members: must be a list with somebody in it"]);
    expect(texts(charter, "Dogs")).toEqual([]);
    // two members with one folder between them, in two teams: they would share their chats
    config("rex", `body: ${home("ada")}\n`);
    expect(texts().at(0)).toStartWith("warning teams/dogs.yaml members[1] rex: has the same folder as ada in teams/cats.yaml");
  });

  test("a copied team file that kept the name would be read as one team with the first", () => {
    teamFile(TWO(), "dogs");
    expect(texts()).toEqual(['error teams/dogs.yaml name: "Cats" is the name of teams/cats.yaml too: give one of them another']);
    expect(() => importWorkspace({ type: "charter", path: charter, team: "Cats" })).toThrow("is the name of teams/cats.yaml too");
  });
});

describe("homes", () => {
  test("each member gets its folder, its soul as AGENTS.md with CLAUDE.md on the same text, its name and face, and who else is there", () => {
    put(join(charter, "oracles", "ada", "icon.jpg"), "a face");
    const ws = importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    expect(ws.bots[0]).toMatchObject({ id: "cats-ada", name: "Ada", member: "ada", title: "Leads", chief: true, engine: "thclaws", model: "zai/glm-test", aliases: ["เอดา"], cwd: home("ada") });
    expect(agents("ada")).toBe("# Ada · Leads\n\nYou are Ada.\n\nYou never guess.\n\n## The team: Cats\n\n- bo: Builds\n");
    expect(agents("bo")).toContain("- Ada (lead): Leads");
    expect(lstatSync(join(home("ada"), "CLAUDE.md")).isSymbolicLink()).toBe(true);
    expect(readFileSync(join(home("ada"), "CLAUDE.md"), "utf8")).toBe(agents("ada"));
    expect(JSON.parse(readFileSync(join(home("ada"), ".purrbot", "bot.json"), "utf8"))).toMatchObject({ name: "Ada", icon: "icon.jpg" });
    expect(readFileSync(join(home("ada"), ".purrbot", "icon.jpg"), "utf8")).toBe("a face");
  });

  test("on a disk that knows no links CLAUDE.md is a copy, and follows a new soul like AGENTS.md", () => {
    const read = () => importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    const claude = join(home("bo"), "CLAUDE.md");
    read();
    rmSync(claude);
    writeFileSync(claude, agents("bo"));
    config("bo", "engine: omp\nsoul: You are Bo, and you test.\n");
    read();
    expect(agents("bo")).toContain("and you test");
    expect(readFileSync(claude, "utf8")).toBe(agents("bo"));
  });

  test("a folder that has an AGENTS.md or a CLAUDE.md of its own keeps it, and gets nothing beside it", () => {
    put(join(home("ada"), "AGENTS.md"), "mine\n");
    put(join(home("bo"), "CLAUDE.md"), "mine too\n");
    importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    expect(agents("ada")).toBe("mine\n");
    expect(existsSync(join(home("ada"), "CLAUDE.md"))).toBe(false);
    expect(readFileSync(join(home("bo"), "CLAUDE.md"), "utf8")).toBe("mine too\n");
    expect(existsSync(join(home("bo"), "AGENTS.md"))).toBe(false);
  });

  test("a preview writes nothing", () => {
    expect(importWorkspace({ type: "charter", path: charter, team: "Cats" }).bots).toHaveLength(2);
    expect(existsSync(team)).toBe(false);
    expect(listWorkspaces()).toEqual([]);
  });

  test("a soul changed in the app goes on into AGENTS.md, unless somebody wrote in that file", () => {
    importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    updateBot("cats", "cats-ada", { soul: "You are Ada, and you sing." });
    expect(agents("ada")).toContain("and you sing");
    writeFileSync(join(home("ada"), "AGENTS.md"), "written by hand\n");
    updateBot("cats", "cats-ada", { soul: "Another one." });
    expect(agents("ada")).toBe("written by hand\n");
    // a new name or job reaches the others
    updateBot("cats", "cats-ada", { title: "Sings" });
    expect(agents("bo")).toContain("- Ada (lead): Sings");
  });

  test("New bot in a team: its engine is checked, its soul is in its folder", () => {
    importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    expect(() => createBot({ name: "Cy", workspace: "cats", engine: "gpt", cwd: join(root, "cy") })).toThrow("is not one of:");
    const { bot: b } = createBot({ name: "Cy", workspace: "cats", engine: "omp", soul: "You are Cy.", cwd: join(root, "cy") });
    expect(b.engine).toBe("omp");
    expect(readFileSync(join(root, "cy", "AGENTS.md"), "utf8")).toContain("You are Cy.");
    expect(agents("ada")).toContain("- Cy");
  });

  test("a home that cannot be written is said and does not keep the others from theirs", () => {
    put(home("ada"), "a file where the folder should be");
    const ws = importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    expect(ws.changes).toHaveLength(1);
    expect(ws.changes![0]).toMatch(/^Ada: its home .*\/ada could not be written, so its engine does not know who it is \(EEXIST/);
    expect(agents("bo")).toContain("You are Bo");
    // somebody who edits that member hears it too; an edit of another one works
    expect(() => updateBot("cats", "cats-bo", { title: "Tests" })).not.toThrow();
    rmSync(home("ada"));
    expect(importWorkspace({ type: "charter", path: charter, workspace: "cats", save: true }).changes).toEqual([]);
    expect(agents("ada")).toContain("- bo: Tests");
  });

  test("a new soul that cannot reach a home, because somebody wrote in its AGENTS.md, is said; moved away, it is written again", () => {
    importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    writeFileSync(join(home("bo"), "AGENTS.md"), "written by hand\n");
    config("bo", "engine: omp\nsoul: You are Bo, and you test.\n");
    const read = () => importWorkspace({ type: "charter", path: charter, workspace: "cats", save: true }).changes;
    expect(read()).toEqual(["bo: a new soul", `bo: the AGENTS.md (or CLAUDE.md) in ${home("bo")} is somebody's own text and stays, so this soul is not in it`]);
    expect(agents("bo")).toBe("written by hand\n");
    expect(read()).toEqual([]); // said once
    renameSync(join(home("bo"), "AGENTS.md"), join(home("bo"), "mine.md"));
    expect(read()).toEqual([]);
    expect(agents("bo")).toContain("and you test");
  });

  test("another name or picture in the charter reaches the home; one that somebody chose on the page stays", () => {
    const read = () => importWorkspace({ type: "charter", path: charter, team: "Cats", save: true }).changes;
    const own = (f: string) => join(home("ada"), ".purrbot", f), json = () => JSON.parse(readFileSync(own("bot.json"), "utf8"));
    put(join(charter, "oracles", "ada", "icon.jpg"), "a face");
    read();
    config("ada", "display: Ada Lovelace\nengine: thclaws\nmodel: zai/glm-test\naliases: [เอดา]\nsoul: |\n  You are Ada.\n\n  You never guess.\n");
    renameSync(join(charter, "oracles", "ada", "icon.jpg"), join(charter, "oracles", "ada", "icon.png"));
    writeFileSync(join(charter, "oracles", "ada", "icon.png"), "another face");
    expect(read()).toEqual(['Ada Lovelace: name "Ada" → "Ada Lovelace"', "Ada Lovelace: a new picture"]);
    expect(json()).toMatchObject({ name: "Ada Lovelace", icon: "icon.png" });
    expect(readdirSync(join(home("ada"), ".purrbot")).sort()).toEqual(["bot.json", "icon.png"]);
    expect(readFileSync(own("icon.png"), "utf8")).toBe("another face");
    expect(read()).toEqual([]);
    // the page's own picture (PUT /api/bots/icon writes it there) and a name in the file by hand
    writeFileSync(own("icon.png"), "chosen on the page");
    writeFileSync(own("bot.json"), JSON.stringify({ ...json(), name: "Countess" }));
    writeFileSync(join(charter, "oracles", "ada", "icon.png"), "a third face");
    expect(read()).toEqual([]);
    expect(readFileSync(own("icon.png"), "utf8")).toBe("chosen on the page");
    expect(json().name).toBe("Countess");
    // taken away on the page: it does not come back with the next start
    const { icon: _, ...without } = json();
    writeFileSync(own("bot.json"), JSON.stringify(without));
    rmSync(own("icon.png"));
    expect(read()).toEqual([]);
    expect(existsSync(own("icon.png"))).toBe(false);
  });

  test("names without English letters: everybody has an id of their own, and keeps it when the list gets another order", () => {
    const file = (names: string[]) => teamFile(`name: Cats\nbodies: ${team}/{name}\nmembers:\n${names.map((n) => `  - name: ${n}\n    role: ${n} works\n`).join("")}`);
    file(["สยาม", "มณี"]);
    const first = importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
    expect(first.bots.map((b) => [b.id, b.name])).toEqual([["cats", "สยาม"], ["cats-2", "มณี"]]);
    updateBot("cats", "cats", { soul: "I am สยาม." });
    updateBot("cats", "cats-2", { soul: "I am มณี." });
    file(["โกนจา", "มณี", "สยาม"]);
    const again = importWorkspace({ type: "charter", path: charter, workspace: "cats", save: true });
    expect(again.changes).toEqual(["โกนจา joined"]);
    expect(again.bots.map((b) => [b.id, b.name, b.soul, b.cwd])).toEqual([["cats-2-2", "โกนจา", undefined, home("โกนจา")], ["cats-2", "มณี", "I am มณี.", home("มณี")], ["cats", "สยาม", "I am สยาม.", home("สยาม")]]);
  });
});

describe("the first start", () => {
  const start = () => startCharter({ PURRBOT_CHARTER: charter, PURRBOT_CHARTER_HOME: join(root, "charter") });
  const mine = () => join(root, "charter");

  test("nothing set, nothing done", () => {
    expect(startCharter({})).toEqual([]);
    expect(listWorkspaces()).toEqual([]);
  });

  test("copies a charter that is no repository of its own, makes the copy one, and brings the team", () => {
    const lines = start();
    expect(lines).toEqual([`${mine()}: made from ${charter}, a git repository of its own`, "Cats: 2 members on thclaws, omp, new here"]);
    expect(git(mine(), "log", "--format=%s")).toBe("The team charter that came with purrclaws");
    expect(git(mine(), "status", "--porcelain")).toBe("");
    expect(listWorkspaces()).toMatchObject([{ id: "cats", name: "Cats", source: { type: "charter", path: mine() }, bots: 2 }]);
    expect(agents("ada")).toContain("You never guess.");
    // the copy is a person's to change, also when the original is read-only
    writeFileSync(join(mine(), "teams", "cats.yaml"), "x");
  });

  test("a charter that is a repository already is used where it is", () => {
    git(charter, "init", "-q");
    expect(start()).toEqual(["Cats: 2 members on thclaws, omp, new here"]);
    expect(existsSync(mine())).toBe(false);
    expect(getWorkspace("cats")!.source.path).toBe(charter);
  });

  test("a second start changes nothing, and a newer original never writes over the copy", () => {
    start();
    config("bo", "engine: thclaws\nsoul: from a newer image\n");
    expect(start()).toEqual(["Cats: 2 members on thclaws, omp, nothing changed"]);
    expect(bot("bo").engine).toBe("omp");
    expect(git(mine(), "rev-list", "--count", "HEAD")).toBe("1");
  });

  test("a server that has teams of its own is left alone", () => {
    const f = join(root, "own.yaml");
    writeFileSync(f, `bots:\n  - { name: A, soul: hi, cwd: ${team}/a }\n`);
    importWorkspace({ type: "fleet", path: f, name: "Own", save: true });
    expect(start().at(-1)).toContain("not read, this server has teams already");
    expect(listWorkspaces().map((w) => w.id)).toEqual(["own"]);
  });

  test("a folder that is no charter, on either side, is said and stops nothing", () => {
    expect(startCharter({ PURRBOT_CHARTER: join(root, "nowhere") })[0]).toContain("has no teams/ folder");
    put(join(mine(), "notes.txt"), "a person's own folder");
    expect(start()[0]).toContain("is not a charter (no teams/ in it): move it away, or set PURRBOT_CHARTER_HOME");
    expect(() => takeCharter(charter, mine())).toThrow();
  });

  test("a start that was stopped half way is finished by the next one", () => {
    // stopped while it copied: half of it, under the name for a half one
    put(join(mine(), ".purrclaws-part", "teams", "cats.yaml"), "name: Ca");
    expect(start().at(-1)).toBe("Cats: 2 members on thclaws, omp, new here");
    expect(readdirSync(mine()).sort()).toEqual([".git", "oracles", "teams"]);
    expect(git(mine(), "status", "--porcelain")).toBe("");
    // stopped while the finished copy moved up: some of it is there already
    rmSync(join(root, "config"), { recursive: true });
    mkdirSync(join(mine(), ".purrclaws-ready"));
    renameSync(join(mine(), "teams"), join(mine(), ".purrclaws-ready", "teams"));
    expect(start().at(-1)).toBe("Cats: 2 members on thclaws, omp, new here");
    expect(readdirSync(mine()).sort()).toEqual([".git", "oracles", "teams"]);
    // stopped between the team and the record of its import: the charter is still this team's
    rmSync(join(root, "config", "workspaces", "imports"), { recursive: true });
    expect(start().at(-1)).toBe("Cats: 2 members on thclaws, omp, nothing changed");
    expect(listImports()).toMatchObject([{ workspace: "cats", team: "Cats", file: "cats.yaml" }]);
  });

  test("two servers that start on one empty home at the same moment: one makes the team, the other finds it", async () => {
    const one = `const { startCharter } = await import(${JSON.stringify(join(SHIPPED, "..", "server", "workspaces", "charter-start.ts"))}); console.log(JSON.stringify(startCharter()));`;
    const env = { PATH: process.env.PATH!, HOME: root, PURRBOT_DATA_DIR: join(root, "config"), PURRBOT_CHARTER: charter, GIT_CONFIG_GLOBAL: "/dev/null" };
    const all = Array.from({ length: 4 }, () => Bun.spawn([process.execPath, "-e", one], { env, stdout: "pipe", stderr: "pipe" }));
    const said = (await Promise.all(all.map((p) => new Response(p.stdout).text()))).map((t) => JSON.parse(t) as string[]).sort((a, b) => b.length - a.length);
    expect(said).toEqual([[`${mine()}: made from ${charter}, a git repository of its own`, "Cats: 2 members on thclaws, omp, new here"], ...Array.from({ length: 3 }, () => ["Cats: 2 members on thclaws, omp, nothing changed"])]);
    expect(git(mine(), "status", "--porcelain")).toBe("");
    expect(git(mine(), "rev-list", "--count", "HEAD")).toBe("1");
    // a lock that a killed start left behind an hour ago is nobody's
    let quickest = Infinity;
    for (let n = 0; n < 5 && quickest > 4500; n++) {
      mkdirSync(join(root, "config", "charter.lock"));
      utimesSync(join(root, "config", "charter.lock"), new Date(Date.now() - 3_600_000), new Date(Date.now() - 3_600_000));
      const t0 = Date.now();
      expect(start().at(-1)).toContain("nothing changed");
      quickest = Math.min(quickest, Date.now() - t0);
      expect(existsSync(join(root, "config", "charter.lock"))).toBe(false);
    }
    expect(quickest).toBeLessThan(4500); // not waited for (a busy machine only makes some of them slower)
  });

  test("a copy whose first commit did not happen gets it, also below a folder that is a repository", () => {
    git(root, "init", "-q");
    git(root, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "a home folder in git");
    put(join(mine(), "teams", "cats.yaml"), TWO());
    git(mine(), "init", "-q");
    start();
    expect(git(mine(), "log", "--format=%s")).toBe("The team charter that came with purrclaws");
  });

  test("a machine without git has the team too; what is missing is said", () => {
    const put = `const { startCharter } = await import(${JSON.stringify(join(SHIPPED, "..", "server", "workspaces", "charter-start.ts"))}); console.log(JSON.stringify(startCharter()));`;
    const r = Bun.spawnSync([process.execPath, "-e", put], { env: { PATH: "/nowhere", HOME: root, PURRBOT_DATA_DIR: join(root, "config"), PURRBOT_CHARTER: charter }, stdout: "pipe", stderr: "pipe" });
    const lines = JSON.parse(r.stdout.toString()) as string[];
    expect(lines[0]).toBe(`${mine()}: made from ${charter}`);
    expect(lines[1]).toStartWith(`${mine()} has no history, so nobody can add a member on the page: git did not start: `);
    expect(lines[2]).toBe("Cats: 2 members on thclaws, omp, new here");
  });

  test.skipIf(process.getuid?.() === 0)("a home folder nobody may write in: the server starts, and the next start makes up for it", () => {
    mkdirSync(team);
    chmodSync(team, 0o555);
    expect(start().at(-1)).toMatch(/^Cats: 2 members on thclaws, omp, new here; Ada: its home .* could not be written.*EACCES.*; bo: its home /);
    chmodSync(team, 0o755);
    expect(start()).toEqual(["Cats: 2 members on thclaws, omp, nothing changed"]);
    expect(agents("ada")).toContain("You never guess.");
  });
});

describe("another name", () => {
  const dir = () => join(root, "charter"), file = (n: string) => join(dir(), "teams", `${n}.yaml`);
  const start = () => startCharter({ PURRBOT_CHARTER: charter, PURRBOT_CHARTER_HOME: dir() });
  const called = (name: string) => TWO().replace("name: Cats", `name: ${name}`);
  beforeEach(() => void start());

  test("for the team: the same workspace with its new name, once and not a second team beside it", () => {
    updateBot("cats", "cats-bo", { soul: "My own Bo." });
    writeFileSync(file("cats"), called("แก๊งแมว"));
    expect(start()).toEqual(['แก๊งแมว: 2 members on thclaws, omp; the team is called "แก๊งแมว" now (it was "Cats")']);
    expect(listWorkspaces()).toMatchObject([{ id: "cats", name: "แก๊งแมว", bots: 2 }]);
    expect(getWorkspace("cats")!.bots.map((b) => [b.id, b.team])).toEqual([["cats-ada", "แก๊งแมว"], ["cats-bo", "แก๊งแมว"]]);
    expect(bot("bo").soul).toBe("My own Bo.");
    expect(agents("ada")).toContain("## The team: แก๊งแมว");
    expect(start()).toEqual(["แก๊งแมว: 2 members on thclaws, omp, nothing changed"]);
    // the page before it is read again: it is still this team's file, not a missing one
    writeFileSync(file("cats"), called("Third"));
    expect(charterTeam(getWorkspace("cats")!)).toMatchObject({ name: "Third", file: "cats.yaml" });
    expect(importWorkspace({ type: "charter", path: dir(), workspace: "cats", save: true })).toMatchObject({ id: "cats", name: "Third" });
  });

  test("for the file, and for both at once", () => {
    renameSync(file("cats"), file("tomcats"));
    expect(start()).toEqual(["Cats: 2 members on thclaws, omp, nothing changed"]);
    renameSync(file("tomcats"), file("gang"));
    writeFileSync(file("gang"), called("The gang"));
    expect(start()).toEqual(['The gang: 2 members on thclaws, omp; the team is called "The gang" now (it was "Cats")']);
    expect(listImports()).toMatchObject([{ workspace: "cats", team: "The gang", file: "gang.yaml" }]);
    // a mistake in it does not make another team of these members take its place
    writeFileSync(file("gang"), "name: [The gang\n");
    writeFileSync(file("other"), called("Other"));
    expect(start()).toEqual([expect.stringMatching(/^The gang: not read, so the team is as it was\. teams\/gang\.yaml: YAML does not parse/), "Other: 2 members on thclaws, omp, new here"]);
  });

  test("a name somebody gave the workspace at the import stays; a deleted team stays away under any name", () => {
    importWorkspace({ type: "charter", path: dir(), team: "Cats", name: "Mine", save: true });
    writeFileSync(file("cats"), called("New"));
    start();
    expect(listWorkspaces().map((w) => [w.id, w.name])).toEqual([["cats", "New"], ["mine", "Mine"]]);
    deleteWorkspace("cats");
    writeFileSync(file("cats"), called("Newer"));
    expect(start()).toEqual(["New: its workspace was deleted here, so it stays away", 'Mine: 2 members on thclaws, omp; the team is called "Newer" now (it was "New")']);
  });

  test("reading again is for a workspace of that source", () => {
    expect(() => importWorkspace({ type: "charter", path: dir(), workspace: "nope" })).toThrow("no such workspace");
    expect(() => importWorkspace({ type: "charter", path: charter, workspace: "cats" })).toThrow(`Cats came from ${dir()}, not from ${charter}`);
  });
});

describe("a new member", () => {
  const add = (m: Parameters<typeof charterAddMember>[2]) => charterAddMember(charter, "cats.yaml", m);
  beforeEach(() => {
    git(charter, "init", "-q", "-b", "main");
    git(charter, "add", "-A");
    git(charter, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "-m", "ours");
    importWorkspace({ type: "charter", path: charter, team: "Cats", save: true });
  });

  test("a name YAML could take for something else, and a soul with a pasted control character, are read back as they are", () => {
    for (const name of ["123", "1e5", "0x1f", "null", "true"]) {
      const { branch } = add({ name, soul: "You\u0007 are\u2028here.", engine: "omp" });
      git(charter, "checkout", "-q", branch);
      expect(checkTeamFile(charter).lines).toEqual([]);
      expect(readTeams(charter).teams[0].members.at(-1)).toMatchObject({ name, engine: "omp", soul: "You  are here." });
      expect(() => addMemberText(readFileSync(join(charter, "teams", "cats.yaml"), "utf8"), { name })).toThrow(`${name} is already a member`);
      git(charter, "checkout", "-q", "main");
    }
  });

  test("the list as people write it; a list the edit does not understand is not committed, and the next try can use the name", () => {
    const at = (text: string) => (Bun.YAML.parse(addMemberText(text, { name: "cy", role: "New" })) as { members: unknown[] }).members;
    expect(at("name: Cats\nmembers:\n- name: ada\n  role: Leads\nlead: ada\n")).toEqual([{ name: "ada", role: "Leads" }, { name: "cy", role: "New" }]);
    expect(at("members:\n      - name: ada\n        role: Leads\n\n# the end\n")).toEqual([{ name: "ada", role: "Leads" }, { name: "cy", role: "New" }]);
    expect(() => addMemberText("members: [{ name: ada }]\n", { name: "cy" })).toThrow("no members: block");
    writeFileSync(join(charter, "teams", "cats.yaml"), `name: Cats\nmembers:\n  ada: Leads\n`);
    git(charter, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "-am", "a map, not a list");
    expect(() => add({ name: "cy" })).toThrow("could not add cy to members: in the team file: write it in by hand");
    expect(git(charter, "branch", "--list", "purrbot/*")).toBe("");
    expect(git(charter, "worktree", "list").split("\n")).toHaveLength(1);
    writeFileSync(join(charter, "teams", "cats.yaml"), TWO());
    git(charter, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "-am", "mended");
    expect(add({ name: "cy" }).files).toEqual(["teams/cats.yaml", "oracles/cy/config.yaml"]);
  });

  test("a place that is taken is refused before anything is written", () => {
    const [t] = readTeams(charter).teams;
    expect(() => placeFor("cats", t, { name: "bo" })).toThrow(`Cats already has a member in ${home("bo")}: bo`);
    expect(() => placeFor("cats", t, { name: "cy", body: "some/where" })).toThrow("must be an absolute path");
    expect(placeFor("cats", t, { name: "cy", machine: "elsewhere" })).toBeNull();
    expect(placeFor("cats", t, { name: "cy", body: join(root, "not-here") })).toBeNull();
    expect(joinMember("cats", t, { name: "cy" })).toMatchObject({ id: "cats-cy", cwd: home("cy") });
  });

  test("a team file with a new name that is not committed yet says what to do", () => {
    renameSync(join(charter, "teams", "cats.yaml"), join(charter, "teams", "gang.yaml"));
    expect(() => charterAddMember(charter, "gang.yaml", { name: "cy" })).toThrow(`teams/gang.yaml is not in the last commit of ${charter}, where a new member starts from: git -C ${charter} add -A && git -C ${charter} commit -m`);
    expect(git(charter, "branch", "--list", "purrbot/*")).toBe("");
  });

  test("a charter without a commit says what to do", () => {
    rmSync(join(charter, ".git"), { recursive: true });
    git(charter, "init", "-q");
    expect(() => add({ name: "cy" })).toThrow(`${charter} has no commit yet, so there is nothing to start a branch from: git -C ${charter} add -A && git -C ${charter} commit -m`);
  });
});

describe("reading it again", () => {
  const dir = () => join(root, "charter");
  const start = () => startCharter({ PURRBOT_CHARTER: charter, PURRBOT_CHARTER_HOME: dir() }).at(-1);
  const change = (name: string, text: string) => writeFileSync(join(dir(), "oracles", name, "config.yaml"), text);
  beforeEach(() => void startCharter({ PURRBOT_CHARTER: charter, PURRBOT_CHARTER_HOME: dir() }));

  test("a changed charter shows after a restart: engine, soul (also in the home), role, a new member, one that left", () => {
    change("bo", "engine: thclaws\nsoul: You are Bo, and you test.\n");
    expect(start()).toBe('Cats: 2 members on thclaws; bo: a new soul; bo: engine "omp" → "thclaws"');
    expect(bot("bo")).toMatchObject({ engine: "thclaws", soul: "You are Bo, and you test." });
    expect(agents("bo")).toContain("and you test");
    writeFileSync(join(dir(), "teams", "cats.yaml"), `name: Cats\nlead: ada\nbodies: ${team}/{name}\nmembers:\n  - name: ada\n    role: Leads well\n  - name: cy\n    role: New\n`);
    expect(start()).toContain(`Ada: title "Leads" → "Leads well"; cy joined; bo left the team (its folder ${home("bo")} stays)`);
    expect(getWorkspace("cats")!.bots.map((b) => b.name)).toEqual(["Ada", "cy"]);
    expect(agents("cy")).toContain("# cy · New");
    expect(existsSync(join(home("bo"), "AGENTS.md"))).toBe(true);
    expect(start()).toContain("nothing changed");
  });

  test("what somebody changed in the app stays; what they did not touch follows the charter", () => {
    updateBot("cats", "cats-bo", { soul: "My own Bo.", title: "" });
    expect(start()).toContain("nothing changed"); // the charter says what it said before
    change("bo", "engine: thclaws\nsoul: The charter's new Bo.\n");
    expect(start()).toBe('Cats: 2 members on thclaws; bo: soul stays as it was set in the app (the file says another soul); bo: engine "omp" → "thclaws"');
    expect(bot("bo")).toMatchObject({ soul: "My own Bo.", engine: "thclaws" });
    expect(bot("bo").title).toBeUndefined();
    expect(agents("bo")).toContain("My own Bo.");
    expect(start()).toContain("nothing changed"); // said once
    // back to the charter's words: from then on it follows the charter again
    updateBot("cats", "cats-bo", { soul: "The charter's new Bo." });
    change("bo", "engine: thclaws\nsoul: A third Bo.\n");
    start();
    expect(bot("bo").soul).toBe("A third Bo.");
  });

  test("a member changed in the app does not vanish with its line; one added in the app stays, and becomes one with the charter's", () => {
    updateBot("cats", "cats-bo", { title: "Mine" });
    const { bot: cy } = createBot({ name: "Cy", id: "cy", workspace: "cats", cwd: home("cy") });
    writeFileSync(join(dir(), "teams", "cats.yaml"), `name: Cats\nlead: ada\nbodies: ${team}/{name}\nmembers:\n  - name: ada\n    role: Leads\n`);
    expect(start()).toContain("bo is not in the file any more; it stays, because it was changed in the app");
    expect(getWorkspace("cats")!.bots.map((b) => b.id)).toEqual(["cats-ada", "cats-bo", "cy"]);
    writeFileSync(join(dir(), "teams", "cats.yaml"), `name: Cats\nlead: ada\nbodies: ${team}/{name}\nmembers:\n  - name: ada\n    role: Leads\n  - name: cy\n    role: From the charter\n    engine: omp\n`);
    start();
    expect(getWorkspace("cats")!.bots.map((b) => b.id)).toEqual(["cats-ada", cy.id, "cats-bo"]);
    expect(bot("cy")).toMatchObject({ id: "cy", name: "Cy", title: "From the charter", engine: "omp" }); // its name was set in the app
  });

  test("a mistake in the charter leaves the team as it was, and says where it is", () => {
    change("bo", "engine: gpt\nsoul: x\n");
    expect(start()).toMatch(/^Cats: not read, so the team is as it was\. oracles\/bo\/config\.yaml engine: engine "gpt" is not one of: /);
    change("bo", "engine: [omp\n");
    expect(start()).toContain("oracles/bo/config.yaml: YAML does not parse");
    expect(bot("bo")).toMatchObject({ engine: "omp", soul: "You are Bo, who builds." });
    writeFileSync(join(dir(), "teams", "cats.yaml"), "name: [Cats\n");
    expect(start()).toContain("teams/cats.yaml: YAML does not parse");
    expect(getWorkspace("cats")!.bots).toHaveLength(2);
  });

  test("a team that was deleted in the app stays away; a new team file is brought in, under a free name", () => {
    deleteWorkspace("cats");
    expect(start()).toBe("Cats: its workspace was deleted here, so it stays away");
    expect(listWorkspaces()).toEqual([]);
    writeFileSync(join(dir(), "teams", "dogs.yaml"), `name: Dogs\nbodies: ${team}/{name}\nmembers:\n  - name: rex\n`);
    expect(readCharter(dir())).toEqual(["Cats: its workspace was deleted here, so it stays away", "Dogs: 1 member, new here"]);
    // asked for by hand, it comes back
    importWorkspace({ type: "charter", path: dir(), team: "Cats", save: true });
    expect(getWorkspace("cats")!.bots).toHaveLength(2);
    expect(listImports()).toHaveLength(2);
  });

  test("the page's import of the same charter is the same reading: edits stay, and it says what it did", () => {
    updateBot("cats", "cats-ada", { engine: "omp" });
    change("ada", "display: Ada\nengine: thclaws\nmodel: zai/other\nsoul: You are Ada.\n");
    const r = importWorkspace({ type: "charter", path: dir(), team: "Cats", save: true });
    expect(r.changes).toContain('Ada: model "zai/glm-test" → "zai/other"');
    expect(bot("ada")).toMatchObject({ engine: "omp", model: "zai/other" });
  });

  test("another team under the same name is set aside, not lost", () => {
    const f = join(root, "cats.yaml");
    writeFileSync(f, `bots:\n  - { name: Z, soul: hi, cwd: ${team}/z }\n`);
    importWorkspace({ type: "fleet", path: f, name: "Cats", save: true });
    expect(getWorkspace("cats")!.bots.map((b) => b.name)).toEqual(["Z"]);
    const kept = Bun.spawnSync(["ls", join(root, "config", "workspaces", "replaced")]).stdout.toString().trim();
    expect(JSON.parse(readFileSync(join(root, "config", "workspaces", "replaced", kept), "utf8")).bots).toHaveLength(2);
  });

  test("a folder knows whose home it is", () => {
    expect(memberAt(`${home("bo")}/`)).toMatchObject({ workspace: "cats", bot: { id: "cats-bo", engine: "omp" } });
    expect(memberAt(root)).toBeNull();
    rmSync(join(root, "config", "workspaces", "cats.json"));
    expect(memberAt(home("bo"))).toBeNull();
  });
});

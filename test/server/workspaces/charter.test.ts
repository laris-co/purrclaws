// The team charter (#4): what is read from it, the checker's errors, the homes it gives, and reading it again without
// losing what somebody changed in the app. Every charter here is written into a temp folder with homes beside it: no
// member of these tests has a folder in this machine's home.
import { beforeEach, describe, expect, test } from "bun:test";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { checkTeamFile } from "../../../server/herdr/team-check";
import { listImports } from "../../../server/workspaces/imports";
import { readTeams, soulText } from "../../../server/workspaces/teams";
import { readCharter, startCharter, takeCharter } from "../../../server/workspaces/charter-start";
import { createBot, deleteWorkspace, getWorkspace, importWorkspace, listWorkspaces, memberAt, updateBot } from "../../../server/workspaces/workspaces";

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

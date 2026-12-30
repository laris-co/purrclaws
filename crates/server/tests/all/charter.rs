//! The team charter: what is read from it, the checker's words, the homes it gives, the first start, and reading it again
//! without losing what somebody changed in the app. Every charter here is written into a temporary folder with homes
//! beside it. (The old test/server/workspaces/charter.test.ts.)

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use purrclaws::workspaces::charter_write::{NewMember, add_member};
use purrclaws::workspaces::store::{self, Import, Imported, NewBot, Patch, WsBot};
use purrclaws::workspaces::{charter_start, homes, icons, imports, team_check, teams};
use purrclaws::{App, tempdir};
use serde_json::{Value, json};

struct Cats {
    app: Arc<App>,
    root: PathBuf,
    /// the charter, as it ships
    charter: PathBuf,
    _dir: tempdir::Dir,
}

fn put(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}
fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().into()
}
const ADA: &str = "display: Ada\naliases: [เอดา]\nengine: thclaws\nmodel: zai/glm-test\nsoul: |\n  You are Ada.\n\n  You never guess.\n";

impl Cats {
    fn new() -> Self {
        let (app, dir) = App::for_test();
        let root = dir.path().to_path_buf();
        let c = Self { app, charter: root.join("shipped"), root, _dir: dir };
        c.team_file("cats", &c.two(""));
        c.config("ada", ADA);
        c.config("bo", "engine: omp\nsoul: You are Bo, who builds.\n");
        c
    }
    fn two(&self, more: &str) -> String {
        self.team(more, "  - name: ada\n    role: Leads\n  - name: bo\n    role: Builds\n")
    }
    fn team(&self, more: &str, members: &str) -> String {
        format!(
            "name: Cats\npurpose: two cats\nlead: ada\nbodies: {}/{{name}}\n{more}members:\n{members}",
            self.root.join("team").display()
        )
    }
    fn team_file(&self, name: &str, text: &str) {
        put(&self.charter.join(format!("teams/{name}.yaml")), text);
    }
    fn config(&self, name: &str, text: &str) {
        put(&self.charter.join(format!("oracles/{name}/config.yaml")), text);
    }
    fn home(&self, name: &str) -> PathBuf {
        self.root.join("team").join(name)
    }
    fn home_s(&self, name: &str) -> String {
        self.home(name).to_string_lossy().into()
    }
    fn agents(&self, name: &str) -> String {
        std::fs::read_to_string(self.home(name).join("AGENTS.md")).unwrap()
    }
    fn dir(&self) -> String {
        self.charter.to_string_lossy().into()
    }
    fn teams(&self) -> Vec<teams::Team> {
        teams::read(&self.app, &self.dir()).teams
    }
    fn import(&self, kind: &str, path: &str, name: Option<&str>, team: Option<&str>, save: bool) -> Result<Imported, String> {
        let req = Import {
            kind: kind.into(),
            path: path.into(),
            name: name.map(String::from),
            team: team.map(String::from),
            save,
            workspace: None,
        };
        store::import(&self.app, &req).map_err(|e| e.message)
    }
    /// the page's "Read it again": `dir` into the workspace that came from it
    fn reread(&self, dir: &Path, workspace: &str) -> Result<Imported, String> {
        let path = dir.to_string_lossy().into_owned();
        let req = Import { kind: "charter".into(), path, workspace: some(workspace), save: true, ..Default::default() };
        store::import(&self.app, &req).map_err(|e| e.message)
    }
    /// what reading the charter into its team said
    fn news(&self) -> Vec<String> {
        self.reread(&self.charter, "cats").unwrap().changes.unwrap()
    }
    fn save(&self) -> store::Workspace {
        self.import("charter", &self.dir(), None, Some("Cats"), true).unwrap().ws
    }
    fn bot(&self, name: &str) -> WsBot {
        store::get(&self.app, "cats").unwrap().bots.into_iter().find(|b| b.member.as_deref() == Some(name) || b.name == name).unwrap()
    }
    fn ids(&self) -> Vec<String> {
        store::get(&self.app, "cats").unwrap().bots.into_iter().map(|b| b.id).collect()
    }
    fn update(&self, id: &str, patch: Value) -> Result<WsBot, String> {
        store::update_bot(&self.app, "cats", id, &serde_json::from_value::<Patch>(patch).unwrap()).map_err(|e| e.message)
    }
    fn check(&self, team: Option<&str>) -> Vec<String> {
        let c = team_check::check(&self.app, &self.dir(), team);
        c.lines.iter().map(|l| format!("{} {}: {}", l.level, l.at, l.text)).collect()
    }
    /// the charter in use after the first start
    fn mine(&self) -> PathBuf {
        self.root.join("charter")
    }
    fn start(&self) -> Vec<String> {
        charter_start::start(&self.app, Some(&self.dir()), None)
    }
    fn again(&self) -> String {
        self.start().pop().unwrap()
    }
    fn change(&self, name: &str, text: &str) {
        put(&self.mine().join(format!("oracles/{name}/config.yaml")), text);
    }
    fn change_team(&self, text: &str) {
        put(&self.mine().join("teams/cats.yaml"), text);
    }
}

fn some(s: &str) -> Option<String> {
    Some(s.into())
}

// ── reading ──

#[test]
fn a_members_engine_model_soul_names_and_home() {
    let c = Cats::new();
    let t = &c.teams()[0];
    assert_eq!((t.name.as_str(), t.lead.as_deref(), t.file.as_str()), ("Cats", Some("ada"), "cats.yaml"));
    let ada = &t.members[0];
    assert_eq!((ada.display.as_deref(), ada.aliases.as_slice()), (Some("Ada"), ["เอดา".to_string()].as_slice()));
    assert_eq!((ada.engine.as_deref(), ada.model.as_deref()), (Some("thclaws"), Some("zai/glm-test")));
    assert_eq!((ada.soul.as_deref(), ada.body.as_ref()), (Some("You are Ada.\n\nYou never guess."), Some(&c.home_s("ada"))));
    assert!(ada.home && ada.lead && ada.local && !ada.exists);
    let bo = &t.members[1];
    assert_eq!((bo.display.as_ref(), bo.engine.as_deref(), bo.model.as_ref()), (None, Some("omp"), None));
    assert_eq!((bo.soul.as_deref(), bo.home, bo.lead), (Some("You are Bo, who builds."), true, false));
}

#[test]
fn the_config_wins_over_the_line_and_the_line_over_the_team() {
    let c = Cats::new();
    c.team_file(
        "cats",
        &c.team("engine: omp\nmodel: zai/team\n", "  - name: ada\n    engine: omp\n  - name: bo\n    engine: thclaws\n  - name: cy\n"),
    );
    c.config("bo", "soul: You are Bo.\n");
    let m = c.teams().remove(0).members;
    let of = |i: usize| (m[i].engine.as_deref(), m[i].model.as_deref());
    assert_eq!(of(0), (Some("thclaws"), Some("zai/glm-test")));
    assert_eq!(of(1), (Some("thclaws"), None), "the team's model is for the team's engine");
    assert_eq!(of(2), (Some("omp"), Some("zai/team")));
}

#[test]
fn how_a_member_sleeps_and_where_it_lives() {
    let c = Cats::new();
    c.team_file(
        "cats",
        "name: Cats\nrepo: acme/team\nsession: demo\nsleep: adhoc\nquiet: 30\nmachine: testbox\nbodies: wt\nmembers:\n  - name: ada\n    sleep: longrun\n    quiet: 90m\n  - name: bo\n  - name: cy\n    machine: otherbox\n    body: ~/cy\n  - name: 5\n",
    );
    c.config(
        "ada",
        "body: ~/ada\nguild: \"0001\"\ntoken_ref: pass discord/ada-token\nstate_dir: ~/state\nclaude_token: t3\nsession: own\n",
    );
    c.config("bo", "asleep: true\nsleep: Long run\n");
    let m = c.teams().remove(0).members;
    let v = json!(m);
    let home = c.app.settings.home.display();
    assert_eq!(
        v[0],
        json!({ "name": "ada", "display": null, "aliases": [], "lead": false, "body": format!("{home}/ada"), "home": false, "machine": "testbox", "local": true,
            "exists": false, "engine": null, "model": null, "token": "t3", "session": "own", "tokenRef": "discord/ada-token",
            "stateDir": format!("{home}/state"), "discord": true, "sleep": "longrun", "quietMin": 90 })
    );
    assert_eq!((v[1]["sleep"].as_str(), v[1]["session"].as_str(), v[1]["quietMin"].as_u64()), (Some("longrun"), Some("demo"), Some(30)));
    assert!(v[1]["body"].as_str().unwrap().ends_with("/github.com/acme/team/wt/bo"));
    assert_eq!((v[2]["local"].as_bool(), v[2]["body"].as_str()), (Some(false), Some(format!("{home}/cy").as_str())));
    assert_eq!(v[3]["name"], "5", "a number is a name, as text");
}

#[test]
fn a_fleet_charter_names_a_repository_as_the_soul_and_nothing_is_written_there() {
    let c = Cats::new();
    let repo = c.root.join("repo-oracle");
    put(&repo.join("CLAUDE.md"), "# Repo\n\nThe soul in the repo.\n");
    c.team_file("fleet", "name: Fleet\nbodies: repo\nmembers:\n  - name: repo-oracle\n    role: old\n");
    c.config("repo-oracle", &format!("soul: {}\n", repo.display()));
    assert_eq!(teams::soul_text(&json!("{ghq}/github.com/x/y-oracle")), None);
    assert_eq!(teams::soul_text(&json!("~/x")), None);
    let t = c.teams().into_iter().find(|t| t.name == "Fleet").unwrap();
    assert_eq!((t.members[0].home, t.members[0].soul.as_ref()), (false, None));
    let ws = c.import("charter", &c.dir(), None, Some("Fleet"), true).unwrap().ws;
    assert_eq!(ws.bots[0].soul.as_deref(), Some("# Repo\n\nThe soul in the repo.\n"));
    assert_eq!(ws.bots[0].cwd, repo.to_string_lossy());
    assert!(!repo.join("AGENTS.md").exists() && !repo.join(".purrbot").exists());
}

#[test]
fn the_charter_that_ships() {
    let c = Cats::new();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../charter");
    let Ok(dir) = std::fs::canonicalize(dir) else {
        eprintln!("skipped: no charter/ in this checkout yet (issue #4 brings it)");
        return;
    };
    let dir = dir.to_string_lossy().into_owned();
    let r = team_check::check(&c.app, &dir, None);
    assert_eq!((r.kind, r.ok, r.teams, r.bots, r.lines), (Some("charter"), true, 1, 5, vec![]));
    let t = teams::read(&c.app, &dir).teams.remove(0);
    let mut engines: Vec<_> = t.members.iter().map(|m| m.engine.as_deref().unwrap()).collect();
    engines.sort();
    assert_eq!(engines, ["omp", "omp", "thclaws", "thclaws", "thclaws"]);
    assert_eq!(t.members.iter().filter(|m| m.lead).map(|m| m.name.as_str()).collect::<Vec<_>>(), ["siam"]);
    for m in &t.members {
        let soul = m.soul.as_ref().unwrap();
        assert!(
            soul.contains(&format!("You are {}", m.display.as_ref().unwrap())) && soul.contains("You never") && soul.chars().count() < 2000
        );
        assert!(m.home && m.icon.as_ref().unwrap().is_file());
    }
}

#[test]
fn what_a_person_may_write_by_hand() {
    let c = Cats::new();
    let team = c.root.join("team");
    c.team_file(
        "cats",
        &format!(
            "name: 42\npurpose: 2027\nlead: 7\nbodies: {}/{{name}}\nmembers:\n  - name: 7\n  - name: ada\n    machine: 5\n  -\n  - just words\n  - name: ' '\n",
            team.display()
        ),
    );
    c.config("ada", "aliases: เอดา, Ada of Cats\nsoul: [one, two]\n");
    c.config("7", "# nothing here yet\n");
    let t = c.teams().remove(0);
    assert_eq!((t.name.as_str(), t.purpose, t.lead.as_deref()), ("42", None, Some("7")));
    let of =
        |i: usize| (t.members[i].name.as_str(), t.members[i].aliases.join("|"), t.members[i].soul.clone(), t.members[i].machine.clone());
    assert_eq!((of(0), of(1)), (("7", "".into(), None, None), ("ada", "เอดา|Ada of Cats".into(), None, None)));
    assert_eq!((t.members.len(), t.members[0].lead), (2, true));
    // and it is that team for whoever asks for it
    c.team_file("cats", &c.two("").replace("name: Cats", "name: 42"));
    c.config("ada", ADA);
    let ws = c.import("charter", &c.dir(), None, Some("42"), true).unwrap().ws;
    assert_eq!((ws.id.as_str(), ws.name.as_str(), ws.bots.len()), ("42", "42", 2));
}

// ── the checker ──

#[test]
fn an_engine_this_server_does_not_have_is_an_error_wherever_it_is_written() {
    let c = Cats::new();
    c.config("bo", "engine: gpt\nsoul: You are Bo.\n");
    assert_eq!(c.check(None), ["error oracles/bo/config.yaml engine: engine \"gpt\" is not one of: thclaws, omp, fake"]);
    let e = c.import("charter", &c.dir(), None, Some("Cats"), false).err().unwrap();
    assert_eq!(e, "oracles/bo/config.yaml engine: engine \"gpt\" is not one of: thclaws, omp, fake");
    c.config("bo", "soul: You are Bo.\n");
    c.team_file("cats", &c.two("engine: nope\n"));
    assert_eq!(c.check(None)[0], "error teams/cats.yaml engine: engine \"nope\" is not one of: thclaws, omp, fake");
}

#[test]
fn a_team_files_engines_and_defaults() {
    let c = Cats::new();
    let f = c.root.join("team.yaml");
    let path = f.to_string_lossy().into_owned();
    put(&f, "defaults: { engine: omp, model: zai/glm-test }\nbots:\n  - { name: A, soul: hi }\n  - { name: C, soul: hi, engine: gpt }\n");
    let e = c.import("fleet", &path, None, None, false).err().unwrap();
    assert_eq!(e, "C: engine \"gpt\" is not one of: thclaws, omp, fake");
    let team = c.root.join("team");
    let team = team.display();
    put(
        &f,
        &format!(
            "defaults: {{ engine: omp, model: zai/glm-test }}\nbots:\n  - {{ name: A, soul: hi, cwd: {team}/a }}\n  - {{ name: B, soul: hi, engine: thclaws, cwd: {team}/b }}\n"
        ),
    );
    assert_eq!(team_check::check(&c.app, &path, None).lines, []);
    let ws = c.import("fleet", &path, Some("Fleet"), None, true).unwrap().ws;
    let of = |i: usize| (ws.bots[i].engine.as_deref(), ws.bots[i].model.as_deref());
    assert_eq!((of(0), of(1)), ((Some("omp"), Some("zai/glm-test")), (Some("thclaws"), None)));
    assert!(c.agents("a").contains("hi"));
}

#[test]
fn a_model_of_another_kind_is_a_warning() {
    let c = Cats::new();
    c.config("bo", "engine: thclaws\nmodel: sonnet\nsoul: You are Bo.\n");
    let r = team_check::check(&c.app, &c.dir(), None);
    assert!(r.ok);
    assert_eq!(
        c.check(None),
        [
            "warning oracles/bo/config.yaml model: \"sonnet\" is not a model of thClaws, which takes provider/id (zai/glm-5.4); it runs on the default"
        ]
    );
}

#[test]
fn what_else_is_wrong_with_a_charter() {
    let c = Cats::new();
    c.config("bo", "engine: [omp\n");
    assert!(c.check(None)[0].starts_with("error oracles/bo/config.yaml: YAML does not parse: "), "{:?}", c.check(None));
    c.config("bo", &format!("body: {}\n", c.home_s("ada")));
    assert_eq!(c.check(None), [format!("error teams/cats.yaml members[1] bo: has the same folder as ada: {}", c.home_s("ada"))]);
    c.team_file("cats", "name: Cats\nlead: zoe\nmembers:\n  - name: ada\n  - name: ada\n  - text\n  - role: x\n");
    assert_eq!(
        c.check(None),
        [
            "warning teams/cats.yaml members[0] ada: has no folder, so it is left out: give the team a rule (bodies: ~/team/{name}) or this member a body:",
            "error teams/cats.yaml members[1] ada: is in the list twice",
            "error teams/cats.yaml members[2]: must be a map (name:, role:, ...)",
            "error teams/cats.yaml members[3]: needs a name",
            "warning teams/cats.yaml lead: \"zoe\" is not a member",
        ]
    );
    assert_eq!(c.check(Some("Dogs")), [format!("error teams/: no team \"Dogs\" in {}", c.dir())]);
    c.team_file("cats", "name: Cats\nmembers: 5\n");
    assert_eq!(c.check(None), ["error teams/cats.yaml members: must be a list with somebody in it"]);
    c.team_file("cats", &c.two(""));
    c.config("bo", "soul: You are Bo.\n");
    let r = team_check::check(&c.app, &c.root.to_string_lossy(), None);
    assert!(r.lines[0].text.starts_with("not a charter: no teams/ in ") && r.kind.is_none());
    // a team file that is a link to nowhere is no mistake of the charter
    std::os::unix::fs::symlink("/not/there.yaml", c.charter.join("teams/dogs.yaml")).unwrap();
    assert_eq!(c.check(None)[0], "warning teams/dogs.yaml: is a link to a file that is not on this machine");
}

#[test]
fn a_dash_with_nothing_behind_it_a_list_as_a_text_and_a_name_with_a_slash() {
    let c = Cats::new();
    let team = c.root.join("team");
    c.team_file(
        "cats",
        &format!(
            "name: Cats\nbodies: {}/{{name}}\nmembers:\n  - name: ada\n  -\n  - name: ../oops\n  - name: ..\n  - role: nobody\n",
            team.display()
        ),
    );
    c.config("ada", "soul: [one, two]\nmodel: 5\n");
    assert_eq!(
        c.check(None),
        [
            "error oracles/ada/config.yaml soul: must be text",
            "error oracles/ada/config.yaml model: must be text",
            "error teams/cats.yaml members[1]: must be a map (name:, role:, ...)",
            "error teams/cats.yaml members[2] ../oops: a member's name is a folder's name too: no / in it, and not only dots",
            "error teams/cats.yaml members[3] ..: a member's name is a folder's name too: no / in it, and not only dots",
            "error teams/cats.yaml members[4]: needs a name",
        ]
    );
    c.team_file("cats", "name: Cats\nbodies: team/{name}\nmembers:\n  - name: bo\n");
    assert_eq!(c.check(None), ["error teams/cats.yaml members[0] bo: its folder \"team/bo\" is not an absolute path (/... or ~/...)"]);
    // every key of a member is optional, so a file without any is no mistake
    c.team_file("cats", &c.two(""));
    c.config("ada", "");
    c.config("bo", "# later\n");
    assert_eq!(c.check(None), Vec::<String>::new());
}

#[test]
fn a_charter_in_the_fleets_shape_is_no_mistake() {
    let c = Cats::new();
    c.team_file("a-list", "projects:\n  - one\n");
    c.team_file("later", "name: Later\nmembers: []\n");
    c.team_file("dogs", &c.team("", "  - name: bo\n  - name: rex\n").replace("Cats", "Dogs").replace("lead: ada\n", ""));
    let two =
        ["warning teams/a-list.yaml members: no members: list", "warning teams/later.yaml members: must be a list with somebody in it"];
    assert_eq!(c.check(None), two);
    let ws = c.import("charter", &c.dir(), Some("Fleet"), None, false).unwrap().ws;
    assert_eq!(ws.bots.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["cats-ada", "cats-bo", "dogs-bo", "dogs-rex"]);
    // somebody asks for that team: then it is one
    assert_eq!(c.check(Some("Later")), ["error teams/later.yaml members: must be a list with somebody in it"]);
    assert_eq!(c.check(Some("Dogs")), Vec::<String>::new());
    // two members with one folder between them, in two teams: they would share their chats
    c.config("rex", &format!("body: {}\n", c.home_s("ada")));
    assert!(c.check(None)[0].starts_with("warning teams/dogs.yaml members[1] rex: has the same folder as ada in teams/cats.yaml"));
}

#[test]
fn a_copied_team_file_that_kept_the_name() {
    let c = Cats::new();
    c.team_file("dogs", &c.two(""));
    let why = "teams/dogs.yaml name: \"Cats\" is the name of teams/cats.yaml too: give one of them another";
    assert_eq!(c.check(None), [format!("error {why}")]);
    assert_eq!(c.import("charter", &c.dir(), None, Some("Cats"), false).unwrap_err(), why);
}

// ── homes ──

#[test]
fn each_member_gets_its_folder_its_soul_its_name_and_its_face() {
    let c = Cats::new();
    put(&c.charter.join("oracles/ada/icon.jpg"), "a face");
    let ws = c.save();
    let ada = &ws.bots[0];
    assert_eq!(
        (ada.id.as_str(), ada.name.as_str(), ada.member.as_deref(), ada.title.as_deref()),
        ("cats-ada", "Ada", Some("ada"), Some("Leads"))
    );
    assert_eq!((ada.chief, ada.engine.as_deref(), ada.cwd.clone()), (Some(true), Some("thclaws"), c.home_s("ada")));
    assert_eq!(c.agents("ada"), "# Ada · Leads\n\nYou are Ada.\n\nYou never guess.\n\n## The team: Cats\n\n- bo: Builds\n");
    assert!(c.agents("bo").contains("- Ada (lead): Leads"));
    assert_eq!(std::fs::read_link(c.home("ada").join("CLAUDE.md")).unwrap(), Path::new("AGENTS.md"));
    let j = homes::bot_json(&c.home("ada"));
    assert_eq!((j["name"].as_str(), j["icon"].as_str()), (Some("Ada"), Some("icon.jpg")));
    assert_eq!(std::fs::read_to_string(c.home("ada").join(".purrbot/icon.jpg")).unwrap(), "a face");
}

#[test]
fn a_folder_with_words_of_its_own_keeps_them() {
    let c = Cats::new();
    put(&c.home("ada").join("AGENTS.md"), "mine\n");
    put(&c.home("bo").join("CLAUDE.md"), "mine too\n");
    c.save();
    assert_eq!(c.agents("ada"), "mine\n");
    assert!(!c.home("ada").join("CLAUDE.md").exists());
    assert_eq!(std::fs::read_to_string(c.home("bo").join("CLAUDE.md")).unwrap(), "mine too\n");
    assert!(!c.home("bo").join("AGENTS.md").exists());
}

#[test]
fn a_preview_writes_nothing() {
    let c = Cats::new();
    assert_eq!(c.import("charter", &c.dir(), None, Some("Cats"), false).unwrap().ws.bots.len(), 2);
    assert!(!c.root.join("team").exists() && store::list(&c.app).is_empty() && imports::all(&c.app).is_empty());
}

#[test]
fn a_soul_changed_in_the_app_goes_on_unless_somebody_wrote_in_the_file() {
    let c = Cats::new();
    c.save();
    c.update("cats-ada", json!({ "soul": "You are Ada, and you sing." })).unwrap();
    assert!(c.agents("ada").contains("and you sing"));
    put(&c.home("ada").join("AGENTS.md"), "written by hand\n");
    c.update("cats-ada", json!({ "soul": "Another one." })).unwrap();
    assert_eq!(c.agents("ada"), "written by hand\n");
    // a new name or job reaches the others
    c.update("cats-ada", json!({ "title": "Sings" })).unwrap();
    assert!(c.agents("bo").contains("- Ada (lead): Sings"));
}

#[test]
fn a_new_bot_in_a_team() {
    let c = Cats::new();
    c.save();
    let new = |engine: &str| NewBot {
        name: some("Cy"),
        workspace: some("cats"),
        engine: some(engine),
        soul: some("You are Cy."),
        cwd: some(&c.home_s("cy")),
        ..Default::default()
    };
    assert!(store::create_bot(&c.app, &new("gpt")).unwrap_err().message.contains("is not one of:"));
    assert_eq!(store::create_bot(&c.app, &new("omp")).unwrap().bot.engine.as_deref(), Some("omp"));
    assert!(c.agents("cy").contains("You are Cy.") && c.agents("ada").contains("- Cy"));
}

#[test]
fn a_disk_that_knows_no_links_keeps_two_files_with_one_text() {
    let c = Cats::new();
    c.save();
    let claude = c.home("bo").join("CLAUDE.md");
    std::fs::remove_file(&claude).unwrap();
    std::fs::write(&claude, c.agents("bo")).unwrap();
    c.config("bo", "engine: omp\nsoul: You are Bo, and you test.\n");
    c.save();
    assert!(c.agents("bo").contains("and you test"));
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), c.agents("bo"));
}

#[test]
fn a_claude_md_that_cannot_be_read_is_not_written_over() {
    let c = Cats::new();
    let claude = c.home("bo").join("CLAUDE.md");
    std::fs::create_dir_all(c.home("bo")).unwrap();
    std::fs::File::create(&claude).unwrap().set_len(teams::FILE_MAX + 1).unwrap(); // larger than anything that is read
    c.save();
    assert_eq!(std::fs::metadata(&claude).unwrap().len(), teams::FILE_MAX + 1);
}

#[test]
fn a_home_that_cannot_be_written_does_not_keep_the_others_from_theirs() {
    let c = Cats::new();
    put(&c.home("ada"), "a file where the folder should be");
    let said = c.import("charter", &c.dir(), None, Some("Cats"), true).unwrap().changes.unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("Ada: its home ~/team/ada could not be written, so its engine does not know who it is (")
            && said[0].contains("xists"),
        "{said:?}"
    );
    assert!(c.agents("bo").contains("You are Bo"));
    c.update("cats-bo", json!({ "title": "Tests" })).expect("an edit of another one works");
    // somebody who gives that member a home at such a place hears it too
    let new = NewBot { name: some("Cy"), workspace: some("cats"), cwd: some(&c.home_s("cy")), ..Default::default() };
    store::create_bot(&c.app, &new).unwrap();
    std::fs::remove_file(c.home("ada")).unwrap();
    assert_eq!(c.news(), Vec::<String>::new());
    assert!(c.agents("ada").contains("- bo: Tests"));
}

#[test]
fn a_new_soul_that_cannot_reach_a_home_is_said_once() {
    let c = Cats::new();
    c.save();
    let file = c.home("bo").join("AGENTS.md");
    put(&file, "written by hand\n");
    c.config("bo", "engine: omp\nsoul: You are Bo, and you test.\n");
    assert_eq!(
        c.news(),
        ["bo: a new soul", "bo: the AGENTS.md (or CLAUDE.md) in ~/team/bo is somebody's own text and stays, so this soul is not in it"]
    );
    assert_eq!(c.agents("bo"), "written by hand\n");
    assert_eq!(c.news(), Vec::<String>::new());
    std::fs::rename(&file, c.home("bo").join("mine.md")).unwrap();
    assert_eq!(c.news(), Vec::<String>::new());
    assert!(c.agents("bo").contains("and you test"));
}

#[test]
fn another_name_or_picture_reaches_the_home_and_one_chosen_on_the_page_stays() {
    let c = Cats::new();
    let (faces, dir) = (c.charter.join("oracles/ada"), c.home("ada").join(".purrbot"));
    let own = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    let j = || homes::bot_json(&c.home("ada"));
    put(&faces.join("icon.jpg"), "a face");
    c.save();
    c.config("ada", &ADA.replace("display: Ada", "display: Ada Lovelace"));
    std::fs::rename(faces.join("icon.jpg"), faces.join("icon.png")).unwrap();
    put(&faces.join("icon.png"), "another face");
    assert_eq!(c.news(), ["Ada Lovelace: name \"Ada\" → \"Ada Lovelace\"", "Ada Lovelace: a new picture"]);
    assert_eq!((j()["name"].as_str(), j()["icon"].as_str()), (Some("Ada Lovelace"), Some("icon.png")));
    assert!(own("icon.png") == "another face" && !dir.join("icon.jpg").exists());
    assert_eq!(c.news(), Vec::<String>::new());
    // the page's own picture, and a name in the file by hand
    let folder = c.home_s("ada");
    icons::set(&c.app, "k", &folder, false, "image/png", b"chosen on the page").unwrap();
    homes::write_bot_json(&c.home("ada"), json!({ "name": "Countess" }).as_object().unwrap().clone()).unwrap();
    put(&faces.join("icon.png"), "a third face");
    assert_eq!(c.news(), Vec::<String>::new());
    assert_eq!((own("icon.png").as_str(), j()["name"].as_str()), ("chosen on the page", Some("Countess")));
    // taken away on the page: it does not come back with the next start
    icons::clear(&c.app, "k", &folder, false).unwrap();
    assert_eq!(c.news(), Vec::<String>::new());
    assert!(!dir.join("icon.png").exists());
}

#[test]
fn a_picture_named_outside_its_folder_is_not_taken_away() {
    let c = Cats::new();
    let faces = c.charter.join("oracles/ada");
    put(&faces.join("icon.jpg"), "a face");
    c.save();
    // the member's own agent can write bot.json: a file elsewhere with the hash of our picture
    let elsewhere = c.home("ada").join("precious.jpg");
    put(&elsewhere, "a face");
    homes::write_bot_json(&c.home("ada"), json!({ "icon": "../precious.jpg" }).as_object().unwrap().clone()).unwrap();
    put(&faces.join("icon.jpg"), "another face");
    c.news();
    assert_eq!(std::fs::read_to_string(elsewhere).unwrap(), "a face");
}

#[test]
fn names_without_english_letters_have_ids_of_their_own_and_keep_them_in_another_order() {
    let c = Cats::new();
    let file = |names: &[&str]| {
        let rows: String = names.iter().map(|n| format!("  - name: {n}\n    role: {n} works\n")).collect();
        c.team_file("cats", &c.team("", &rows).replace("lead: ada\n", ""));
    };
    let of = |ws: &store::Workspace| {
        ws.bots.iter().map(|b| (b.id.clone(), b.name.clone(), b.soul.clone().unwrap_or_default(), b.cwd.clone())).collect::<Vec<_>>()
    };
    let row = |id: &str, n: &str, soul: &str| (id.to_string(), n.to_string(), soul.to_string(), c.home_s(n));
    file(&["สยาม", "มณี"]);
    assert_eq!(of(&c.save()), [row("cats", "สยาม", ""), row("cats-2", "มณี", "")]);
    c.update("cats", json!({ "soul": "I am สยาม." })).unwrap();
    c.update("cats-2", json!({ "soul": "I am มณี." })).unwrap();
    file(&["โกนจา", "มณี", "สยาม"]);
    let again = c.reread(&c.charter, "cats").unwrap();
    assert_eq!(again.changes.unwrap(), ["โกนจา joined"]);
    assert_eq!(of(&again.ws), [row("cats-2-2", "โกนจา", ""), row("cats-2", "มณี", "I am มณี."), row("cats", "สยาม", "I am สยาม.")]);
}

// ── the first start ──

#[test]
fn nothing_set_nothing_done() {
    let c = Cats::new();
    assert_eq!(charter_start::start(&c.app, None, None), Vec::<String>::new());
    assert!(store::list(&c.app).is_empty());
}

#[test]
fn it_copies_a_charter_that_is_no_repository_and_brings_the_team() {
    let c = Cats::new();
    let mine = c.mine();
    assert_eq!(
        c.start(),
        [
            format!("{}: made from {}, a git repository of its own", mine.display(), c.dir()),
            "Cats: 2 members on thclaws, omp, new here".into()
        ]
    );
    assert_eq!(git(&mine, &["log", "--format=%s"]), "The team charter that came with purrclaws");
    assert_eq!(git(&mine, &["status", "--porcelain", "--branch"]), "## main");
    let l = store::list(&c.app);
    assert_eq!((l[0]["id"].as_str(), l[0]["bots"].as_u64(), l[0]["source"]["path"].as_str()), (Some("cats"), Some(2), mine.to_str()));
    assert_eq!(teams::in_use(&c.app).as_deref(), mine.to_str());
    assert!(c.agents("ada").contains("You never guess."));
}

#[test]
fn a_repository_is_used_where_it_is() {
    let c = Cats::new();
    git(&c.charter, &["init", "-q"]);
    assert_eq!(c.start(), ["Cats: 2 members on thclaws, omp, new here"]);
    assert!(!c.mine().exists());
    assert_eq!(store::get(&c.app, "cats").unwrap().source.path, c.dir());
}

#[test]
fn a_second_start_changes_nothing_and_a_newer_image_never_writes_over_the_copy() {
    let c = Cats::new();
    c.start();
    c.config("bo", "engine: thclaws\nsoul: from a newer image\n");
    assert_eq!(c.start(), ["Cats: 2 members on thclaws, omp, nothing changed"]);
    assert_eq!(c.bot("bo").engine.as_deref(), Some("omp"));
    assert_eq!(git(&c.mine(), &["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn a_server_with_teams_of_its_own_is_left_alone() {
    let c = Cats::new();
    let f = c.root.join("own.yaml");
    put(&f, &format!("bots:\n  - {{ name: A, soul: hi, cwd: {} }}\n", c.home_s("a")));
    c.import("fleet", &f.to_string_lossy(), Some("Own"), None, true).unwrap();
    assert!(c.again().contains("not read, this server has teams already"));
    assert_eq!(store::list(&c.app).len(), 1);
}

#[test]
fn a_folder_that_is_no_charter_is_said_and_stops_nothing() {
    let c = Cats::new();
    let nowhere = c.root.join("nowhere");
    assert!(charter_start::start(&c.app, nowhere.to_str(), None)[0].contains("has no teams/ folder"));
    put(&c.mine().join("notes.txt"), "a person's own folder");
    assert!(c.start()[0].contains("is not a charter (no teams/ in it): move it away, or set PURRBOT_CHARTER_HOME"));
}

#[test]
fn a_start_that_was_cut_off_before_the_record_knows_its_team() {
    let c = Cats::new();
    c.start();
    std::fs::remove_dir_all(c.app.settings.data.join("workspaces/imports")).unwrap();
    assert_eq!(c.start(), ["Cats: 2 members on thclaws, omp, nothing changed"]);
    let r = imports::read(&c.app, "cats").unwrap();
    assert_eq!((r.team.as_deref(), r.file.as_deref()), (Some("Cats"), Some("cats.yaml")));
}

#[test]
fn servers_that_start_on_one_empty_home_at_the_same_moment() {
    let c = Cats::new();
    // apps of their own on one home: nothing in memory is shared, as between two programs
    let apps: Vec<_> = (0..4).map(|_| App::for_test_with(purrclaws::Settings::for_test(&c.root))).collect();
    let mut said: Vec<Vec<String>> = std::thread::scope(|s| {
        let all: Vec<_> = apps.iter().map(|a| s.spawn(|| charter_start::start(a, Some(&c.dir()), None))).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    said.sort_by_key(|l| std::cmp::Reverse(l.len()));
    assert!(said[0][0].contains("made from") && said[0][1] == "Cats: 2 members on thclaws, omp, new here", "{said:?}");
    assert!(said[1..].iter().all(|l| *l == ["Cats: 2 members on thclaws, omp, nothing changed"]), "{said:?}");
    assert_eq!(git(&c.mine(), &["status", "--porcelain"]), "");
    assert_eq!(git(&c.mine(), &["rev-list", "--count", "HEAD"]), "1");
    // a lock that a killed start left behind an hour ago is nobody's
    let lock = c.app.settings.data.join("charter.lock");
    let mut quickest = u128::MAX;
    for _ in 0..5 {
        std::fs::create_dir(&lock).unwrap();
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::open(&lock).unwrap().set_modified(hour_ago).unwrap();
        let t0 = std::time::Instant::now();
        assert!(c.again().contains("nothing changed") && !lock.exists());
        quickest = quickest.min(t0.elapsed().as_millis());
        // a wait takes five seconds each time; a busy machine only makes some of them slower
        if quickest < 4500 {
            return;
        }
    }
    panic!("it was waited for: {quickest} ms");
}

#[test]
fn a_copy_whose_first_commit_did_not_happen_gets_it() {
    let c = Cats::new();
    // also below a home folder that is a repository
    git(&c.root, &["init", "-q"]);
    git(&c.root, &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "dotfiles"]);
    put(&c.mine().join("teams/cats.yaml"), &c.two(""));
    git(&c.mine(), &["init", "-q"]);
    c.start();
    assert_eq!(git(&c.mine(), &["log", "--format=%s"]), "The team charter that came with purrclaws");
    assert_eq!(git(&c.mine(), &["status", "--porcelain"]), "");
    // and one that is no repository at all
    std::fs::remove_dir_all(c.mine().join(".git")).unwrap();
    c.start();
    assert_eq!(git(&c.mine(), &["log", "--format=%s"]), "The team charter that came with purrclaws");
}

#[test]
fn a_charter_without_a_history_still_gives_its_team() {
    let c = Cats::new();
    // something in the way of the repository
    put(&c.mine().join("teams/cats.yaml"), &c.two(""));
    put(&c.mine().join(".git"), "not a repository");
    let said = c.start();
    let why = format!("{} has no history, so nobody can add a member on the page: ", c.mine().display());
    assert!(said[0].starts_with(&why), "{said:?}");
    assert_eq!(said[1], "Cats: 2 members, new here");
}

#[test]
fn a_home_folder_nobody_may_write_in() {
    use std::os::unix::fs::PermissionsExt;
    let c = Cats::new();
    let team = c.root.join("team");
    let mode = |m: u32| std::fs::set_permissions(&team, std::fs::Permissions::from_mode(m)).unwrap();
    std::fs::create_dir(&team).unwrap();
    mode(0o555);
    if std::fs::create_dir(team.join("x")).is_ok() {
        eprintln!("skipped: this user may write anywhere");
        return;
    }
    let said = c.again();
    mode(0o755);
    assert!(said.starts_with("Cats: 2 members on thclaws, omp, new here; Ada: its home ~/team/ada could not be written"), "{said}");
    assert!(said.contains("Permission denied") && said.contains("; bo: its home "), "{said}");
    assert_eq!(c.start(), ["Cats: 2 members on thclaws, omp, nothing changed"]);
    assert!(c.agents("ada").contains("You never guess."));
}

// ── another name ──

impl Cats {
    fn called(&self, name: &str) -> String {
        self.two("").replace("name: Cats", &format!("name: {name}"))
    }
    fn file(&self, name: &str) -> PathBuf {
        self.mine().join(format!("teams/{name}.yaml"))
    }
    fn list(&self) -> Vec<(String, String)> {
        let row = |w: &Value| (w["id"].as_str().unwrap().to_string(), w["name"].as_str().unwrap().to_string());
        store::list(&self.app).iter().map(row).collect()
    }
}
fn pair(a: &str, b: &str) -> (String, String) {
    (a.into(), b.into())
}

#[test]
fn another_name_for_the_team_is_the_same_workspace() {
    let c = Cats::new();
    c.start();
    c.update("cats-bo", json!({ "soul": "My own Bo." })).unwrap();
    put(&c.file("cats"), &c.called("แก๊งแมว"));
    assert_eq!(c.start(), ["แก๊งแมว: 2 members on thclaws, omp; the team is called \"แก๊งแมว\" now (it was \"Cats\")"]);
    assert_eq!(c.list(), [pair("cats", "แก๊งแมว")]);
    let bots = store::get(&c.app, "cats").unwrap().bots;
    assert!(bots.iter().all(|b| b.team.as_deref() == Some("แก๊งแมว")) && c.ids() == ["cats-ada", "cats-bo"]);
    assert_eq!(c.bot("bo").soul.as_deref(), Some("My own Bo."));
    assert!(c.agents("ada").contains("## The team: แก๊งแมว"));
    assert_eq!(c.start(), ["แก๊งแมว: 2 members on thclaws, omp, nothing changed"]);
    // the page before it is read again: it is still this team's file, not a missing one
    put(&c.file("cats"), &c.called("Third"));
    let t = store::charter_team(&c.app, &store::get(&c.app, "cats").unwrap()).unwrap();
    assert_eq!((t.name.as_str(), t.file.as_str()), ("Third", "cats.yaml"));
    let ws = c.reread(&c.mine(), "cats").unwrap().ws;
    assert_eq!((ws.id.as_str(), ws.name.as_str()), ("cats", "Third"));
}

#[test]
fn a_member_that_is_not_in_the_file_yet_goes_with_the_team_to_its_new_name() {
    let c = Cats::new();
    c.start();
    // "Add a member" commits to a branch, so the file does not name it until somebody merges that
    let team = store::charter_team(&c.app, &store::get(&c.app, "cats").unwrap()).unwrap();
    store::join_member(&c.app, "cats", &team, &NewMember { name: "cy".into(), ..Default::default() }).unwrap().unwrap();
    put(&c.file("cats"), &c.called("Tigers"));
    c.start();
    let bots = store::get(&c.app, "cats").unwrap().bots;
    assert!(bots.len() == 3 && bots.iter().all(|b| b.team.as_deref() == Some("Tigers")), "{bots:?}");
    assert!(c.agents("cy").contains("## The team: Tigers") && c.agents("cy").contains("- Ada (lead)"), "{}", c.agents("cy"));
    assert!(c.agents("ada").contains("- cy"), "{}", c.agents("ada"));
    // and once the file has it, nothing is left to say about its team
    put(&c.file("cats"), &format!("{}  - name: cy\n", c.called("Tigers")));
    assert_eq!(c.start(), ["Tigers: 3 members on thclaws, omp, nothing changed"]);
}

#[test]
fn another_name_for_the_file_and_for_both_at_once() {
    let c = Cats::new();
    c.start();
    std::fs::rename(c.file("cats"), c.file("tomcats")).unwrap();
    assert_eq!(c.start(), ["Cats: 2 members on thclaws, omp, nothing changed"]);
    std::fs::remove_file(c.file("tomcats")).unwrap();
    put(&c.file("gang"), &c.called("The gang"));
    assert_eq!(c.start(), ["The gang: 2 members on thclaws, omp; the team is called \"The gang\" now (it was \"Cats\")"]);
    let r = imports::all(&c.app);
    assert_eq!(
        (r.len(), r[0].workspace.as_str(), r[0].team.as_deref(), r[0].file.as_deref()),
        (1, "cats", Some("The gang"), Some("gang.yaml"))
    );
    // a mistake in it does not make another team of these members take its place
    put(&c.file("gang"), "name: [The gang\n");
    put(&c.file("other"), &c.called("Other"));
    let said = c.start();
    assert!(said[0].starts_with("The gang: not read, so the team is as it was. teams/gang.yaml: YAML does not parse"), "{said:?}");
    assert_eq!(said[1..], ["Other: 2 members on thclaws, omp, new here"]);
}

#[test]
fn a_name_given_at_the_import_stays_and_a_deleted_team_stays_away_under_any_name() {
    let c = Cats::new();
    c.start();
    c.import("charter", &c.mine().to_string_lossy(), Some("Mine"), Some("Cats"), true).unwrap();
    put(&c.file("cats"), &c.called("New"));
    c.start();
    assert_eq!(c.list(), [pair("cats", "New"), pair("mine", "Mine")]);
    store::delete(&c.app, "cats").unwrap();
    put(&c.file("cats"), &c.called("Newer"));
    assert_eq!(
        c.start(),
        [
            "New: its workspace was deleted here, so it stays away",
            "Mine: 2 members on thclaws, omp; the team is called \"Newer\" now (it was \"New\")"
        ]
    );
}

#[test]
fn reading_again_is_for_a_workspace_of_that_source() {
    let c = Cats::new();
    c.start();
    assert_eq!(c.reread(&c.mine(), "nope").unwrap_err(), "no such workspace");
    let e = c.reread(&c.charter, "cats").unwrap_err();
    assert_eq!(e, format!("Cats came from {}, not from {}", c.mine().display(), c.dir()));
    store::create(&c.app, "By hand").unwrap();
    assert!(c.reread(&c.mine(), "by-hand").unwrap_err().starts_with("By hand came from nowhere: it was made by hand, not from "));
}

#[test]
fn a_new_team_called_as_another_teams_file_is_a_team_of_its_own() {
    let c = Cats::new();
    c.start();
    // cats.yaml has another team name by now, and somebody makes a new team "cats" in another file
    put(&c.file("cats"), &c.called("Tigers"));
    let dogs = "name: cats\nmembers:\n  - name: rex\n    body: ~/rex\n";
    put(&c.file("dogs"), dogs);
    let said = c.start();
    assert!(said[0].starts_with("Tigers: 2 members"), "{said:?}");
    assert_eq!(said[1..], ["cats 2: 1 member, new here"]);
    let of = |c: &Cats, team: &str| {
        let done = c.import("charter", &c.mine().to_string_lossy(), None, Some(team), false)?;
        Ok::<_, String>(done.ws.bots.into_iter().map(|b| b.name).collect::<Vec<_>>())
    };
    assert_eq!(of(&c, "cats").unwrap(), ["rex"]);
    assert_eq!(of(&c, "Tigers").unwrap(), ["Ada", "bo"]);
    assert_eq!(of(&c, "dogs").unwrap(), ["rex"], "by its file, when no team is called so");
    // the one that is meant has nobody in it: said, and the other one does not take its place
    put(&c.file("dogs"), "name: cats\nmembers: []\n");
    assert_eq!(of(&c, "cats").unwrap_err(), "teams/dogs.yaml members: must be a list with somebody in it");
    // a file without a name: is called as the file is
    put(&c.file("cats"), &c.two("").replace("name: Cats\n", ""));
    put(&c.file("dogs"), dogs);
    assert_eq!(of(&c, "cats").unwrap_err(), "teams/dogs.yaml name: \"cats\" is the name of teams/cats.yaml too: give one of them another");
}

#[test]
fn a_picture_that_cannot_be_read_does_not_say_the_member_knows_nothing() {
    let c = Cats::new();
    // a picture larger than the page shows
    std::fs::create_dir_all(c.charter.join("oracles/ada")).unwrap();
    std::fs::File::create(c.charter.join("oracles/ada/icon.png")).unwrap().set_len(1 << 30).unwrap();
    let done = c.import("charter", &c.dir(), None, Some("Cats"), true).unwrap();
    let said = done.changes.unwrap();
    assert!(said.len() == 1 && said[0].starts_with("Ada: its name and picture could not be put in its home ~/team/ada ("), "{said:?}");
    assert!(c.agents("ada").contains("You never guess."));
}

// ── a new member ──

#[test]
fn a_team_file_that_is_not_committed_yet_says_what_to_do() {
    let c = Cats::new();
    let m = |n: &str| NewMember { name: n.into(), ..Default::default() };
    let add = |file: &str, n: &str| add_member(&c.charter, file, &m(n), "t").map_err(|e| e.message);
    let commit = |what: &str| {
        git(&c.charter, &["add", "-A"]);
        git(&c.charter, &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "-m", what]);
    };
    git(&c.charter, &["init", "-q", "-b", "main"]);
    let dir = c.dir();
    assert_eq!(
        add("cats.yaml", "cy").unwrap_err(),
        format!(
            "{dir} has no commit yet, so there is nothing to start a branch from: git -C {dir} add -A && git -C {dir} commit -m \"The team charter\""
        )
    );
    commit("ours");
    std::fs::rename(c.charter.join("teams/cats.yaml"), c.charter.join("teams/gang.yaml")).unwrap();
    assert!(add("gang.yaml", "cy").unwrap_err().starts_with(&format!(
        "teams/gang.yaml is not in the last commit of {dir}, where a new member starts from: git -C {dir} add -A && git -C {dir} commit -m"
    )));
    // a list the edit does not understand is not committed, and the next try can use the name
    c.team_file("gang", "name: Cats\nmembers:\n  ada: Leads\n");
    commit("a map, not a list");
    assert_eq!(add("gang.yaml", "cy").unwrap_err(), "could not add cy to members: in the team file: write it in by hand");
    assert_eq!(git(&c.charter, &["branch", "--list", "purrbot/*"]), "");
    c.team_file("gang", &c.two(""));
    commit("mended");
    assert_eq!(add("gang.yaml", "cy").unwrap().files, ["teams/gang.yaml", "oracles/cy/config.yaml"]);
}

#[test]
fn a_place_that_is_taken_is_refused() {
    let c = Cats::new();
    c.save();
    let t = c.teams().remove(0);
    let m = |n: &str| NewMember { name: n.into(), ..Default::default() };
    let can = |m: NewMember| store::can_join(&c.app, "cats", &t, &m).map_err(|e| e.message);
    assert_eq!(can(m("bo")).unwrap_err(), format!("Cats already has a member in {}: bo", c.home_s("bo")));
    let e = can(NewMember { body: some("some/where"), ..m("cy") }).unwrap_err();
    assert_eq!(e, "the folder must be an absolute path (/... or ~/...): some/where");
    let join = |m: NewMember| store::join_member(&c.app, "cats", &t, &m).unwrap();
    assert!(join(NewMember { machine: some("elsewhere"), ..m("cy") }).is_none());
    assert!(join(NewMember { body: some(&c.home_s("not-here")), ..m("cy") }).is_none());
    let b = join(m("cy")).unwrap();
    assert_eq!((b.id.as_str(), b.cwd), ("cats-cy", c.home_s("cy")));
}

// ── reading it again ──

#[test]
fn a_changed_charter_shows_after_a_restart() {
    let c = Cats::new();
    c.start();
    c.change("bo", "engine: thclaws\nsoul: You are Bo, and you test.\n");
    assert_eq!(c.again(), "Cats: 2 members on thclaws; bo: a new soul; bo: engine \"omp\" → \"thclaws\"");
    assert_eq!((c.bot("bo").engine, c.bot("bo").soul), (some("thclaws"), some("You are Bo, and you test.")));
    assert!(c.agents("bo").contains("and you test"));
    c.change_team(&c.team("", "  - name: ada\n    role: Leads well\n  - name: cy\n    role: New\n"));
    let said = c.again();
    assert!(
        said.contains(&format!("Ada: title \"Leads\" → \"Leads well\"; cy joined; bo left the team (its folder {} stays)", c.home_s("bo"))),
        "{said}"
    );
    assert_eq!(c.ids(), ["cats-ada", "cats-cy"]);
    assert!(c.agents("cy").contains("# cy · New") && c.home("bo").join("AGENTS.md").exists());
    assert!(c.again().contains("nothing changed"));
}

#[test]
fn what_somebody_changed_in_the_app_stays() {
    let c = Cats::new();
    c.start();
    c.update("cats-bo", json!({ "soul": "My own Bo.", "title": "" })).unwrap();
    assert!(c.again().contains("nothing changed"), "the charter says what it said before");
    c.change("bo", "engine: thclaws\nsoul: The charter's new Bo.\n");
    assert_eq!(
        c.again(),
        "Cats: 2 members on thclaws; bo: soul stays as it was set in the app (the file says another soul); bo: engine \"omp\" → \"thclaws\""
    );
    let bo = c.bot("bo");
    assert_eq!((bo.soul.as_deref(), bo.engine.as_deref(), bo.title), (Some("My own Bo."), Some("thclaws"), None));
    assert!(c.agents("bo").contains("My own Bo.") && c.again().contains("nothing changed"));
    // back to the charter's words: from then on it follows the charter again
    c.update("cats-bo", json!({ "soul": "The charter's new Bo." })).unwrap();
    c.change("bo", "engine: thclaws\nsoul: A third Bo.\n");
    c.start();
    assert_eq!(c.bot("bo").soul.as_deref(), Some("A third Bo."));
}

#[test]
fn members_that_leave_and_members_added_in_the_app() {
    let c = Cats::new();
    c.start();
    c.update("cats-bo", json!({ "title": "Mine" })).unwrap();
    let cy = NewBot { name: some("Cy"), id: some("cy"), workspace: some("cats"), cwd: some(&c.home_s("cy")), ..Default::default() };
    store::create_bot(&c.app, &cy).unwrap();
    c.change_team(&c.team("", "  - name: ada\n    role: Leads\n"));
    assert!(c.again().contains("bo is not in the file any more; it stays, because it was changed in the app"));
    assert_eq!(c.ids(), ["cats-ada", "cats-bo", "cy"]);
    c.change_team(&c.team("", "  - name: ada\n    role: Leads\n  - name: cy\n    role: From the charter\n    engine: omp\n"));
    c.start();
    assert_eq!(c.ids(), ["cats-ada", "cy", "cats-bo"]);
    let cy = c.bot("cy");
    assert_eq!((cy.name.as_str(), cy.title.as_deref(), cy.engine.as_deref()), ("Cy", Some("From the charter"), Some("omp")));
}

#[test]
fn a_mistake_in_the_charter_leaves_the_team_as_it_was() {
    let c = Cats::new();
    c.start();
    c.change("bo", "engine: gpt\nsoul: x\n");
    assert!(
        c.again().starts_with("Cats: not read, so the team is as it was. oracles/bo/config.yaml engine: engine \"gpt\" is not one of: ")
    );
    c.change("bo", "engine: [omp\n");
    assert!(c.again().contains("oracles/bo/config.yaml: YAML does not parse"));
    assert_eq!(c.bot("bo").soul.as_deref(), Some("You are Bo, who builds."));
    c.change_team("name: [Cats\n");
    assert!(c.again().contains("teams/cats.yaml: YAML does not parse"));
    assert_eq!(c.ids().len(), 2);
}

#[test]
fn a_deleted_team_stays_away_and_a_new_team_file_is_brought_in() {
    let c = Cats::new();
    c.start();
    store::delete(&c.app, "cats").unwrap();
    assert_eq!(c.again(), "Cats: its workspace was deleted here, so it stays away");
    assert!(store::list(&c.app).is_empty());
    let dogs = c.team("", "  - name: rex\n").replace("Cats", "Dogs");
    put(&c.mine().join("teams/dogs.yaml"), &dogs);
    let mine = c.mine().to_string_lossy().into_owned();
    assert_eq!(charter_start::read(&c.app, &mine), ["Cats: its workspace was deleted here, so it stays away", "Dogs: 1 member, new here"]);
    // asked for by hand, it comes back
    c.import("charter", &mine, None, Some("Cats"), true).unwrap();
    assert_eq!((c.ids().len(), imports::all(&c.app).len()), (2, 2));
}

#[test]
fn an_import_by_hand_is_the_same_reading() {
    let c = Cats::new();
    c.start();
    c.update("cats-ada", json!({ "engine": "omp" })).unwrap();
    c.change("ada", "display: Ada\nengine: thclaws\nmodel: zai/other\nsoul: You are Ada.\n");
    let r = c.import("charter", &c.mine().to_string_lossy(), None, Some("Cats"), true).unwrap();
    assert!(r.changes.unwrap().contains(&"Ada: model \"zai/glm-test\" → \"zai/other\"".to_string()));
    assert_eq!((c.bot("ada").engine, c.bot("ada").model), (some("omp"), some("zai/other")));
}

#[test]
fn another_team_under_the_same_name_is_set_aside_not_lost() {
    let c = Cats::new();
    c.start();
    let f = c.root.join("cats.yaml");
    put(&f, &format!("bots:\n  - {{ name: Z, soul: hi, cwd: {} }}\n", c.home_s("z")));
    c.import("fleet", &f.to_string_lossy(), Some("Cats"), None, true).unwrap();
    assert_eq!(c.bot("Z").id, "z");
    let kept = std::fs::read_dir(c.app.settings.data.join("workspaces/replaced")).unwrap().next().unwrap().unwrap().path();
    let old: Value = serde_json::from_slice(&std::fs::read(kept).unwrap()).unwrap();
    assert_eq!(old["bots"].as_array().unwrap().len(), 2);
}

#[test]
fn a_folder_knows_whose_home_it_is() {
    let c = Cats::new();
    c.start();
    let m = store::member_at(&c.app, &format!("{}/", c.home_s("bo"))).unwrap();
    assert_eq!((m.workspace.as_str(), m.bot.id.as_str(), m.bot.engine.as_deref()), ("cats", "cats-bo", Some("omp")));
    assert!(store::member_at(&c.app, &c.root.to_string_lossy()).is_none());
    store::delete(&c.app, "cats").unwrap();
    assert!(store::member_at(&c.app, &c.home_s("bo")).is_none());
}

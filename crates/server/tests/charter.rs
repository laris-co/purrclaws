//! The team charter: what is read from it, the checker's words, the homes it gives, the first start, and reading it again
//! without losing what somebody changed in the app. Every charter here is written into a temporary folder with homes
//! beside it. (The old test/server/workspaces/charter.test.ts.)

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use purrclaws::workspaces::store::{self, Import, Imported, NewBot, Patch, WsBot};
use purrclaws::workspaces::{charter_start, homes, imports, team_check, teams};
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
        format!("name: Cats\nlead: ada\nbodies: {}/{{name}}\n{more}members:\n{members}", self.root.join("team").display())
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
        let req = Import { kind: kind.into(), path: path.into(), name: name.map(String::from), team: team.map(String::from), save };
        store::import(&self.app, &req).map_err(|e| e.message)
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
    let r = team_check::check(&c.app, &c.root.to_string_lossy(), None);
    assert!(r.lines[0].text.starts_with("not a charter: no teams/ in ") && r.kind.is_none());
    // a team file that is a link to nowhere is no mistake of the charter
    std::os::unix::fs::symlink("/not/there.yaml", c.charter.join("teams/dogs.yaml")).unwrap();
    assert_eq!(c.check(None)[1], "warning teams/dogs.yaml: is a link to a file that is not on this machine");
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

//! The team routes over HTTP: making, importing and changing a team, its charter, new bots and their pictures, what a
//! person with role user is told.

mod common;

use common::{Server, error};
use reqwest::Method;
use serde_json::{Value, json};

struct Team(Server);

impl Team {
    async fn new() -> Self {
        Self(Server::start().await)
    }
    async fn send(&self, m: Method, path: &str, body: Value) -> (u16, Value) {
        let r = self.0.ask(m, path, &[], Some(&body.to_string())).await;
        (r.status().as_u16(), r.json().await.unwrap())
    }
    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.send(Method::POST, path, body).await
    }
    async fn get(&self, path: &str) -> (u16, Value) {
        let r = self.0.get(path).await;
        (r.status().as_u16(), r.json().await.unwrap())
    }
    fn put(&self, rel: &str, text: impl AsRef<[u8]>) -> String {
        let f = self.0.app.settings.home.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, text).unwrap();
        f.to_string_lossy().into()
    }
    fn home(&self) -> String {
        self.0.app.settings.home.to_string_lossy().into()
    }
}
fn no(e: &str) -> (u16, Value) {
    (400, json!({ "error": e }))
}

#[tokio::test]
async fn a_team_made_by_hand() {
    let t = Team::new().await;
    assert_eq!(t.get("/api/workspaces").await.1, json!([{ "id": "local", "name": "This computer", "kind": "local" }]));
    let (status, w) = t.post("/api/workspaces/new", json!({ "name": "  Second Team! " })).await;
    assert_eq!((status, w["id"].as_str(), w["name"].as_str(), &w["bots"]), (200, Some("second-team"), Some("Second Team!"), &json!([])));
    assert_eq!(t.post("/api/workspaces/new", json!({ "name": "Second team" })).await.1["id"], "second-team-2");
    assert!(t.post("/api/workspaces/new", json!({ "name": "ทีมไทย" })).await.1["id"].as_str().unwrap().starts_with("ws-"));
    assert_eq!(t.post("/api/workspaces/new", json!({ "name": " " })).await, no("a workspace needs a name"));

    let alpha = t.put("code/alpha-oracle/CLAUDE.md", "# Alpha · Keeps the page\n\nYou are Alpha. You look\nafter it.\n\n## More\n");
    let alpha = alpha.trim_end_matches("/CLAUDE.md");
    let add = |b: Value| t.post("/api/workspaces/second-team/add", b);
    let (_, b) = add(json!({ "cwd": alpha })).await;
    assert_eq!(
        b,
        json!({ "id": "alpha-oracle", "name": "Alpha", "title": "Keeps the page", "team": "Second Team!", "soul": "You are Alpha. You look after it.", "cwd": alpha })
    );
    assert!(!std::path::Path::new(alpha).join(".purrbot").exists(), "nothing is written into the folder");
    t.put("code/blue-door-oracle/x", "");
    let (_, b) = add(json!({ "cwd": "~/code/blue-door-oracle/", "model": "zai/glm-5.4" })).await;
    assert_eq!((b["name"].as_str(), b["model"].as_str()), (Some("Blue Door Oracle"), Some("zai/glm-5.4")));
    assert_eq!(add(json!({ "cwd": alpha })).await, no("Second Team! already has alpha-oracle"));
    assert_eq!(add(json!({ "cwd": "code" })).await, no("no such folder on this computer: code"));
    assert_eq!(t.post("/api/workspaces/nobody/add", json!({ "cwd": alpha })).await, no("no such workspace"));
    // its bots are opened together in a herdr session of the team's name
    assert_eq!(t.get("/api/workspaces/second-team").await.1["bots"][0]["session"], "second-team");

    assert_eq!(t.send(Method::DELETE, "/api/workspaces/second-team", json!({})).await, (200, json!({ "ok": true })));
    assert_eq!(t.get("/api/workspaces/second-team").await, (404, json!({ "error": "no such workspace" })));
    assert_eq!(t.get("/api/workspaces/..%2fconfig").await, (404, json!({ "error": "not found" })));
    // a team may be called like one of the routes
    t.post("/api/workspaces/new", json!({ "name": "New" })).await;
    assert_eq!(t.get("/api/workspaces/new").await.1["name"], "New");
    assert_eq!(error(t.0.get("/api/workspaces/second-team-2/add").await).await, (404, "not found".into()));
}

#[tokio::test]
async fn bot_settings() {
    let t = Team::new().await;
    t.post("/api/workspaces/new", json!({ "name": "T" })).await;
    let (_, r) = t.post("/api/bots", json!({ "name": "Alpha", "workspace": "t", "chief": true, "soul": "x", "team": "" })).await;
    let folder = format!("{}/.purrbot-bots/t/alpha-oracle", t.home());
    assert_eq!(
        r,
        json!({ "bot": { "id": "alpha", "name": "Alpha", "team": "T", "chief": true, "soul": "x", "cwd": folder }, "workspace": "t", "folder": folder, "key": "oracle:alpha-oracle" })
    );
    let put = |b: Value| t.send(Method::PUT, "/api/workspaces/t/bots/alpha", b);
    let sid = "a1000000-0000-4000-8000-000000000001";
    let (_, b) = put(
        json!({ "title": " Looks after ", "aliases": "alfa, a\nAlpha, alfa", "soul": "ก".repeat(2100), "model": "", "mainSession": sid }),
    )
    .await;
    assert_eq!((b["title"].as_str(), &b["aliases"], b["mainSession"].as_str()), (Some("Looks after"), &json!(["alfa", "a"]), Some(sid)));
    assert_eq!((b["soul"].as_str().unwrap().chars().count(), b.get("model")), (2000, None));
    let (_, b) = put(json!({ "aliases": ["one", "two"] })).await;
    assert_eq!((&b["aliases"], b["mainSession"].as_str()), (&json!(["one", "two"]), Some(sid)), "a field left out stays");
    assert_eq!(put(json!({ "mainSession": null })).await.1.get("mainSession"), None);
    assert_eq!(put(json!({ "name": " " })).await, no("a bot needs a name"));
    assert_eq!(put(json!({ "cwd": "" })).await, no("a bot needs a folder"));
    assert_eq!(put(json!({ "engine": "gpt" })).await, no("engine \"gpt\" is not one of: thclaws, omp, fake"));
    assert_eq!(put(json!({ "engine": "omp" })).await.1["engine"], "omp");
    assert_eq!(t.send(Method::PUT, "/api/workspaces/t/bots/nobody", json!({ "name": "x" })).await, no("no such bot"));
    assert_eq!(put(json!({ "aliases": 5 })).await.0, 422);

    assert_eq!(
        t.post("/api/bots", json!({ "name": "Alpha", "workspace": "t" })).await,
        no("this workspace already has a bot with id alpha")
    );
    assert_eq!(
        t.post("/api/bots", json!({ "name": "ซีต้า" })).await,
        no("give the bot an id in English letters (it names the folder), e.g. fah-fun")
    );
    assert_eq!(t.post("/api/bots", json!({ "name": "Theta", "cwd": "theta" })).await, no("the folder must be an absolute path"));
    assert_eq!(t.post("/api/bots", json!({ "name": "Theta", "workspace": "nobody" })).await, no("no such workspace"));
    let (_, r) = t.post("/api/bots", json!({ "name": "Zeta", "soul": "You are Zeta." })).await;
    assert_eq!((r["workspace"].as_str(), r["key"].as_str()), (Some("local"), Some("oracle:zeta-oracle")));
    assert_eq!(std::fs::read_to_string(format!("{}/AGENTS.md", r["folder"].as_str().unwrap())).unwrap(), "# Zeta\n\nYou are Zeta.\n");
    let trust = |b: &str| t.post(Box::leak(format!("/api/workspaces/t/bots/{b}/trust").into_boxed_str()), json!({}));
    assert_eq!(trust("alpha").await, (409, json!({ "error": "no pane of this member is waiting at a prompt" })));
    assert_eq!(trust("nobody").await, (404, json!({ "error": "no such member" })));
}

#[tokio::test]
async fn a_team_file() {
    let t = Team::new().await;
    let text = "defaults: { team: Day, session: demo, sleep: adhoc }\nteams:\n  - { name: Day, brief: Keeps it open }\nbots:\n  - { name: Alpha, title: 5, chief: true, model: claude/claude-sonnet-5, soul: hi, cwd: ~/bots/a }\n  - { name: เบต้า, model: codex/x, sleep: longrun, quiet: 4h, cwd: ~/bots/b }\n  - { name: Gamma Ray, aliases: [g, 7] }\n";
    let f = t.put("team file.yaml", text);
    let import = |b: Value| t.post("/api/workspaces/import", b);
    let (_, w) = import(json!({ "path": "~/team file.yaml" })).await;
    let h = t.home();
    assert_eq!(
        w["bots"],
        json!([
            { "id": "a", "name": "Alpha", "title": "5", "team": "Day", "chief": true, "model": "sonnet", "soul": "hi", "cwd": format!("{h}/bots/a"), "session": "demo", "sleep": "adhoc" },
            { "id": "b", "name": "เบต้า", "team": "Day", "chief": false, "cwd": format!("{h}/bots/b"), "session": "demo", "sleep": "longrun", "quietMin": 240 },
            { "id": "gamma-ray", "name": "Gamma Ray", "aliases": ["g", "7"], "team": "Day", "chief": false, "cwd": format!("{h}/.purrbot-bots/gamma-ray"), "session": "demo", "sleep": "adhoc" },
        ])
    );
    assert_eq!(
        (w["id"].as_str(), &w["teams"], w.get("changes")),
        (Some("day"), &json!([{ "name": "Day", "brief": "Keeps it open" }]), None)
    );
    assert_eq!(t.get("/api/workspaces/day").await.0, 404, "a look writes nothing");
    let save = json!({ "type": "fleet", "path": f, "name": "From a file", "save": true });
    assert_eq!(import(save.clone()).await.1.get("changes"), None);
    assert_eq!(import(save).await.1["changes"], json!([]), "the same file again");
    assert!(std::path::Path::new(&h).join("bots/a/AGENTS.md").exists());

    let (_, c) = t.get("/api/workspaces/from-a-file/charter").await;
    assert_eq!(c, json!({ "repo": f, "head": "team file", "files": [{ "path": "team file.yaml", "text": text }] }));
    let r = t.0.get("/api/workspaces/from-a-file/charter/file").await;
    assert_eq!((r.headers()["content-type"].to_str().unwrap(), r.headers()["cache-control"].to_str().unwrap()), ("text/yaml", "no-store"));
    assert_eq!(r.headers()["content-disposition"], "attachment; filename=\"team_file.yaml\"");
    assert_eq!(r.text().await.unwrap(), text);

    t.post("/api/workspaces/new", json!({ "name": "Empty" })).await;
    for p in ["/api/workspaces/empty/charter", "/api/workspaces/empty/charter/file"] {
        assert_eq!(t.get(p).await, (404, json!({ "error": "this workspace has no team file" })));
    }
    assert_eq!(import(json!({ "path": "/nothing.yaml" })).await, no("not found: /nothing.yaml"));
    t.put("list.yaml", "- a\n");
    assert_eq!(import(json!({ "path": "~/list.yaml" })).await, no("no bots in that source"));
    assert_eq!(import(json!({ "type": "git", "path": "/x" })).await.0, 422);
    assert_eq!(t.post("/api/workspaces/check", json!({})).await, no("path?"));
    let (_, c) = t.post("/api/workspaces/check", json!({ "path": f })).await;
    assert_eq!((c["type"].as_str(), c["ok"].as_bool(), c["bots"].as_u64()), (Some("fleet"), Some(true), Some(3)));
}

#[tokio::test]
async fn an_openbot_import() {
    let t = Team::new().await;
    let doc = json!({ "format": "openbot-agent-import", "version": 1,
        "agents": [{ "key": "alpha", "name": "Alpha", "description": "You are Alpha.", "memories": ["x", "It runs on claude/claude-sonnet-5."] }, { "key": "Epsilon!", "name": "Epsilon" }],
        "channels": [{ "name": "Day", "instructions": "Keep it open", "members": ["alpha"], "lead": "alpha" }] });
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file("openbot-import.json", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut z, doc.to_string().as_bytes()).unwrap();
    let f = t.put("openbot.zip", z.finish().unwrap().into_inner());
    // alpha has a repository of its own on this machine
    t.put("code/alpha-oracle/x", "");
    let repo = format!("{}/code/alpha-oracle", t.home());
    t.put(
        ".maw/oracles.json",
        json!({ "oracles": [{ "name": "alpha", "org": "acme", "repo": "alpha-oracle", "local_path": repo }] }).to_string(),
    );
    let (status, w) = t.post("/api/workspaces/import", json!({ "type": "openbot", "path": f, "save": true })).await;
    assert_eq!(status, 200);
    assert_eq!(
        w["bots"],
        json!([
            { "id": "alpha", "name": "Alpha", "team": "Day", "chief": true, "soul": "You are Alpha.", "model": "sonnet", "cwd": repo },
            { "id": "epsilon", "name": "Epsilon", "chief": false, "cwd": format!("{}/.purrbot-bots/epsilon", t.home()) },
        ])
    );
    let (_, c) = t.get("/api/workspaces/day/charter").await;
    assert_eq!(
        (c["files"][0]["kind"].as_str(), c["files"][0]["download"].as_str()),
        (Some("zip"), Some("/api/workspaces/day/charter/file"))
    );
    t.put("other.json", r#"{"format":"x"}"#);
    let import = |p: &str| t.post("/api/workspaces/import", json!({ "type": "openbot", "path": p }));
    assert_eq!(import("~/other.json").await, no("not an OpenBot agent import (format x)"));
    t.put("no.zip", "no");
    assert_eq!(import("~/no.zip").await, no("no openbot-import.json in that file"));
}

#[tokio::test]
async fn the_charter_and_a_new_member() {
    let t = Team::new().await;
    let h = t.home();
    t.put("shipped/teams/cats.yaml", "name: Cats\nlead: ada\nbodies: ~/team/{name}\nmembers: # who\n  - name: ada\n    role: Leads\n");
    t.put("shipped/oracles/ada/config.yaml", "engine: omp\nsoul: You are Ada.\n");
    let app = t.0.app.clone();
    let from = format!("{h}/shipped");
    let said = tokio::task::spawn_blocking(move || purrclaws::workspaces::charter_start::start(&app, Some(&from), None)).await.unwrap();
    assert_eq!(said[1], "Cats: 1 member on omp, new here");
    assert_eq!(t.get("/api/info").await.1["charter"], format!("{h}/charter"));
    let (_, l) = t.get("/api/teams").await;
    assert_eq!(
        (l["charter"].as_str(), l["host"].as_str(), l["teams"][0]["name"].as_str()),
        (Some(format!("{h}/charter").as_str()), Some("testbox"), Some("Cats"))
    );
    assert!(l["teams"][0]["members"][0].get("soul").is_none(), "the list says who, not their souls");
    let (_, l) = t.get("/api/teams?path=~/not-there").await;
    assert_eq!(
        l,
        json!({ "charter": format!("{h}/not-there"), "host": "testbox", "teams": [], "error": format!("no charter repo at {h}/not-there") })
    );

    let (_, c) = t.get("/api/workspaces/cats/charter").await;
    let paths: Vec<_> = c["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!((paths, &c["check"]), (vec!["teams/cats.yaml", "oracles/ada/config.yaml"], &json!([])));
    assert!(c["head"].as_str().unwrap().ends_with(" The team charter that came with purrclaws"), "{c}");
    assert_eq!(t.get("/api/workspaces/cats/charter/file").await.0, 404, "a repository is no file to download");
    assert_eq!(t.get("/api/workspaces/cats").await.1["bots"][0]["machine"], Value::Null);

    let add = |b: Value| t.post("/api/workspaces/cats/charter/members", b);
    let (status, r) =
        add(json!({ "name": "mee", "role": "Answers the phone", "engine": "omp", "soul": "You are Mee.\n\nYou never shout." })).await;
    assert_eq!(
        (status, r["inWorkspace"].as_bool(), &r["files"]),
        (200, Some(true), &json!(["teams/cats.yaml", "oracles/mee/config.yaml"])),
        "{r}"
    );
    assert_eq!(r["diff"], "oracles/mee/config.yaml | 7 +++++++\n teams/cats.yaml         | 2 ++\n 2 files changed, 9 insertions(+)");
    let charter = std::path::Path::new(&h).join("charter");
    let git = |a: &[&str]| {
        let o = std::process::Command::new("git").arg("-C").arg(&charter).args(a).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let branch = r["branch"].as_str().unwrap();
    assert!(
        git(&["show", &format!("{branch}:oracles/mee/config.yaml")])
            .ends_with("engine: omp\nenabled: true\nsoul: |\n  You are Mee.\n\n  You never shout.")
    );
    assert_eq!(git(&["log", "-1", "--format=%s|%an", branch]), "charter: add mee (Answers the phone)|purrclaws");
    assert_eq!(git(&["status", "--porcelain", "--branch"]), "## main", "the charter in use is as it was, until somebody merges the branch");
    assert!(std::fs::read_to_string(format!("{h}/team/mee/AGENTS.md")).unwrap().starts_with("# mee · Answers the phone\n\nYou are Mee."));
    // merged and read again, it is the same member
    git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "merge", "-q", branch]);
    let app = t.0.app.clone();
    let said = tokio::task::spawn_blocking(move || {
        purrclaws::workspaces::charter_start::read(&app, &format!("{}/charter", app.settings.home.display()))
    })
    .await
    .unwrap();
    assert_eq!(said, ["Cats: 2 members on omp, nothing changed"]);

    assert_eq!(add(json!({ "name": "mee" })).await, no(&format!("Cats already has a member in {h}/team/mee: mee")));
    assert_eq!(add(json!({ "name": "No Spaces" })).await, no("name: lowercase letters, digits and - only"));
    assert_eq!(add(json!({ "name": "zed", "engine": "gpt" })).await, no("engine \"gpt\" is not one of: thclaws, omp, fake"));
    let (_, r) = add(json!({ "name": "far", "machine": "otherbox" })).await;
    assert_eq!(r["inWorkspace"], false, "it joins when the charter is read on its machine");
    assert_eq!(
        t.post("/api/workspaces/nobody/charter/members", json!({ "name": "x" })).await,
        (404, json!({ "error": "no such workspace" }))
    );

    // a bot made in the app goes into the charter too
    let (_, r) = t.post("/api/bots", json!({ "name": "Kappa", "workspace": "cats", "title": "New here" })).await;
    assert_eq!(r["charter"]["files"], json!(["teams/cats.yaml", "oracles/kappa-oracle/config.yaml"]), "{r}");
    t.post("/api/workspaces/new", json!({ "name": "By hand" })).await;
    assert_eq!(t.post("/api/workspaces/by-hand/charter/members", json!({ "name": "xy" })).await, no("not a charter workspace"));
}

/// The page's Read it again on the charter that ships: another name for the team, a dash too many, a number as the purpose.
#[tokio::test]
async fn read_it_again() {
    let t = Team::new().await;
    let h = t.home();
    let app = t.0.app.clone();
    let from = std::fs::canonicalize(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../charter")).unwrap();
    let said = tokio::task::spawn_blocking(move || purrclaws::workspaces::charter_start::start(&app, from.to_str(), None)).await.unwrap();
    assert_eq!(said[1], "Clowder: 5 members on thclaws, omp, new here");
    let file = std::path::Path::new(&h).join("charter/teams/clowder.yaml");
    let was = std::fs::read_to_string(&file).unwrap();
    let again = |ws: &str| {
        t.post(
            "/api/workspaces/import",
            json!({ "type": "charter", "path": "~/charter", "team": "Clowder", "workspace": ws, "save": true }),
        )
    };
    assert_eq!(again("clowder").await.1["changes"], json!([]));
    std::fs::write(&file, format!("{}\n  -\n", was.trim_end())).unwrap();
    assert_eq!(again("clowder").await, no("teams/clowder.yaml members[5]: must be a map (name:, role:, ...)"));
    assert_eq!(t.get("/api/teams").await.1["teams"][0]["members"].as_array().unwrap().len(), 5);
    let (_, c) = t.get("/api/workspaces/clowder/charter").await;
    assert_eq!((&c["check"][0]["level"], &c["check"][0]["text"]), (&json!("error"), &json!("must be a map (name:, role:, ...)")));

    let purpose = was.lines().find(|l| l.starts_with("purpose:")).unwrap();
    std::fs::write(&file, was.replace("name: Clowder", "name: แก๊งแมว").replace(purpose, "purpose: 2027")).unwrap();
    // before it is read, the page still finds the team's file
    assert_eq!(t.get("/api/workspaces/clowder/charter").await.1["files"].as_array().unwrap().len(), 6);
    let (status, w) = again("clowder").await;
    assert_eq!((status, &w["id"], &w["name"]), (200, &json!("clowder"), &json!("แก๊งแมว")), "{w}");
    assert_eq!(w["changes"], json!(["the team is called \"แก๊งแมว\" now (it was \"Clowder\")", "a new purpose"]));
    let rows = t.get("/api/workspaces").await.1;
    assert_eq!((rows.as_array().unwrap().len(), &rows[1]["id"], &rows[1]["name"]), (2, &json!("clowder"), &json!("แก๊งแมว")));
    // a new member goes into that team's file, whatever it is called
    let git = |a: &[&str]| {
        assert!(std::process::Command::new("git").arg("-C").arg(format!("{h}/charter")).args(a).output().unwrap().status.success());
    };
    git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qam", "another name"]);
    let (status, r) = t.post("/api/workspaces/clowder/charter/members", json!({ "name": "mee" })).await;
    assert_eq!((status, &r["files"][0], &r["inWorkspace"]), (200, &json!("teams/clowder.yaml"), &json!(true)), "{r}");
    assert_eq!(again("nobody").await, no("no such workspace"));

    // a charter that is no repository says so where its commit would be
    std::fs::remove_dir_all(format!("{h}/charter/.git")).unwrap();
    assert_eq!(t.get("/api/workspaces/clowder/charter").await.1["head"], format!("git: {h}/charter is not in a git repository"));
}

#[tokio::test]
async fn pictures() {
    let t = Team::new().await;
    t.put("notes/x", "");
    let q = format!("/api/bots/icon?key=oracle:n&folder={}/notes", t.home());
    let put = |kind: &'static str, body: &'static str, q: String| async move {
        let r = t.0.ask(Method::PUT, &q, &[("content-type", kind)], Some(body)).await;
        (r.status().as_u16(), r.json::<Value>().await.unwrap(), t)
    };
    let (status, v, t) = put("image/svg+xml", "<svg/>", q.clone()).await;
    assert_eq!((status, v["source"].as_str()), (200, Some("repo")));
    let r = t.0.get(v["iconUrl"].as_str().unwrap()).await;
    assert_eq!(
        (r.headers()["content-type"].to_str().unwrap(), r.headers()["cache-control"].to_str().unwrap()),
        ("image/svg+xml", "max-age=31536000")
    );
    assert!(r.headers()["content-security-policy"].to_str().unwrap().contains("sandbox"), "a drawing runs no script");
    assert_eq!(r.text().await.unwrap(), "<svg/>");
    let (_, all) = t.post("/api/bots/identities", json!([{ "key": "oracle:n", "folder": "~/notes" }, { "key": "nobody" }])).await;
    assert_eq!((all["oracle:n"]["source"].as_str(), &all["nobody"]), (Some("repo"), &json!({ "source": null })));
    assert_eq!(t.send(Method::DELETE, &q, json!({})).await.1, json!({ "source": "repo" }));
    let r = t.0.get(&q).await;
    assert_eq!((r.status().as_u16(), r.headers()["content-type"].to_str().unwrap().to_string()), (404, "text/plain; charset=utf-8".into()));
    assert_eq!(r.text().await.unwrap(), "no icon");
    let big = "x".repeat(4 * 1024 * 1024 + 1);
    let r = t.0.ask(Method::PUT, &q, &[("content-type", "image/png")], Some(&big)).await;
    assert_eq!(error(r).await, (400, "icon must be under 4 MB".into()));
}

#[tokio::test]
async fn what_a_bot_remembers() {
    let t = Team::new().await;
    let line =
        |n: u32| json!({ "at": n, "login": "mai", "name": "Mai", "role": "user", "session": "s", "gist": format!("g{n}") }).to_string();
    std::fs::create_dir_all(t.0.app.settings.data.join("memory")).unwrap();
    std::fs::write(t.0.app.settings.data.join("memory/t--a.jsonl"), format!("{}\nbroken\n{}\n{}", line(1), line(2), line(3))).unwrap();
    let (_, l) = t.get("/api/bot-memory?ws=t&bot=a&limit=2").await;
    assert_eq!((l[0]["gist"].as_str(), l[1]["gist"].as_str(), l.as_array().unwrap().len()), (Some("g2"), Some("g3"), 2));
    assert_eq!(t.get("/api/bot-memory?ws=t&bot=../a").await.1, json!([]));
    assert_eq!(t.send(Method::DELETE, "/api/bot-memory?ws=t&bot=a", json!({})).await.1, json!({ "ok": true }));
    assert_eq!(t.get("/api/bot-memory?ws=t&bot=a").await.1, json!([]));
}

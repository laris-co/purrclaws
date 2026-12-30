//! /api/brain over real HTTP: the cases of the Bun server's own test (test/server/routes/brain.test.ts), then a build, a
//! search, the map and what a node says.

mod common;

use common::{Server, error};
use reqwest::Method;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn write(dir: &Path, file: &str, text: &str) {
    let f = dir.join(file);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, text).unwrap();
}
fn folder(s: &Server, name: &str) -> PathBuf {
    let d = s.app.settings.home.join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}
async fn get(s: &Server, path: &str, cwd: &Path) -> (u16, Value) {
    let (path, more) = path.split_once('?').unwrap_or((path, ""));
    let q = url::form_urlencoded::Serializer::new(String::new()).append_pair("cwd", &cwd.to_string_lossy()).finish();
    let r = s.get(&format!("/api/brain{path}?{q}&{more}")).await;
    (r.status().as_u16(), r.json().await.unwrap())
}
async fn send(s: &Server, m: Method, path: &str, body: Value) -> (u16, Value) {
    let r = s.ask(m, &format!("/api/brain{path}"), &[], Some(&body.to_string())).await;
    (r.status().as_u16(), r.json().await.unwrap())
}

/// how many links the overview counts
async fn done_links(s: &Server, d: &Path) -> u64 {
    get(s, "/overview", d).await.1["counts"]["links_unique"].as_u64().unwrap()
}

#[tokio::test]
async fn a_folder_without_a_brain() {
    let s = Server::start().await;
    let d = folder(&s, "bare");
    assert_eq!(get(&s, "", &d).await, (200, json!({ "here": true, "project": false, "built": false, "on": false })));
    assert_eq!(get(&s, "/overview", &d).await, (200, json!({})));
    let missing = |f: &str| json!({ "error": format!("ENOENT: no such file or directory, open '{}/.brain/{f}'", d.display()) });
    assert_eq!(get(&s, "/graph", &d).await, (400, missing("xyz.f32")));
    assert_eq!(get(&s, "/node?i=3", &d).await, (400, missing("meta.json")));
    assert_eq!(get(&s, "/node?i=abc", &d).await.0, 422);
    let (status, v) = send(&s, Method::POST, "/search", json!({ "cwd": d, "q": "x" })).await;
    assert!(status == 400 && v["error"].as_str().unwrap().contains("build it first"), "{v}");
    assert_eq!(send(&s, Method::POST, "/search", json!({ "cwd": d, "k": "5" })).await.0, 422);

    assert_eq!(send(&s, Method::PUT, "", json!({ "cwd": d, "on": false })).await.0, 200);
    assert_eq!(std::fs::read_to_string(d.join(".purrbot/bot.json")).unwrap(), "{\n  \"brain\": false\n}");
    assert_eq!(send(&s, Method::PUT, "", json!({ "cwd": d, "on": "yes" })).await.1["property"], "on");
    assert_eq!(error(s.ask(Method::PUT, "/api/brain", &[], Some("{nope")).await).await.0, 400);

    let gone = d.join("not-here");
    assert_eq!(
        send(&s, Method::POST, "/build", json!({ "cwd": gone })).await,
        (400, json!({ "error": format!("no such folder: {}", gone.display()) }))
    );
    let r = s.ask(Method::POST, "/api/brain/build?stream=1", &[], Some(&json!({ "cwd": gone }).to_string())).await;
    assert_eq!((r.status().as_u16(), r.headers()["content-type"].to_str().unwrap()), (200, "application/x-ndjson"));
    let line: Value = serde_json::from_str(r.text().await.unwrap().trim()).unwrap();
    assert_eq!(line, json!({ "type": "error", "message": format!("this bot's folder is not on this machine: {}", gone.display()) }));
    assert_eq!(send(&s, Method::POST, "/build", json!({ "cwd": d, "name": 5 })).await.1["property"], "name");
}

#[tokio::test]
async fn a_brain_from_before_keeps_every_field() {
    let s = Server::start().await;
    let d = folder(&s, "old");
    let brain = json!({ "inputs": ["ψ"], "last_build": { "built": "2026-01-01T09:30:00+0700", "points": 12, "total_seconds": 3.5 }, "serve": { "port": 7000 } });
    write(&d, ".brain/brain.json", &brain.to_string());
    write(&d, "ψ/new.md", "# new\n");
    let want = json!({ "here": true, "project": true, "built": true, "on": true, "points": 12, "builtAt": "2026-01-01T09:30:00+0700",
        "seconds": 3.5, "port": 7000, "pending": 1, "newest": "ψ/new.md" });
    assert_eq!(get(&s, "", &d).await, (200, want));
    write(&d, ".brain/meta.json", r##"{"shard":64,"groups":[{"title":"#notes"}]}"##);
    write(&d, ".brain/p/0.json", r#"[[1767312000000,0,null,[[0,"Rollback","How we roll back.",null]]]]"#);
    assert_eq!(
        get(&s, "/node?i=0", &d).await,
        (200, json!({ "i": 0, "title": "Rollback", "text": "How we roll back.", "at": "2026-01-02" }))
    );
    assert_eq!(get(&s, "/node?i=5", &d).await, (200, Value::Null));
}

#[tokio::test]
async fn build_search_and_look_inside() {
    let s = Server::start().await;
    let d = folder(&s, "bakery");
    write(&d, "ψ/memory/deploy.md", "# Rollback\nTo roll back a release, revert the merge commit and deploy again.\n");
    write(&d, "ψ/memory/cat.md", "# แมวของร้าน\nแมวของร้านชื่อมะลิ ชอบนอนบนกล่องกระดาษหลังเคาน์เตอร์\n");
    write(&d, "ψ/inbox/2026-02-03_oven.md", "# Oven\nThe new oven comes on Thursday, the old one goes to Tom.\n");
    let r = s
        .ask(Method::POST, "/api/brain/build?stream=1", &[], Some(&json!({ "cwd": d, "name": "Mali", "title": "Baker" }).to_string()))
        .await;
    let lines: Vec<Value> = r.text().await.unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let text = lines.iter().filter_map(|l| l["line"].as_str()).collect::<Vec<_>>().join("\n");
    for part in ["scan: ψ/memory/cat.md", " markdown files", " chunks from ", "words: ", "layout: ", "links: "] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let done = &lines.last().unwrap()["status"];
    assert_eq!((done["built"].as_bool(), done["on"].as_bool(), done["log"].as_array().map(Vec::len)), (Some(true), Some(true), Some(3)));
    // a newborn: where it comes from is written into its ψ/
    assert!(std::fs::read_to_string(d.join("ψ/memory/origin.md")).unwrap().contains("My title is Baker."));

    let (_, v) = send(&s, Method::POST, "/search", json!({ "cwd": d, "q": "how do I roll back a release", "k": 1 })).await;
    let hit = &v["hits"][0];
    assert_eq!(
        (hit["brain"].as_str(), hit["where"].as_str(), v["hits"].as_array().unwrap().len()),
        (Some("Mali"), Some("ψ/memory/deploy.md#rollback"), 1)
    );
    assert!(v["ms"].is_u64() && (0.25..=1.0).contains(&hit["score"].as_f64().unwrap()));
    let (_, v) = send(&s, Method::POST, "/search", json!({ "cwd": d, "q": "แมวชื่ออะไร" })).await;
    assert_eq!(v["hits"][0]["where"], "ψ/memory/cat.md#แมวของร้าน");
    assert_eq!(send(&s, Method::POST, "/search", json!({ "cwd": d, "q": "xyzzy plugh" })).await.1["hits"], json!([]));

    let (_, g) = get(&s, "/graph", &d).await;
    let n = g["n"].as_u64().unwrap() as usize;
    assert_eq!(done["points"], g["total"]);
    assert!(["points", "ids", "grp"].iter().all(|k| g[k].as_array().unwrap().len() == n) && !g["links"].as_array().unwrap().is_empty());
    assert_eq!(g["links"].as_array().unwrap().len() as u64, done_links(&s, &d).await);
    assert!(g["rooms"].as_array().unwrap().contains(&json!("#inbox")));
    let oven = (0..n).find(|i| g["rooms"][g["grp"][i].as_u64().unwrap() as usize] == "#inbox").unwrap();
    let (_, node) = get(&s, &format!("/node?i={oven}"), &d).await;
    assert_eq!((node["title"].as_str(), node["at"].as_str(), node["room"].as_str()), (Some("Oven"), Some("2026-02-03"), Some("#inbox")));

    let (_, o) = get(&s, "/overview", &d).await;
    assert_eq!(
        (&o["counts"]["points"], &o["firstDay"], &o["pending"], &o["inputs"]),
        (&g["total"], &json!("2026-02-03"), &json!(0), &json!(["ψ", "."]))
    );
    assert_eq!(send(&s, Method::POST, "/build/stop", json!({ "cwd": d })).await, (200, json!({ "stopped": false })));
}

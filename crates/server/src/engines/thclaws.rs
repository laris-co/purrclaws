//! thClaws in this server: made from Settings and the GLM key, put in the list. The engine itself is `crates/thclaws-sdk`.
//! It runs inside this program, so it calls Z.ai itself, with the key; its own screen in a terminal is another program and
//! asks this server (`http::model`).

use std::sync::Arc;

use thclaws_sdk::ThClaws;

use crate::App;
use crate::http::model;

pub fn install(app: &Arc<App>) {
    let file = app.settings.glm_key_file.clone();
    // the file is read at every turn, so a new key counts without a restart
    let (key, at) = (Arc::downgrade(app), Arc::downgrade(app));
    let mut engine = ThClaws::new(move || Some(key.upgrade()?.glm_key()?.expose().to_string()))
        .screen_asks(move || at.upgrade().map(|a| model::thclaws_base(&a)).unwrap_or_default())
        .key_hint(super::key_hint(&app.settings))
        // which folders have sessions of thClaws: with it a session is found again by its id after a restart
        .folders_file(app.settings.open("thclaws-folders"))
        // and what still runs of a server that was killed ends now. Both are written by the SDK, on threads without the
        // den, so they stand in the open folder: what they say is checked when it is read
        .commands_file(app.settings.open("thclaws-commands"));
    if !app.settings.key_on_stdin() {
        engine = engine.key_file(file).key_folder(app.settings.keys_dir());
    }
    if let Some(model) = std::env::var("PURRCLAWS_GLM_MODEL").ok().map(|m| m.trim().to_string()).filter(|m| !m.is_empty()) {
        engine = engine.default_model(model);
    }
    if let Some(at) = &app.settings.zai_base_url {
        engine = engine.base_url(at.clone());
    }
    adopt_old(app, &engine);
    app.engines.add(Arc::new(engine));
}

/// The Bun server ran the `thclaws` program, which names its sessions itself; a small file per chat said which one is
/// whose. Those chats go on here: each session gets a copy under the chat's own id, once.
fn adopt_old(app: &App, engine: &ThClaws) {
    #[derive(serde::Deserialize)]
    struct Whose {
        id: String,
        cwd: std::path::PathBuf,
        thclaws: String,
    }
    for f in std::fs::read_dir(app.settings.open("plugin-data/thclaws/sessions")).into_iter().flatten().flatten() {
        let Some(w) = std::fs::read(f.path()).ok().and_then(|b| serde_json::from_slice::<Whose>(&b).ok()) else { continue };
        if let Err(e) = engine.adopt(&w.cwd, &w.thclaws, &w.id) {
            eprintln!("the chat {} of the old server cannot go on: {e}", w.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::{pick, views};

    #[tokio::test]
    async fn a_chat_of_the_bun_server_goes_on() {
        let (app, dir) = App::for_test();
        let (id, cwd) = ("f37c5164-6ea4-4078-a06f-3ce7019a103c", dir.path().join("siam"));
        let old = cwd.join(".thclaws/state/sessions");
        let whose = app.settings.open("plugin-data/thclaws/sessions");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&whose).unwrap();
        // as both wrote them
        let talk = r#"{"type":"header","id":"sess-18f60f4a48b19b1a","model":"zai/glm-5.4","cwd":"/x","created_at":1798641912,"closed_gate":1}
{"type":"user","content":[{"type":"text","text":"Remember the number 47"}],"timestamp":1798641914}
"#;
        std::fs::write(old.join("sess-18f60f4a48b19b1a.jsonl"), talk).unwrap();
        let row =
            |id: &str, theirs: &str| serde_json::json!({ "id": id, "cwd": cwd, "thclaws": theirs, "mode": "default", "at": 1 }).to_string();
        std::fs::write(whose.join(format!("{id}.json")), row(id, "sess-18f60f4a48b19b1a")).unwrap();
        std::fs::write(whose.join("bad.json"), row("../../x", "sess-18f60f4a48b19b1a")).unwrap();
        std::fs::write(whose.join("gone.json"), row("0a2c7690-6ea4-4078-a06f-3ce7019a103c", "../sess-1")).unwrap();
        // what a start that was killed in the middle of the copy leaves
        std::fs::write(old.join(format!("{id}.part")), "half a li").unwrap();
        install(&app);
        let thclaws = app.engines.get("thclaws").unwrap();
        assert_eq!(thclaws.history(id).await.unwrap().len(), 1);
        assert_eq!(std::fs::read_dir(&old).unwrap().count(), 2, "one copy, and the old one stays");
        // the next start leaves what was said since alone
        let new = old.join(format!("{id}.jsonl"));
        std::fs::write(&new, talk.replace("47", "48")).unwrap();
        install(&app);
        assert!(std::fs::read_to_string(&new).unwrap().contains("48"));
    }

    #[tokio::test]
    async fn it_is_ready_when_there_is_a_key() {
        let (app, dir) = App::for_test();
        install(&app);
        let v = views(&app).await;
        assert_eq!((v[0].id.as_str(), v[0].ready, v[0].default), ("thclaws", false, Some(true)));
        assert!(v[0].status.as_ref().is_some_and(|s| s.contains("glm_key")), "{v:?}");
        assert!(pick(&app, "thclaws").await.is_err());

        std::fs::write(dir.path().join("glm_key"), "made-up-key-123456\n").unwrap();
        let v = views(&app).await;
        assert!(v[0].ready && v[0].status.as_ref().is_some_and(|s| s.starts_with("thClaws ")), "{v:?}");
        assert!(!format!("{v:?}").contains("made-up"));
        assert!(pick(&app, "thclaws").await.is_ok());
    }
}

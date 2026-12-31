//! A session's name, and the team's bot it is filed under. Both are lines at the end of its transcript, the last one
//! counts (`{"type":"title","title":…}`, `{"type":"tag","tag":…}`). A session only its engine keeps (started
//! in a terminal) has no transcript of ours: `session-names.json` holds them then, the engine's own file is not touched.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::index;
use crate::App;
use crate::core::debug::now_ms;
use crate::core::files;
use crate::http::Fail;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Name {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

pub(super) fn all(app: &App) -> BTreeMap<String, Name> {
    files::read_json(&app.settings.data("session-names.json"))
}

static WRITING: Mutex<()> = Mutex::new(());

/// Add whole lines to a transcript. One that ends in half a line (a crash while it was written) gets its end first.
pub(super) fn add_lines(file: &Path, lines: &[Value]) -> std::io::Result<()> {
    let mut f = OpenOptions::new().read(true).append(true).open(file)?;
    let mut last = *b"\n";
    if f.seek(SeekFrom::End(0))? > 0 {
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut last)?;
    }
    let mut out = if last == *b"\n" { String::new() } else { "\n".into() };
    for l in lines {
        out.push_str(&format!("{l}\n"));
    }
    f.write_all(out.as_bytes())
}
pub(super) fn title_line(title: &str) -> Value {
    json!({ "type": "title", "title": title, "at": now_ms() })
}
fn tag_line(tag: &str) -> Value {
    json!({ "type": "tag", "tag": tag, "at": now_ms() })
}

/// File a talk that its engine has only just begun, for a terminal: the list does not have it yet, so `set_tag` would
/// say there is no such session.
pub fn file_new(app: &App, id: &str, tag: &str) -> std::io::Result<()> {
    let _one = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let mut a = all(app);
    a.entry(id.into()).or_default().tag = Some(tag.into());
    files::write_private_json(&app.settings.data("session-names.json"), &a)?;
    index::renamed(app);
    Ok(())
}

/// Give a session a title, or a tag, or both. It has to exist.
pub async fn give(app: &Arc<App>, id: &str, name: Name) -> Result<(), Fail> {
    if index::get(app, id).await.is_none() {
        return Err(Fail::not_found("no such session"));
    }
    let (at, sid) = (app.clone(), id.to_string());
    let done = tokio::task::spawn_blocking(move || {
        let _one = WRITING.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(t) = index::transcript_of(&at, &sid) {
            let lines: Vec<Value> = name.title.iter().map(|t| title_line(t)).chain(name.tag.iter().map(|t| tag_line(t))).collect();
            return add_lines(&t.file, &lines);
        }
        let mut a = all(&at);
        let n = a.entry(sid).or_default();
        n.title = name.title.or(n.title.take());
        n.tag = name.tag.or(n.tag.take());
        files::write_private_json(&at.settings.data("session-names.json"), &a)?;
        index::renamed(&at);
        Ok(())
    });
    done.await.map_err(|e| Fail::new(500, e.to_string()))??;
    index::touch(app, vec![id.into()]).await;
    Ok(())
}

pub async fn set_title(app: &Arc<App>, id: &str, title: &str) -> Result<(), Fail> {
    give(app, id, Name { title: Some(title.into()), tag: None }).await
}
/// A terminal or a pane is about to be opened on this session. omp then gives it a title of its own, which would stand in
/// the History where the person's first words stood: the name it has now is written down as ours. Only omp names a
/// session by itself; a name given to a thClaws session is a person's, and keeps counting.
pub async fn keep_title(app: &Arc<App>, id: &str) {
    let Some(r) = index::get(app, id).await else { return };
    let ours = index::transcript_of(app, id).is_some_and(|t| t.title.is_some()) || all(app).get(id).is_some_and(|n| n.title.is_some());
    if r.engine != "omp" || ours || r.first_prompt.is_empty() {
        return;
    }
    if let Err(e) = set_title(app, id, r.title()).await {
        app.log.add("session.title.not-kept", Some(id), json!(e.message));
    }
}
/// File a session under a team's bot (`workspaces::store::session_tag`).
pub async fn set_tag(app: &Arc<App>, id: &str, tag: &str) -> Result<(), Fail> {
    give(app, id, Name { title: None, tag: Some(tag.into()) }).await
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[tokio::test]
    async fn a_name_is_a_line_of_the_transcript() {
        let (app, _d) = App::for_test();
        let f = transcript(&app, &id(1), "/x", "thclaws", &[user("u", "hello")]);
        // the server died while it wrote this
        OpenOptions::new().append(true).open(&f).unwrap().write_all(b"{\"type\":\"assi").unwrap();
        set_title(&app, &id(1), "One").await.unwrap();
        set_tag(&app, &id(1), "purrbot:a:b").await.unwrap();
        set_title(&app, &id(1), "Two").await.unwrap();
        let r = index::get(&app, &id(1)).await.unwrap();
        assert_eq!((r.title(), r.summary.as_str(), r.tag.as_deref()), ("Two", "Two", Some("purrbot:a:b")));
        assert_eq!(r.first_prompt, "hello");
        assert!(!app.settings.data.join("session-names.json").exists());
        assert_eq!(set_title(&app, &id(5), "x").await.unwrap_err().message, "no such session");
    }

    #[tokio::test]
    async fn a_session_of_the_engine_alone_takes_a_name_too() {
        let (app, d) = App::for_test();
        let e = app.engines.get("fake").unwrap();
        let turn = purr_engine::Turn { cwd: d.path().into(), prompt: "hi".into(), resume: Some(id(7)), ..Default::default() };
        futures::StreamExt::count(e.run(turn, Arc::new(purr_engine::DenyAll), Default::default())).await;
        set_title(&app, &id(7), "Named").await.unwrap();
        set_tag(&app, &id(7), "purrbot:a:b").await.unwrap();
        let r = index::get(&app, &id(7)).await.unwrap();
        assert_eq!((r.title(), r.tag.as_deref()), ("Named", Some("purrbot:a:b")));
    }
}

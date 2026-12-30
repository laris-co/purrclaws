//! A copy of a session under a new id, so both can go on from here. The engine copies what it keeps itself (it has to know
//! the new id, or the copy could be read but not continued), then our transcript is copied beside it.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use purr_engine::{EngineError, Kept};
use serde_json::{Value, json};

use super::index::{self, Row};
use super::{cut, names};
use crate::App;
use crate::core::debug::now_ms;
use crate::http::Fail;

/// The copy's id. `title`: what it is called; else the original's title with `(fork)` behind it.
pub async fn copy(app: &Arc<App>, of: &Row, title: Option<&str>) -> Result<String, Fail> {
    let Some(e) = app.engines.get(&of.engine) else {
        return Err(Fail::conflict(format!(
            "a {0} session, and there is no engine \"{0}\" here to copy it. It can still be read.",
            of.engine
        )));
    };
    let new = e.fork(&of.session_id).await.map_err(|x| match x {
        EngineError::Unsupported(_) => Fail::conflict(format!("a {0} session: {0} cannot copy a session. Keep chatting here.", e.label())),
        EngineError::NoSession(_) => {
            Fail::conflict(format!("{} no longer has this session, so it cannot be copied. It can still be read.", e.label()))
        }
        EngineError::Failed(why) => Fail::new(500, why),
    })?;
    // it becomes a file's name
    if !purr_engine::is_session_id(&new) {
        return Err(Fail::new(500, format!("{} gave its copy an id that is none", e.label())));
    }
    let title = match title.map(|t| cut(t, 120).trim()).filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None => format!("{} (fork)", cut(of.title(), 100).trim()),
    };
    let (at, row, id) = (app.clone(), of.clone(), new.clone());
    let done = tokio::task::spawn_blocking(move || match index::transcript_of(&at, &row.session_id) {
        Some(t) => copy_file(&t.file, &id, &title).map(|_| None),
        None => {
            let now = now_ms();
            let k = Kept { id, cwd: row.cwd.into(), title: None, first_prompt: row.first_prompt, created_at: now, modified_at: now };
            index::add_kept(&at, &row.engine, k);
            Ok(Some(names::Name { title: Some(title), tag: row.tag }))
        }
    });
    let done = done.await.map_err(|e| Fail::new(500, e.to_string()))??;
    if let Some(name) = done {
        names::give(app, &new, name).await?;
    }
    index::touch(app, vec![new.clone()]).await;
    Ok(new)
}

// whole lines only: the original may be written right now. The file has its name when all of it is there
fn copy_file(from: &Path, id: &str, title: &str) -> std::io::Result<PathBuf> {
    let to = from.with_file_name(format!("{id}.jsonl"));
    let tmp = from.with_file_name(format!(".{id}.tmp"));
    let mut o = File::options();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let write = || {
        let mut r = BufReader::with_capacity(256 * 1024, File::open(from)?);
        let mut w = BufWriter::with_capacity(256 * 1024, o.open(&tmp)?);
        let mut line = Vec::new();
        r.read_until(b'\n', &mut line)?;
        let mut head: Value = serde_json::from_slice(&line)?;
        head["session"] = json!(id);
        writeln!(w, "{head}")?;
        loop {
            line.clear();
            if r.read_until(b'\n', &mut line)? == 0 || line.last() != Some(&b'\n') {
                break;
            }
            w.write_all(&line)?;
        }
        writeln!(w, "{}", names::title_line(title))?;
        w.flush()?;
        std::fs::rename(&tmp, &to)
    };
    let done = write();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done.map(|()| to)
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use crate::sessions::history;

    async fn talk(app: &Arc<App>, session: &str, cwd: &Path) {
        let turn = purr_engine::Turn { cwd: cwd.into(), prompt: "hi".into(), resume: Some(session.into()), ..Default::default() };
        futures::StreamExt::count(app.engines.get("fake").unwrap().run(turn, Arc::new(purr_engine::DenyAll), Default::default())).await;
    }

    #[tokio::test]
    async fn a_copy_has_the_same_words_and_a_life_of_its_own() {
        let (app, d) = App::for_test();
        talk(&app, &id(1), d.path()).await;
        let f = transcript(&app, &id(1), &d.path().to_string_lossy(), "fake", &[user("u", "hello"), assistant("a", "hi")]);
        names::set_tag(&app, &id(1), "purrbot:a:b").await.unwrap();
        // half a line: somebody writes it now
        std::fs::File::options().append(true).open(&f).unwrap().write_all(b"{\"type\":\"us").unwrap();
        let of = index::get(&app, &id(1)).await.unwrap();
        let new = copy(&app, &of, None).await.unwrap();
        let r = index::get(&app, &new).await.unwrap();
        assert_eq!((r.title(), r.tag.as_deref(), r.first_prompt.as_str()), ("hello (fork)", Some("purrbot:a:b"), "hello"));
        let words = |a: history::Answer| a.body.unwrap().json().as_array().unwrap().len();
        assert_eq!(words(history::of(&app, &new, None).await.unwrap()), 2);
        assert!(app.engines.get("fake").unwrap().history(&new).await.is_some(), "the engine can go on with it");
        let named = copy(&app, &of, Some("  A copy ")).await.unwrap();
        assert_eq!(index::get(&app, &named).await.unwrap().title(), "A copy");
    }

    #[tokio::test]
    async fn a_talk_from_a_terminal_and_refusals() {
        let (app, d) = App::for_test();
        talk(&app, &id(7), d.path()).await;
        let of = index::get(&app, &id(7)).await.unwrap();
        let new = copy(&app, &of, Some("B")).await.unwrap();
        assert_eq!(index::get(&app, &new).await.unwrap().title(), "B");
        transcript(&app, &id(2), "/x", "fake", &[]);
        let gone = index::get(&app, &id(2)).await.unwrap();
        assert_eq!(copy(&app, &gone, None).await.unwrap_err().status.as_u16(), 409);
        transcript(&app, &id(3), "/x", "other", &[]);
        let other = index::get(&app, &id(3)).await.unwrap();
        assert!(copy(&app, &other, None).await.unwrap_err().message.contains("no engine \"other\""));
    }
}

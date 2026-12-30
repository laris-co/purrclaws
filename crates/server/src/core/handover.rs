//! Hands a program in a herdr pane its environment, the model key in it, without writing it down anywhere.
//!
//! A pane's program is started by a line typed into the pane's shell: what stands in that line is on the screen, in the
//! shell's history and in the process list. So the line names a named pipe that only this user can open, and the server
//! writes the variables into it for the first reader, once. Nothing touches the disk, herdr never sees a value, and the
//! next start gets the key as it is then. What stays true, as for a terminal: the program has the key in its environment,
//! so whoever sits at that pane, and what the program runs, can read it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use nix::sys::stat::Mode;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::unix::pipe;

use super::env::TurnEnv;
use crate::App;

/// How long the pane's shell may take to come and read (it may load a lot when it starts).
const WAIT: Duration = Duration::from_secs(120);
const LOOK: Duration = Duration::from_millis(30);

fn folder(app: &App) -> PathBuf {
    app.settings.data("handover")
}

/// One word for a shell, whatever is in it.
pub fn quoted(s: &str) -> String {
    let plain = !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./:=,@+".contains(&b));
    if plain { s.into() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

/// The line to type: this program, with these variables. Every shell a person may have understands it.
///
/// `sh` asks for the variables and becomes the program (`exec`), so herdr sees the program itself in the pane.
pub fn line(
    app: &App,
    argv: &[String],
    env: &TurnEnv,
    more: &BTreeMap<String, String>,
    key: Option<(&str, &str)>,
) -> std::io::Result<String> {
    let name = |k: &str| !k.is_empty() && !k.as_bytes()[0].is_ascii_digit() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let mut script: String = env.unset.iter().filter(|k| name(k)).map(|k| format!("unset {k}\n")).collect();
    let all = env.vars.iter().chain(more).map(|(k, v)| (k.as_str(), v.as_str())).chain(key);
    script.extend(all.filter(|(k, _)| name(k)).map(|(k, v)| format!("export {k}={}\n", quoted(v))));
    let words = argv.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ");
    if script.is_empty() {
        return Ok(words);
    }
    let pipe = offer(app, script)?;
    // not `. pipe`: the sh of macOS reads nothing from a pipe that way
    Ok(format!("sh -c 'eval \"$(cat \"$0\")\"; exec \"$@\"' {} {words}", quoted(&pipe.to_string_lossy())))
}

/// A pipe that gives `text` to the first who reads it, and is gone then, or after two minutes.
fn offer(app: &App, text: String) -> std::io::Result<PathBuf> {
    let dir = folder(app);
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let path = dir.join(uuid::Uuid::new_v4().simple().to_string());
    nix::unistd::mkfifo(&path, Mode::S_IRUSR | Mode::S_IWUSR)?;
    let at = path.clone();
    tokio::spawn(async move {
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            // it can be opened for writing only when somebody reads
            match pipe::OpenOptions::new().open_sender(&at) {
                Ok(mut to) => {
                    // the name goes first: whoever comes second finds nothing
                    let _ = std::fs::remove_file(&at);
                    let _ = tokio::time::timeout(Duration::from_secs(10), to.write_all(text.as_bytes())).await;
                    return;
                }
                Err(e) if e.raw_os_error() == Some(nix::errno::Errno::ENXIO as i32) => tokio::time::sleep(LOOK).await,
                Err(_) => break,
            }
        }
        let _ = std::fs::remove_file(&at);
    });
    Ok(path)
}

/// Pipes a server left behind that was stopped in between: a shell that waits at one goes on (without the variables, and
/// its program says what it lacks).
pub fn sweep(app: &App) {
    let old = |p: &Path| {
        std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > WAIT))
    };
    let Ok(all) = std::fs::read_dir(folder(app)) else { return };
    let mut n = 0;
    for p in all.flatten().map(|e| e.path()).filter(|p| old(p)) {
        drop(pipe::OpenOptions::new().open_sender(&p));
        n += usize::from(std::fs::remove_file(&p).is_ok());
    }
    if n > 0 {
        app.log.add("handover.swept", None, json!({ "pipes": n }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(app: &App) -> usize {
        std::fs::read_dir(folder(app)).unwrap().count()
    }

    #[tokio::test]
    async fn the_program_gets_it_and_nothing_else_does() {
        let (app, _d) = App::for_test();
        let env = TurnEnv {
            vars: [("GREETING".into(), "it's $HOME `id`\nand \"more\"".into()), ("BAD NAME".into(), "x".into())].into(),
            unset: vec!["GONE".into(), "x; id".into()],
            ..Default::default()
        };
        let argv: Vec<String> =
            ["sh", "-c", "printf '%s|%s|%s|%s' \"$GREETING\" \"$ZAI_API_KEY\" \"${GONE-none}\" \"$1\"", "x", "an 'argument' $x"]
                .map(String::from)
                .into();
        let l = line(&app, &argv, &env, &BTreeMap::new(), Some(("ZAI_API_KEY", "made-up-key"))).unwrap();
        assert!(!l.contains("made-up-key") && !l.contains("more"), "{l}");
        let out = tokio::process::Command::new("sh").args(["-c", &l]).env("GONE", "here").output().await.unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "it's $HOME `id`\nand \"more\"|made-up-key|none|an 'argument' $x");
        assert_eq!(left(&app), 0, "it is read once");

        // nothing to hand over: the plain command
        let argv = ["omp".to_string(), "--resume".into(), "a b".into()];
        assert_eq!(line(&app, &argv, &TurnEnv::default(), &BTreeMap::new(), None).unwrap(), "omp --resume 'a b'");
    }

    #[tokio::test]
    async fn only_this_user_and_not_for_ever() {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let (app, _d) = App::for_test();
        let p = offer(&app, "x".into()).unwrap();
        let m = std::fs::metadata(&p).unwrap();
        assert!(m.file_type().is_fifo() && m.permissions().mode() & 0o777 == 0o600);
        sweep(&app);
        assert_eq!(left(&app), 1, "somebody may still come for it");
        // one of a server that is gone: who waits at it is let go
        let old = folder(&app).join("old");
        nix::unistd::mkfifo(&old, Mode::S_IRUSR | Mode::S_IWUSR).unwrap();
        let reader = tokio::process::Command::new("cat").arg(&old).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let long_ago = SystemTime::now() - Duration::from_secs(600);
        let set = std::process::Command::new("touch").args(["-t", "202601010000"]).arg(&old).status().unwrap();
        assert!(set.success() && std::fs::metadata(&old).unwrap().modified().unwrap() < long_ago);
        sweep(&app);
        assert!(!old.exists());
        let out = tokio::time::timeout(Duration::from_secs(5), reader.wait_with_output()).await.unwrap().unwrap();
        assert!(out.stdout.is_empty());
    }

    #[test]
    fn words_for_a_shell() {
        assert_eq!(quoted("zai/glm-5.4"), "zai/glm-5.4");
        assert_eq!(quoted("it's"), r"'it'\''s'");
        assert_eq!((quoted(""), quoted("~/x")), ("''".into(), "'~/x'".into()));
    }
}

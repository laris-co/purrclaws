//! One or more turns on omp, in a terminal, with a real question before every tool that does something.
//!
//! ```bash
//! GLM_KEY_FILE=~/.config/purrclaws/glm.key cargo run -p omp-sdk --example chat -- ~/project "Make a file hello.txt" "What is in it?"
//! ```
//!
//! `ANSWERS=yn` answers the questions by itself (yes, then no, then no …); `RESUME=<id>`, `MODEL=zai/glm-5.4:low`,
//! `MODE=plan`, `FENCE=<folder>`, `SECRET_CHECK=1` (count the key in everything that was said).

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use async_trait::async_trait;
use futures::StreamExt;
use purr_engine::*;

struct Terminal(Mutex<std::vec::IntoIter<char>>, bool);

#[async_trait]
impl Approver for Terminal {
    async fn ask(&self, call: Ask) -> Answer {
        print!("\x1b[33m? {} wants to {:?}\x1b[0m {}  [y/n] ", call.tool, call.kind, short(&call.input));
        let _ = std::io::stdout().flush();
        let yes = if self.1 {
            let a = self.0.lock().unwrap_or_else(|p| p.into_inner()).next().unwrap_or('n');
            println!("{a}");
            a == 'y'
        } else {
            tokio::task::spawn_blocking(|| std::io::stdin().lock().lines().next())
                .await
                .ok()
                .flatten()
                .is_some_and(|l| l.is_ok_and(|l| l == "y"))
        };
        if yes { Answer::Allow } else { Answer::Deny("the person said no".into()) }
    }
}

fn short(v: &serde_json::Value) -> String {
    v.to_string().chars().take(160).collect()
}

#[tokio::main]
async fn main() {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let mut args = std::env::args().skip(1);
    let cwd = args.next().map(PathBuf::from).and_then(|p| p.canonicalize().ok()).expect("chat <folder> <prompt> [<prompt> …]");
    let key_file = var("GLM_KEY_FILE").unwrap_or_else(|| "/run/secrets/glm_key".into());
    let key = std::fs::read_to_string(&key_file).unwrap_or_default().trim().to_string();
    let home = PathBuf::from(var("HOME").expect("HOME"));
    let omp =
        omp_sdk::Omp::new(home.join(".config/purrbot/omp"), move || std::fs::read_to_string(&key_file).ok()).key_hint("set GLM_KEY_FILE");
    println!("\x1b[2m{}\x1b[0m", omp.status().await.text);

    let answers = var("ANSWERS");
    let approver =
        Arc::new(Terminal(Mutex::new(answers.clone().unwrap_or_default().chars().collect::<Vec<_>>().into_iter()), answers.is_some()));
    let (mut session, mut found) = (var("RESUME"), 0);
    for prompt in args {
        println!("\n\x1b[1m> {prompt}\x1b[0m");
        let (start, mut first) = (Instant::now(), None);
        let turn = Turn {
            cwd: cwd.clone(),
            prompt,
            resume: session.clone(),
            model: var("MODEL"),
            mode: Mode::of(&var("MODE").unwrap_or_default()),
            fence: var("FENCE").map(|f| Fence { root: f.into() }),
            ..Default::default()
        };
        let mut events = omp.run(turn, approver.clone(), CancellationToken::new());
        let mut thinks = false;
        while let Some(e) = events.next().await {
            if key.len() >= 8 {
                found += format!("{e:?}").matches(&key).count();
            }
            if matches!(e, Event::Text(_) | Event::Thinking(_) | Event::ToolStart { .. }) {
                first.get_or_insert(start.elapsed());
            }
            if thinks != matches!(e, Event::Thinking(_)) {
                thinks = !thinks;
                print!("{}", if thinks { "\x1b[2m(thinks) " } else { "\x1b[0m\n" });
            }
            match e {
                Event::Session { id, model, version } => {
                    println!("\x1b[2m{version} · {} · {id}\x1b[0m", model.unwrap_or_default());
                    session = Some(id);
                }
                Event::Text(t) => print!("{t}"),
                Event::Thinking(t) => print!("{t}"),
                Event::ToolStart { name, input, .. } => println!("\x1b[36m● {name}\x1b[0m {}", short(&input)),
                Event::ToolEnd { ok, output, .. } => {
                    let c = if ok { "32m✓" } else { "31m✗" };
                    println!("\x1b[{c}\x1b[0m {}", output.trim_end().lines().take(12).collect::<Vec<_>>().join("\n  "));
                }
                Event::Note(n) => println!("\x1b[2m({n})\x1b[0m"),
                Event::Done(o) => {
                    let ms = first.map_or("-".into(), |f| format!("{:.2} s", f.as_secs_f64()));
                    println!(
                        "\n\x1b[2m{:?} · first sign after {ms} · {:.2} s in all · {} model calls · {} in, {} cached, {} out{}\x1b[0m",
                        o.stop,
                        start.elapsed().as_secs_f64(),
                        o.steps,
                        o.usage.input,
                        o.usage.cache_read,
                        o.usage.output,
                        o.error.map(|e| format!(" · {e}")).unwrap_or_default()
                    );
                }
            }
            let _ = std::io::stdout().flush();
        }
    }
    if var("SECRET_CHECK").is_some() {
        println!("\nthe key, in everything the engine said: {found} times");
    }
    omp.close().await;
}

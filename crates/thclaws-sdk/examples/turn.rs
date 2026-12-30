//! One turn in a terminal, with a question before every tool that changes, runs or fetches something.
//!
//! ```bash
//! GLM_KEY_FILE=/run/secrets/glm_key cargo run -p thclaws-sdk --example turn -- <folder> "<prompt>" [--resume <id>] [--yes Write,Edit | --no]
//! ```
//!
//! Without `--yes` and `--no` it asks you. `--fence` runs it as for a person who is not an admin: nothing outside the folder,
//! no shell, no network. `--script` runs the prompt on the scripted model, without a key.

use std::io::Write;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use purr_engine::{Answer, Approver, Ask, CancellationToken, Engine, Event, Fence, Turn};
use thclaws_sdk::ThClaws;

struct Person {
    /// the tools that get a yes without a question; `None`: ask at the terminal
    yes: Option<Vec<String>>,
    one_at_a_time: Mutex<()>,
}

#[async_trait]
impl Approver for Person {
    async fn ask(&self, call: Ask) -> Answer {
        // its to-do list is its own business
        if !call.kind.needs_a_person() {
            return Answer::Allow;
        }
        let yes = match &self.yes {
            Some(names) => names.contains(&call.tool),
            None => {
                let _only = self.one_at_a_time.lock();
                print!("\x1b[33m?\x1b[0m {} {} [y/N] ", call.tool, call.input);
                let _ = std::io::stdout().flush();
                let mut line = String::new();
                std::io::stdin().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
            }
        };
        println!("\x1b[33m?\x1b[0m may it run {}? {}", call.tool, if yes { "\x1b[32mAllow\x1b[0m" } else { "\x1b[31mDeny\x1b[0m" });
        if yes { Answer::Allow } else { Answer::Deny("the person at the terminal said no".into()) }
    }
}

fn short(s: &str) -> String {
    let one = s.trim().replace('\n', " ⏎ ");
    if one.chars().count() > 150 { one.chars().take(150).collect::<String>() + "…" } else { one }
}

async fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let usage = "turn <folder> \"<prompt>\" [--resume <id>] [--yes Write,Edit | --no] [--fence] [--script]";
    let (cwd, prompt) = (args.next().ok_or(usage)?, args.next().ok_or(usage)?);
    let (mut resume, mut yes, mut fence, mut script) = (None, None, None, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--resume" => resume = Some(args.next().ok_or(usage)?),
            "--yes" => yes = Some(args.next().ok_or(usage)?.split(',').map(str::to_string).collect()),
            "--no" => yes = Some(vec![]),
            "--fence" => fence = Some(Fence { root: cwd.clone().into() }),
            "--script" => script = true,
            _ => return Err(usage.into()),
        }
    }
    let file = std::env::var("GLM_KEY_FILE").unwrap_or_else(|_| "/run/secrets/glm_key".into());
    let mut thclaws = ThClaws::new({
        let file = file.clone();
        move || std::fs::read_to_string(&file).ok()
    })
    .key_file(&file)
    .key_hint(format!("put a Z.ai key in {file}, or name another file in GLM_KEY_FILE"));
    if script {
        thclaws = thclaws.provider(|| Arc::new(thclaws_sdk::script::Script::default()));
    }
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        stop.cancel();
    });
    let turn = Turn { cwd: cwd.into(), prompt, resume, fence, ..Default::default() };
    let mut events = thclaws.run(turn, Arc::new(Person { yes, one_at_a_time: Mutex::default() }), cancel);
    let mut writing = false;
    while let Some(e) = events.next().await {
        if writing && !matches!(e, Event::Text(_)) {
            println!();
            writing = false;
        }
        match e {
            Event::Session { id, model, version } => println!("\x1b[1m{version}\x1b[0m · {} · session {id}", model.unwrap_or_default()),
            Event::Text(t) => {
                print!("{t}");
                let _ = std::io::stdout().flush();
                writing = true;
            }
            Event::Thinking(_) => {}
            Event::ToolStart { name, input, .. } => println!("\x1b[36m▸ {name}\x1b[0m {}", short(&input.to_string())),
            Event::ToolEnd { ok, output, .. } => {
                println!("  {} {}", if ok { "\x1b[32m✓\x1b[0m" } else { "\x1b[31m✗\x1b[0m" }, short(&output))
            }
            Event::Note(n) => println!("\x1b[90m{n}\x1b[0m"),
            Event::Done(o) => println!(
                "\x1b[90m{:?} · {} calls of the model · {} + {} cached tokens in, {} out · {:.1} s waiting{}\x1b[0m",
                o.stop,
                o.steps,
                o.usage.input,
                o.usage.cache_read,
                o.usage.output,
                o.api_ms.unwrap_or(0) as f32 / 1000.0,
                o.error.map(|e| format!(" · {e}")).unwrap_or_default()
            ),
        }
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    // before anything else: thClaws starts this program again as its sandbox helper
    thclaws_sdk::maybe_handle_confine_subcommand();
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime");
    match rt.block_on(run()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::from(2)
        }
    }
}

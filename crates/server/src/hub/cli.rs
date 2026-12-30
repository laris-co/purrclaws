//! `purrbot send`, `tree`, `sync`, `reply` and `report` for a command inside a chat (`purrclaws hub …`; docker/purrbot.sh
//! calls it when the caller holds a pass). The same words and the same output as the command line in `bin/`.
//!
//! That one runs on bun, and bun does not start where thClaws runs its commands: it looks into `/proc` for the size of its
//! stack, and the sandbox shows no command `/proc`. A pass opens nothing but these five anyway.

use std::io::Write;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use super::cut;

const USAGE: &str = "usage: purrbot send <bot> \"<text>\" --ws <team> [--to main|all|<session>] [--no-reply]
       purrbot tree <bot> --ws <team>
       purrbot sync <bot> --ws <team> [--ask \"<question>\"] [--minutes <n>] [--no-wait]
       purrbot reply <session> \"<text>\"
       purrbot report <sync> <session> \"<text>\"
       --json prints the server's answer";
const WITH_VALUE: &[&str] = &["ws", "to", "ask", "minutes"];
const WITHOUT: &[&str] = &["no-reply", "no-wait", "json"];
/// How often a running sync is asked for its reports.
const LOOK: Duration = Duration::from_secs(2);

/// Why it ends with an exit code other than 0.
#[derive(Debug, PartialEq, Eq)]
pub enum No {
    /// 2: not how it is called
    Usage(String),
    /// 1: the server said no, or is not there
    Error(String),
}

struct Args {
    words: Vec<String>,
    flags: Vec<(String, String)>,
}
impl Args {
    fn read(all: Vec<String>) -> Result<Self, No> {
        let (mut words, mut flags) = (Vec::new(), Vec::new());
        let mut all = all.into_iter();
        while let Some(a) = all.next() {
            let Some(f) = a.strip_prefix("--").filter(|f| !f.is_empty()) else {
                words.push(a);
                continue;
            };
            let (name, value) = f.split_once('=').map_or((f, None), |(n, v)| (n, Some(v.to_string())));
            let value = match value {
                Some(v) => v,
                None if WITHOUT.contains(&name) => String::new(),
                None if WITH_VALUE.contains(&name) => all.next().ok_or_else(|| No::Usage(format!("--{name} needs a value")))?,
                None => return Err(No::Usage(format!("there is no --{name} here"))),
            };
            flags.push((name.to_string(), value));
        }
        Ok(Self { words, flags })
    }
    fn flag(&self, name: &str) -> Option<&str> {
        self.flags.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
    fn has(&self, name: &str) -> bool {
        self.flag(name).is_some()
    }
    fn word(&self, n: usize, what: &str) -> Result<&str, No> {
        self.words.get(n).map(String::as_str).filter(|w| !w.is_empty()).ok_or_else(|| No::Usage(format!("{} needs {what}", self.words[0])))
    }
    /// What is left from there on, as one text.
    fn text(&self, from: usize, what: &str) -> Result<String, No> {
        self.word(from, what)?;
        Ok(self.words[from..].join(" "))
    }
    fn team(&self) -> Result<&str, No> {
        self.flag("ws").filter(|w| !w.is_empty()).ok_or_else(|| No::Usage("add --ws <team>".into()))
    }
}

pub struct Server {
    http: reqwest::Client,
    url: String,
    pass: String,
}
impl Server {
    pub fn new(url: &str, pass: &str) -> Self {
        Self { http: reqwest::Client::new(), url: url.trim_end_matches('/').into(), pass: pass.into() }
    }
    async fn ask(&self, m: Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value, No> {
        let mut r = self.http.request(m, format!("{}{path}", self.url)).bearer_auth(&self.pass).query(query);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.map_err(|_| No::Error(format!("no purrbot server answers at {}", self.url)))?;
        let status = r.status();
        let v: Value = r.json().await.unwrap_or_default();
        if status.is_success() {
            return Ok(v);
        }
        Err(No::Error(v["error"].as_str().map_or_else(|| format!("HTTP {status}"), String::from)))
    }
}

/// Run one command and write what it says.
pub async fn run(server: &Server, args: Vec<String>, out: &mut impl Write) -> Result<(), No> {
    let mut a = Args::read(args)?;
    if a.words.first().is_some_and(|w| w == "hey") {
        a.words[0] = "send".into();
        a.flags.push(("no-reply".into(), String::new()));
    }
    let mut say = |text: String| drop(writeln!(out, "{text}"));
    let as_json = a.has("json");
    let command = a.words.first().cloned().unwrap_or_default();
    match command.as_str() {
        "send" => {
            let (bot, text) = (a.word(1, "a bot and a text")?, a.text(2, "a bot and a text")?);
            let back = !a.has("no-reply");
            let mut order = json!({ "ws": a.team()?, "bot": bot, "to": a.flag("to").unwrap_or("main"), "text": text });
            if back {
                // whose session that is, the server knows from the pass
                order["replyTo"] = json!({});
            }
            let v = server.ask(Method::POST, "/api/orchestra/send", &[], Some(order)).await?;
            if as_json {
                say(format!("{v:#}"));
                return Ok(());
            }
            let answer =
                if back { "the answer comes back to this session as a new turn, after this turn ends" } else { "no answer comes back" };
            say(format!("sent to {bot} · {answer}"));
            for s in v["sent"].as_array().into_iter().flatten() {
                let (how, session) = (word(&s["how"]), word(&s["session"]));
                let place = s["branch"].as_str().unwrap_or(if session.is_empty() { "new session" } else { cut(session, 8) });
                let note = s["note"].as_str().map(|n| format!(" · {n}")).unwrap_or_default();
                say(format!("  {} {place} · {how}{note}", if how == "error" { "✕" } else { "✓" }));
            }
        }
        "tree" => {
            let v = server.ask(Method::GET, "/api/orchestra/tree", &[("ws", a.team()?), ("bot", a.word(1, "a bot")?)], None).await?;
            say(if as_json {
                format!("{v:#}")
            } else {
                format!("main: {}\n\n{}", v["main"].as_str().unwrap_or("(none yet)"), word(&v["report"]))
            });
        }
        "sync" => {
            let bot = a.word(1, "a bot")?;
            let mut order = json!({ "ws": a.team()?, "bot": bot });
            if let Some(ask) = a.flag("ask") {
                order["ask"] = json!(ask);
            }
            if let Some(m) = a.flag("minutes") {
                order["minutes"] = json!(m.parse::<f64>().map_err(|_| No::Usage("--minutes is a number".into()))?);
            }
            let mut v = server.ask(Method::POST, "/api/orchestra/sync", &[], Some(order)).await?;
            let path = format!("/api/orchestra/sync/{}", word(&v["id"]));
            if !as_json {
                let main = v["main"].as_str().map_or("(none)", |m| cut(m, 8));
                say(format!(
                    "· sync {} → {} worktree sessions of {bot}, main {main}",
                    word(&v["id"]),
                    v["reports"].as_array().map_or(0, Vec::len)
                ));
            }
            let mut shown = Vec::new();
            loop {
                for r in v["reports"].as_array().into_iter().flatten().filter(|r| !r["at"].is_null()) {
                    let session = word(&r["session"]).to_string();
                    if as_json || shown.contains(&session) {
                        continue;
                    }
                    let text = word(&r["text"]).split_whitespace().collect::<Vec<_>>().join(" ");
                    say(format!("\n✓ {}  [{}]\n  {}", r["branch"].as_str().unwrap_or(cut(&session, 8)), word(&r["via"]), cut(&text, 400)));
                    shown.push(session);
                }
                if a.has("no-wait") || !v["delivered"].is_null() {
                    break;
                }
                tokio::time::sleep(LOOK).await;
                v = server.ask(Method::GET, &path, &[], None).await?;
            }
            say(match (as_json, v["delivered"]["to"].as_str(), v["delivered"]["error"].as_str()) {
                (true, ..) => format!("{v:#}"),
                (_, Some(to), _) => format!("\n→ delivered to {to}"),
                (_, _, Some(e)) => format!("\n→ not delivered: {e}"),
                _ => format!("\n(not waiting) the sync goes on: {}{path}", server.url),
            });
        }
        "reply" => {
            let order = json!({ "session": a.word(1, "a session and a text")?, "text": a.text(2, "a session and a text")? });
            server.ask(Method::POST, "/api/orchestra/reply", &[], Some(order)).await?;
            say(if as_json { "{ \"ok\": true }".into() } else { "reply queued: it lands in that session as soon as it is free".into() });
        }
        "report" => {
            let what = "a sync id, a session and a text";
            let order = json!({ "session": a.word(2, what)?, "text": a.text(3, what)? });
            let v =
                server.ask(Method::POST, &format!("/api/orchestra/sync/{}/report", encoded(a.word(1, what)?)), &[], Some(order)).await?;
            let sent = if v["delivered"].is_null() { "" } else { " · sent to main" };
            say(if as_json { format!("{v:#}") } else { format!("reported · {} still waiting{sent}", v["waiting"]) });
        }
        "" | "help" => return Err(No::Usage(String::new())),
        other => {
            let why = "a command inside a chat may only use the hub (send, tree, sync, reply, report): the rest is the owner's";
            return Err(No::Error(format!("{why}, so not \"{}\"", cut(other, 40))));
        }
    }
    Ok(())
}

fn word(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
// one part of an address: what is no letter and no digit is no sync id either
fn encoded(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// `purrclaws hub …`: its exit code is the command line's (0 done, 1 refused, 2 not how it is called).
pub fn main(args: Vec<String>) -> u8 {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let server = Server::new(
        &var("PURRBOT_URL").unwrap_or_else(|| "http://127.0.0.1:4747".into()),
        &var(crate::http::pass::VAR).unwrap_or_default(),
    );
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("purrbot: could not start: {e}");
            return 1;
        }
    };
    match runtime.block_on(run(&server, args, &mut std::io::stdout())) {
        Ok(()) => 0,
        Err(No::Error(e)) => {
            eprintln!("purrbot: {e}");
            1
        }
        Err(No::Usage(why)) => {
            eprintln!("{}{USAGE}", if why.is_empty() { String::new() } else { format!("purrbot: {why}\n") });
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Args, No> {
        Args::read(line.split('|').map(String::from).collect())
    }

    #[test]
    fn arguments_as_the_command_line_takes_them() {
        let a = read("send|ben|please|--ws|shop|check|--to=all|--no-reply").unwrap();
        assert_eq!((a.word(1, "").unwrap(), a.text(2, "").unwrap().as_str()), ("ben", "please check"));
        assert_eq!((a.team().unwrap(), a.flag("to"), a.has("no-reply"), a.has("json")), ("shop", Some("all"), true, false));
        assert_eq!(read("send|ben|--dyr").err(), Some(No::Usage("there is no --dyr here".into())));
        assert_eq!(read("send|ben|--ws").err(), Some(No::Usage("--ws needs a value".into())));
        assert_eq!(read("send|ben").unwrap().text(2, "a bot and a text"), Err(No::Usage("send needs a bot and a text".into())));
        assert_eq!(encoded("../x?y"), "xy");
    }
}

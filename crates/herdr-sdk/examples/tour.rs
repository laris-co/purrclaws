//! A walk through a herdr session of your own: start it, open a space, read a pane, hear an event.
//!
//!     cargo run -p herdr-sdk --example tour                 what runs on this computer (it only reads)
//!     cargo run -p herdr-sdk --example tour -- try <name>   a space made, used and closed in session <name>
//!     cargo run -p herdr-sdk --example tour -- ask <name> <pane> <words>   a message to the agent there, and what it does

use std::time::{Duration, Instant};

use futures::StreamExt;
use herdr_sdk::{Home, NewWorkspace, Read, Result, Split, Status, Watch};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let home = Home::from_env();
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => look(&home).await,
        ["try", name] => try_it(&home, name).await,
        ["ask", name, pane, words] => ask(&home, name, pane, words).await,
        _ => return eprintln!("usage: tour | tour try <session> | tour ask <session> <pane> <words>"),
    };
    if let Err(e) = done {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

async fn look(home: &Home) -> Result<()> {
    for s in home.sessions().await {
        if !s.running {
            println!("{}  stopped", s.name);
            continue;
        }
        let herdr = home.session(&s.name)?;
        let hello = herdr.hello().await?;
        println!("{}  herdr {}, protocol {}", s.name, hello.version, hello.protocol);
        let now = herdr.snapshot().await?;
        let rects = now.rects();
        for w in &now.workspaces {
            println!("  {} {}  {} pane(s)", w.workspace_id, w.label, w.pane_count);
            for p in now.panes.iter().filter(|p| p.workspace_id == w.workspace_id) {
                let r = rects.get(p.pane_id.as_str()).copied().unwrap_or_default();
                let cwd = p.foreground_cwd.as_deref().or(p.cwd.as_deref()).unwrap_or("?");
                println!("    {:<6} {:>3}x{:<3} {cwd}", p.pane_id, r.width, r.height);
            }
        }
        for a in &now.agents {
            let session = a.session_id().unwrap_or("no session yet");
            println!("  agent {} in {}: {}, \"{}\", {session}", a.agent.as_deref().unwrap_or("?"), a.pane_id, a.status, a.title());
        }
    }
    Ok(())
}

async fn try_it(home: &Home, name: &str) -> Result<()> {
    let program = Home::program().unwrap_or_else(|| "herdr".into());
    let herdr = home.ensure(name, &program, std::env::vars()).await?;
    let mut events = herdr.everything().await?;

    let here = std::env::current_dir()?.display().to_string();
    let new = NewWorkspace { cwd: Some(here), label: Some("tour".into()), command: Some("echo hello from herdr-sdk".into()), focus: false };
    let made = herdr.create_workspace(new).await?;
    println!("made space \"tour\" with pane {}", made.pane.pane_id);
    let beside = herdr.split(&made.pane.pane_id, Split::default()).await?;
    println!("split it: {}", beside.pane_id);
    tokio::time::sleep(Duration::from_millis(600)).await;
    println!("pane {} shows:", made.pane.pane_id);
    for l in herdr.read(&made.pane.pane_id, Read::unwrapped(20)).await?.text.lines() {
        println!("    {l}");
    }
    if let Some(w) = made.workspace {
        herdr.close_workspace(&w.workspace_id).await?;
    }
    println!("closed it. What herdr told meanwhile:");
    while let Ok(Some(e)) = tokio::time::timeout(Duration::from_millis(500), events.next()).await {
        let e = e?;
        println!("    {:<20} {}", e.kind, e.pane_id.or(e.tab_id).or(e.workspace_id).unwrap_or_default());
    }
    Ok(())
}

async fn ask(home: &Home, name: &str, pane: &str, words: &str) -> Result<()> {
    let herdr = home.session(name)?;
    let mut events = herdr.events([Watch::Status(pane.into())]).await?;
    let began = Instant::now();
    herdr.prompt(pane, words).await?;
    println!("asked the agent in {pane}: {words}");
    while let Some(e) = events.next().await {
        let status = e?.status.unwrap_or_default();
        println!("    {:>5.1} s  {status}", began.elapsed().as_secs_f32());
        if matches!(status, Status::Idle | Status::Done | Status::Blocked) {
            break;
        }
    }
    println!("pane {pane} shows:");
    let text = herdr.read(pane, Read::visible()).await?.text;
    let lines: Vec<_> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    for l in &lines[lines.len().saturating_sub(8)..] {
        println!("    {l}");
    }
    Ok(())
}

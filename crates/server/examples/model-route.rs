//! What the way through this server costs a call to the model (`http::model`): the same short prompt straight to Z.ai with
//! the key, and through a server on loopback with a ticket, in turns, each over a connection that is open already.
//!
//! ```bash
//! GLM_KEY_FILE=~/.config/purrclaws/glm.key cargo run --release -p purrclaws --example model-route -- 10
//! cargo run --release -p purrclaws --example model-route -- 500      # without a key: a stand-in on this computer
//! ```

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use axum::body::Body;
use futures::StreamExt;
use purrclaws::http::model::{BASE, ZAI};
use purrclaws::{App, Settings, at_once, router, tempdir};

/// Answers without a wait, in two pieces.
async fn stand_in() -> Body {
    Body::from_stream(futures::stream::iter([
        Ok::<_, std::io::Error>("data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n"),
        Ok("data: [DONE]\n\n"),
    ]))
}

async fn serve(app: axum::Router) -> std::io::Result<String> {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let at = format!("http://{}", l.local_addr()?);
    tokio::spawn(async move { axum::serve(at_once(l), app.into_make_service_with_connect_info::<SocketAddr>()).await });
    Ok(at)
}

/// Until the first byte, until the first word of the model (its thinking counts), until the end.
async fn call(http: &reqwest::Client, url: &str, key: &str) -> Result<[Duration; 3], Box<dyn std::error::Error>> {
    let body = r#"{"model":"glm-5.4","stream":true,"max_tokens":16,"thinking":{"type":"disabled"},"messages":[{"role":"user","content":"Say ok"}]}"#;
    let t = Instant::now();
    let r = http.post(url).bearer_auth(key).header("content-type", "application/json").body(body).send().await?;
    if !r.status().is_success() {
        return Err(format!("{}: {}", r.status(), r.text().await?).into());
    }
    let (mut first, mut word, mut text) = (None, None, String::new());
    let mut pieces = r.bytes_stream();
    while let Some(p) = pieces.next().await {
        text.push_str(&String::from_utf8_lossy(&p?));
        first.get_or_insert_with(|| t.elapsed());
        if word.is_none() && text.contains("content\":\"") {
            word = Some(t.elapsed());
        }
    }
    let end = t.elapsed();
    Ok([first.unwrap_or(end), word.unwrap_or(end), end])
}

fn middle(mut all: Vec<Duration>) -> (f64, f64, f64) {
    all.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    (ms(all[0]), ms(all[all.len() / 2]), ms(all[all.len() - 1]))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let n: usize = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(10);
    let dir = tempdir::Dir::new();
    let mut settings = Settings::for_test(dir.path());
    let real = std::env::var("GLM_KEY_FILE").ok();
    match &real {
        Some(f) => (settings.glm_key_file, settings.model_host) = (f.into(), ZAI.into()),
        None => {
            std::fs::write(&settings.glm_key_file, "made-up-key-0123456789")?;
            settings.model_host = serve(axum::Router::new().fallback(stand_in)).await?;
        }
    }
    let there = format!("{}/api/coding/paas/v4/chat/completions", settings.model_host);
    let app = App::for_test_with(settings);
    let key = app.glm_key().ok_or("no key in that file")?;
    let through = format!("{}{BASE}/chat/completions", serve(router(app.clone())).await?);
    let ticket = app.tickets.give("measure", None);
    let http = reqwest::Client::new();

    // one of each first: opening a connection to Z.ai is paid once, on either way
    call(&http, &there, key.expose()).await?;
    call(&http, &through, ticket.token()).await?;
    let (mut straight, mut passed) = (vec![], vec![]);
    for i in 0..n {
        // in turns, and who goes first changes too: the model is not equally fast all the time
        for way in if i % 2 == 0 { [0, 1] } else { [1, 0] } {
            if way == 0 {
                straight.push(call(&http, &there, key.expose()).await?);
            } else {
                passed.push(call(&http, &through, ticket.token()).await?);
            }
        }
    }
    println!("{n} calls each, {}, ms", if real.is_some() { "glm-5.4 at Z.ai" } else { "a stand-in on this computer" });
    println!("{:<44} {:>9} {:>9} {:>9}", "", "fastest", "median", "slowest");
    for (what, at) in [("first byte", 0), ("first word", 1), ("whole answer", 2)] {
        for (way, all) in [("straight, with the key", &straight), ("through the server, a ticket", &passed)] {
            let (a, b, c) = middle(all.iter().map(|x| x[at]).collect());
            println!("{:<44} {a:>9.2} {b:>9.2} {c:>9.2}", format!("{what}: {way}"));
        }
    }
    Ok(())
}

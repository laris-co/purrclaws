//! The words around the code say what the code does: the routes in docs/api.md, the variables in the READMEs, and every link
//! between the pages.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::common::Server;
use purrclaws::http::roles;
use regex::Regex;
use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: impl AsRef<Path>) -> String {
    let path = repo().join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A row for every route this server has, with who may call it, and no row for a route it does not have.
#[tokio::test]
async fn the_api_page_names_every_route() {
    let s = Server::start().await;
    let served: Value = s.get("/api/roles").await.json().await.unwrap();
    let served: BTreeMap<String, String> = served["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["route"].as_str().unwrap().to_string(), r["role"].as_str().unwrap().to_string()))
        // the page itself, and the words for a path that is nothing
        .filter(|(route, _)| !route.ends_with(" /*") && !route.ends_with(" /api/*"))
        .collect();
    let row = Regex::new(r"(?m)^\| `([A-Z*]+ /\S+)` \| (\w+) \|").unwrap();
    let page = read("docs/api.md");
    let written: BTreeMap<String, String> = row.captures_iter(&page).map(|c| (c[1].to_string(), c[2].to_string())).collect();
    let mut wrong = Vec::new();
    for (route, role) in &served {
        match written.get(route) {
            None => wrong.push(format!("no row for this one:   | `{route}` | {role} | | |")),
            Some(w) if w != role => wrong.push(format!("{route} is for {role}, the page says {w}")),
            Some(_) => {}
        }
    }
    // (GET /api/roles leaves out what is served outside /api, OpenTelemetry's door for one; the role table knows it)
    let known = |r: &str| served.contains_key(r) || r.split_once(' ').is_some_and(|(m, p)| roles::rule_for(m, p).is_some());
    wrong.extend(written.keys().filter(|r| !known(r)).map(|r| format!("there is no {r}")));
    assert!(served.len() > 100, "{} routes", served.len());
    assert!(wrong.is_empty(), "docs/api.md:\n  {}", wrong.join("\n  "));
}

/// The pages people and agents read, without the pictures' folder and what is copied from elsewhere.
fn pages() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if e.file_type().unwrap().is_dir() {
                // one with a dot in front or made by a tool, other checkouts, and what the contract keeps as data
                if !name.starts_with('.')
                    && !["node_modules", "target", "dist", "wt", "proof", "golden", "seed", "fixtures"].contains(&&*name)
                {
                    walk(&p, out);
                }
            } else if name.ends_with(".md") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&repo(), &mut out);
    out
}

#[test]
fn no_link_leads_nowhere() {
    let link = Regex::new(r"\]\(([^)\s]+)\)").unwrap();
    let pages = pages();
    assert!(pages.len() > 10, "{pages:?}");
    // a copy made for a build may leave the pictures out: then there is nothing to ask about them
    let pictures = std::fs::read_dir(repo().join("docs/proof/01-rust-foundation"))
        .is_ok_and(|d| d.flatten().any(|f| f.path().extension().is_some_and(|e| e == "png")));
    let mut wrong = Vec::new();
    for page in pages {
        let text = std::fs::read_to_string(&page).unwrap();
        for c in link.captures_iter(&text) {
            let (to, place) = c[1].split_once('#').map_or((&c[1], None), |(a, b)| (a, Some(b)));
            if to.contains(':') {
                continue;
            }
            let target = if to.is_empty() { page.clone() } else { page.parent().unwrap().join(to) };
            let found = match place {
                Some(p) if target.extension().is_some_and(|e| e == "md") => {
                    std::fs::read_to_string(&target).is_ok_and(|t| headings(&t).any(|h| h == p))
                }
                _ if target.extension().is_some_and(|e| e == "png") && !pictures => true,
                _ => target.exists(),
            };
            if !found {
                wrong.push(format!("{}: {}", page.strip_prefix(repo()).unwrap().display(), &c[1]));
            }
        }
    }
    assert!(wrong.is_empty(), "links that lead nowhere:\n  {}", wrong.join("\n  "));
}

/// The names GitHub gives the headings of a page: small letters, a `-` for a space, nothing else but letters and numbers.
/// (A Thai vowel sign is a mark, not a letter, and stays.)
fn headings(text: &str) -> impl Iterator<Item = String> {
    let drop = Regex::new(r"[^\p{L}\p{M}\p{N}\p{Pc} -]").unwrap();
    let mut code = false;
    text.lines()
        .filter(move |l| {
            code ^= l.trim_start().starts_with("```");
            !code && l.starts_with('#')
        })
        .map(move |l| drop.replace_all(l.trim_start_matches('#').trim(), "").to_lowercase().replace(' ', "-"))
}

/// compose.yaml and the READMEs say that .env.example lists what can be set in .env.
#[test]
fn every_setting_of_compose_is_in_the_example() {
    let used = Regex::new(r"\$\{([A-Z][A-Z_]+)").unwrap();
    let (compose, example) = (read("compose.yaml"), read(".env.example"));
    // comments of compose.yaml say `${NAME}` when they mean any of them
    let compose: String = compose.lines().filter(|l| !l.trim_start().starts_with('#')).collect();
    let missing: Vec<&str> = used
        .captures_iter(&compose)
        .map(|c| c.get(1).unwrap().as_str())
        .filter(|name| !example.contains(&format!("#{name}=")))
        .collect();
    assert!(missing.is_empty(), "not in .env.example: {missing:?}");
}

/// A setting the READMEs or .env.example name is one that something reads.
#[test]
fn every_setting_is_read_somewhere() {
    let name = Regex::new(r"\bPURR(?:BOT|CLAWS)_[A-Z_]+[A-Z]\b").unwrap();
    let mut read_by = read("compose.yaml") + &read("docker/entrypoint.sh") + &read("bin/purrbot.ts") + &read("sdk/client.ts");
    for f in ["settings.rs", "lib.rs", "engines/mod.rs", "engines/thclaws.rs", "http/identity.rs", "http/pair.rs", "core/env.rs"] {
        read_by += &read(Path::new("crates/server/src").join(f));
    }
    for page in ["README.md", "README.th.md", ".env.example", "docs/cli.md"] {
        for m in name.find_iter(&read(page)) {
            assert!(read_by.contains(m.as_str()), "{page} names {}, and nothing reads it", m.as_str());
        }
    }
}

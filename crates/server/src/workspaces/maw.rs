//! Where an oracle's own repository is: maw's registry (`~/.maw/oracles.json`), asked the way `maw locate` answers
//! (maw-cli's sdk.ts): the exact name, then org/repo, then the start of a name, then a part of it; the first of these with
//! a match decides, and the orgs a person prefers go first.

use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Oracle {
    pub name: String,
    pub org: String,
    pub repo: String,
    /// empty: no checkout on this machine
    pub path: String,
}

fn read(path: &Path, max: u64) -> Option<Value> {
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= max)?;
    serde_json::from_slice(&std::fs::read(path).ok().filter(|b| b.len() as u64 <= m.len().max(max))?).ok()
}

/// The registry with one row per org/repo (compared without case; the row with a checkout stays).
pub fn registry(home: &Path) -> Vec<Oracle> {
    let file =
        std::env::var_os("MAW_HOME").filter(|h| !h.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".maw")).join("oracles.json");
    let doc = read(&file, 4 << 20).unwrap_or_default();
    let mut out: Vec<Oracle> = Vec::new();
    for e in doc["oracles"].as_array().into_iter().flatten().take(4096) {
        let t = |k: &str| e[k].as_str().unwrap_or_default().to_string();
        let o = Oracle { name: t("name"), org: t("org"), repo: t("repo"), path: t("local_path") };
        if !o.name.is_empty() {
            add(&mut out, o);
        }
    }
    out
}
fn add(out: &mut Vec<Oracle>, o: Oracle) {
    let same = |x: &Oracle| !o.org.is_empty() && !o.repo.is_empty() && slug(x) == slug(&o);
    match out.iter().position(same) {
        None => out.push(o),
        Some(i) if out[i].path.is_empty() && !o.path.is_empty() => out[i] = o,
        Some(_) => {}
    }
}
fn slug(o: &Oracle) -> String {
    format!("{}/{}", o.org, o.repo).to_lowercase()
}

/// `locatePrefer` of maw.config.json: the orgs that win when a name is in several.
pub fn prefer(home: &Path) -> Vec<String> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = var("MAW_HOME")
        .map(|h| h.join("config"))
        .or_else(|| var("MAW_CONFIG_DIR"))
        .or_else(|| var("XDG_CONFIG_HOME").map(|x| x.join("maw")))
        .unwrap_or_else(|| home.join(".config/maw"));
    let doc = read(&dir.join("maw.config.json"), 1 << 20).unwrap_or_default();
    doc["locatePrefer"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

/// The repository of the oracle by that name. Several left (pulse and pulse-oracle): the one called `<name>-oracle`. No
/// match, or not on this disk: none.
pub fn repo_of(name: &str, oracles: &[Oracle], prefer: &[String]) -> Option<String> {
    let want = name.to_lowercase();
    if want.is_empty() {
        return None;
    }
    let tiers: [&dyn Fn(&Oracle) -> bool; 4] = [
        &|o| o.name.to_lowercase() == want,
        &|o| !o.org.is_empty() && !o.repo.is_empty() && slug(o) == want,
        &|o| o.name.to_lowercase().starts_with(&want),
        &|o| o.name.to_lowercase().contains(&want),
    ];
    let mut found: Vec<&Oracle> = tiers.iter().map(|t| oracles.iter().filter(|o| t(o)).collect::<Vec<_>>()).find(|f| !f.is_empty())?;
    if found.len() > 1
        && let Some(org) = prefer.iter().find(|p| found.iter().any(|o| o.org.eq_ignore_ascii_case(p)))
    {
        found.retain(|o| o.org.eq_ignore_ascii_case(org));
    }
    let o = if found.len() == 1 { found[0] } else { found.into_iter().find(|o| o.repo == format!("{name}-oracle"))? };
    (!o.path.is_empty() && Path::new(&o.path).exists()).then(|| o.path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_oracle_by_its_name() {
        let d = tempfile::tempdir().unwrap();
        let at = |org: &str, repo: &str| {
            let p = d.path().join(org).join(repo);
            std::fs::create_dir_all(&p).unwrap();
            Oracle { name: repo.trim_end_matches("-oracle").into(), org: org.into(), repo: repo.into(), path: p.to_string_lossy().into() }
        };
        let all = [
            at("one", "neo-oracle"),
            at("one", "pulse"),
            at("one", "pulse-oracle"),
            at("one", "odin-oracle"),
            at("two", "odin-oracle"),
            Oracle { name: "ghost".into(), org: "one".into(), repo: "ghost-oracle".into(), path: "/nowhere/at/all".into() },
        ];
        let ask = |n: &str, p: &[&str]| repo_of(n, &all, &p.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(ask("neo", &[]).as_ref(), Some(&all[0].path));
        assert_eq!(ask("pulse", &[]).as_ref(), Some(&all[2].path), "two repositories for one name: the -oracle one");
        assert_eq!(ask("odin", &["one"]).as_ref(), Some(&all[3].path), "the preferred org wins");
        assert_eq!(ask("odin", &["TWO", "one"]).as_ref(), Some(&all[4].path));
        assert_eq!(ask("nobody-here", &[]), None);
        assert_eq!(ask("ghost", &[]), None, "its folder is not on this disk");
    }

    #[test]
    fn the_registry_has_one_row_per_repository() {
        let d = tempfile::tempdir().unwrap();
        assert!(registry(d.path()).is_empty());
        std::fs::create_dir_all(d.path().join(".maw")).unwrap();
        let doc = r#"{"oracles":[{"name":"neo","org":"Acme","repo":"neo"},{"name":"neo","org":"acme","repo":"NEO","local_path":"/x"},{"org":"no name"},5]}"#;
        std::fs::write(d.path().join(".maw/oracles.json"), doc).unwrap();
        let r = registry(d.path());
        assert_eq!((r.len(), r[0].path.as_str()), (1, "/x"));
    }
}

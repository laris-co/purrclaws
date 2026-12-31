//! plugin.json, the contract between this server and a plugin folder (plugins/README.md): its types, and [`read`], the one
//! reader of it. Pure: no program, no settings, no disk. `manager` finds the folders and runs what a manifest describes.

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::LazyLock;

use purr_engine::Mode;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::http::signin_proxy;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    Text,
    /// the NAME of a `pass` entry, never a secret
    Pass,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provides {
    /// runs beside the server (MQTT, the tunnel): the default
    Service,
    /// a way to sign in
    Signin,
    /// a way to run a turn
    Engine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginRole {
    Admin,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SigninKind {
    /// a button on the sign-in page: the browser goes to the provider and back (Google)
    Redirect,
    /// a front proxy names the person on every request (tailnet)
    Proxy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Signin {
    pub kind: SigninKind,
    pub label: String,
    pub provider: String,
}

/// An engine plugin's ACP agent: a script in the plugin's folder (run with bun) or a command on the PATH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSpec {
    pub label: String,
    /// it picks its own model: a turn passes only `provider/id`
    pub own_model: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// a module for `purrbot ask --direct`: checked here, used and shown nowhere in the server
    #[serde(skip)]
    pub direct: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// what the agent calls our permission modes: `{ "default": "read-only" }`
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub modes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(skip)]
    pub entry: String,
    pub fields: Vec<Field>,
    pub actions: Vec<Action>,
    pub provides: Vec<Provides>,
    pub roles: Vec<PluginRole>,
    /// on until turned off; counts only for a plugin that ships with the server
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signin: Option<Signin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineSpec>,
}

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,39}$").expect("a fixed pattern"));
static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_]{0,39}$").expect("a fixed pattern"));

/// The first `max` UTF-16 units, as JavaScript cuts, but never half a character.
pub fn cut(s: &str, max: usize) -> &str {
    let mut n = 0;
    let end = s.char_indices().find(|(_, c)| {
        n += c.len_utf16();
        n > max
    });
    end.map_or(s, |(i, _)| &s[..i])
}

/// A text a plugin wrote (its plugin.json, its status, its answers): trimmed and cut to size; `None` when there is none.
pub fn text(v: &Value, max: usize) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| cut(s, max).to_string())
}

/// Does this path, seen from the plugin's folder, stay in it? By the words of the path: it need not exist.
fn stays_inside(p: &str) -> bool {
    let mut deep = 0;
    for c in Path::new(p).components() {
        match c {
            Component::Normal(_) => deep += 1,
            Component::ParentDir if deep > 0 => deep -= 1,
            Component::CurDir => {}
            _ => return false,
        }
    }
    true
}

fn each(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().map(Vec::as_slice).unwrap_or_default().iter()
}

/// The names of `v` that `known` knows, each once, in their order.
fn names<T: PartialEq>(v: &Value, known: impl Fn(&str) -> Option<T>) -> Vec<T> {
    let mut out = Vec::new();
    for x in each(v).filter_map(Value::as_str).filter_map(known) {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// A plugin.json as read from disk: a manifest, or the reason it is not one.
pub fn read(dir: &Path, o: &Value) -> Result<Manifest, String> {
    let bad = |why: &str| Err(format!("plugin.json in {}: {why}", dir.display()));
    let id = text(&o["id"], 40).unwrap_or_default();
    if !ID.is_match(&id) {
        return bad("id must be lowercase letters, digits and -");
    }
    let entry = text(&o["entry"], 200).unwrap_or_else(|| "index.ts".into());
    if !stays_inside(&entry) {
        return bad("entry must stay inside the plugin's folder");
    }
    let fields = each(&o["fields"])
        .filter_map(|f| {
            let key = text(&f["key"], 40).filter(|k| KEY.is_match(k))?;
            Some(Field {
                label: text(&f["label"], 60).unwrap_or_else(|| key.clone()),
                key,
                kind: if f["type"] == "pass" { FieldType::Pass } else { FieldType::Text },
                placeholder: text(&f["placeholder"], 120),
                note: text(&f["note"], 300),
            })
        })
        .collect();
    let actions = each(&o["actions"])
        .filter_map(|a| {
            let id = text(&a["id"], 40).filter(|i| ID.is_match(i))?;
            Some(Action { label: text(&a["label"], 60).unwrap_or_else(|| id.clone()), id, note: text(&a["note"], 200) })
        })
        .collect();
    let mut provides = names(&o["provides"], |x| match x {
        "service" => Some(Provides::Service),
        "signin" => Some(Provides::Signin),
        "engine" => Some(Provides::Engine),
        _ => None,
    });
    let mut roles = names(&o["roles"], |x| match x {
        "admin" => Some(PluginRole::Admin),
        "user" => Some(PluginRole::User),
        _ => None,
    });
    let name = text(&o["name"], 60).unwrap_or_else(|| id.clone());

    let mut signin = None;
    if provides.contains(&Provides::Signin) {
        let s = &o["signin"];
        let kind = match &s["kind"] {
            Value::Null if s.get("kind").is_none() => SigninKind::Redirect,
            k if k == "redirect" => SigninKind::Redirect,
            k if k == "proxy" => SigninKind::Proxy,
            _ => return bad("signin.kind is \"redirect\" or \"proxy\""),
        };
        let provider = text(&s["provider"], 40).filter(|p| ID.is_match(p)).unwrap_or_else(|| id.clone());
        // which header to trust is code (`signin_proxy`), never data: a plugin.json may switch a provider on, not invent one
        if kind == SigninKind::Proxy && signin_proxy::of(&provider).is_none() {
            let known = signin_proxy::providers().join(", ");
            return bad(&format!("a proxy sign-in names a provider purrbot checks itself ({known}), not \"{provider}\""));
        }
        signin = Some(Signin { kind, label: text(&s["label"], 60).unwrap_or_else(|| format!("Sign in with {name}")), provider });
    }

    let mut engine = None;
    if provides.contains(&Provides::Engine) {
        let e = &o["engine"];
        let direct = text(&e["direct"], 200);
        if direct.as_deref().is_some_and(|d| !stays_inside(d)) {
            return bad("engine.direct must stay inside the plugin's folder");
        }
        let script = text(&e["acp"], 200);
        if script.as_deref().is_some_and(|s| !stays_inside(s)) {
            return bad("engine.acp must stay inside the plugin's folder");
        }
        let words: Vec<String> = each(&e["acp"]).filter_map(Value::as_str).map(String::from).collect();
        let whole = e["acp"].as_array().is_some_and(|a| (1..=12).contains(&a.len()) && a.len() == words.len());
        let command = (whole && words.iter().all(|w| !w.is_empty() && w.encode_utf16().count() <= 300)).then_some(words);
        if script.is_none() && command.is_none() {
            return bad("an engine needs engine.acp, a script in its folder (\"acp.ts\") or a command ([\"agent\", \"--acp\"])");
        }
        let mut modes = BTreeMap::new();
        for (ours, theirs) in e["modes"].as_object().into_iter().flatten() {
            let Some(theirs) = text(theirs, 60).filter(|_| Mode::of(ours).name() == ours) else {
                return bad("engine.modes names our modes (default, acceptEdits, bypassPermissions, plan) and what the agent calls each");
            };
            modes.insert(ours.clone(), theirs);
        }
        let called = |m: Mode| modes.get(m.name()).map_or(m.name(), String::as_str);
        if [Mode::Ask, Mode::AcceptEdits, Mode::Plan].iter().any(|m| called(*m) == called(Mode::SkipAll)) {
            return bad("engine.modes: the mode that skips all questions cannot stand for another one");
        }
        engine = Some(EngineSpec {
            modes,
            label: text(&e["label"], 40).unwrap_or_else(|| name.clone()),
            own_model: e["ownModel"] != Value::Bool(false),
            note: text(&e["note"], 300),
            direct,
            script,
            command,
        });
    }
    if provides.is_empty() {
        provides.push(Provides::Service);
    }
    if roles.is_empty() {
        roles.push(PluginRole::Admin);
    }
    Ok(Manifest {
        id,
        name,
        version: text(&o["version"], 20),
        description: text(&o["description"], 600),
        warning: text(&o["warning"], 400),
        entry,
        fields,
        actions,
        provides,
        roles,
        default_on: (o["defaultOn"] == Value::Bool(true)).then_some(true),
        signin,
        engine,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ok(v: Value) -> Manifest {
        read(Path::new("/x"), &v).unwrap()
    }
    fn err(v: Value) -> String {
        read(Path::new("/x"), &v).unwrap_err()
    }

    #[test]
    fn what_is_not_a_plugin() {
        assert_eq!(err(json!({ "id": "Bad Id!" })), "plugin.json in /x: id must be lowercase letters, digits and -");
        for v in [json!(null), json!([]), json!("x"), json!({ "id": 5 })] {
            assert!(err(v).contains("lowercase"));
        }
        for entry in ["../../etc/passwd", "/etc/passwd", "a/../../b"] {
            assert!(err(json!({ "id": "ok", "entry": entry })).contains("inside the plugin's folder"), "{entry}");
        }
        assert_eq!(ok(json!({ "id": "ok", "entry": "a/../b.ts" })).entry, "a/../b.ts");
    }

    #[test]
    fn service_and_admins_unless_it_says_more() {
        let m = ok(json!({ "id": "plain" }));
        assert_eq!((m.provides, m.roles, m.signin, m.entry), (vec![Provides::Service], vec![PluginRole::Admin], None, "index.ts".into()));
        let m = ok(json!({ "id": "s", "name": "S", "provides": ["signin", "nonsense", "signin"], "roles": ["admin", "user", "root"] }));
        assert_eq!((m.provides, m.roles), (vec![Provides::Signin], vec![PluginRole::Admin, PluginRole::User]));
        assert!(ok(json!({ "id": "d", "defaultOn": true })).default_on.is_some());
        assert!(ok(json!({ "id": "d", "defaultOn": "yes" })).default_on.is_none());
    }

    #[test]
    fn a_sign_in_is_a_redirect_or_a_proxy_this_server_checks_itself() {
        let s = |v| ok(json!({ "id": "s", "provides": ["signin"], "signin": v })).signin.unwrap();
        assert_eq!(s(json!(null)), Signin { kind: SigninKind::Redirect, label: "Sign in with s".into(), provider: "s".into() });
        assert_eq!(s(json!({ "kind": "proxy", "provider": "tailnet" })).kind, SigninKind::Proxy);
        let bad = |v| err(json!({ "id": "t", "provides": ["signin"], "signin": v }));
        assert!(bad(json!({ "kind": "proxy", "provider": "x-user" })).ends_with("purrbot checks itself (tailnet), not \"x-user\""));
        assert!(bad(json!({ "kind": "oauth" })).ends_with("\"redirect\" or \"proxy\""));
        assert!(bad(json!({ "kind": null })).ends_with("\"redirect\" or \"proxy\""));
    }

    #[test]
    fn an_engine_names_its_agent() {
        let e = |v| read(Path::new("/x"), &json!({ "id": "e", "name": "E", "provides": ["engine"], "engine": v }));
        for v in [json!(null), json!({ "acp": [] }), json!({ "acp": ["a", 5] }), json!({ "acp": [""] }), json!({ "acp": vec!["a"; 13] })] {
            assert!(e(v).unwrap_err().contains("an engine needs engine.acp"));
        }
        assert!(e(json!({ "acp": "../../bin/sh" })).unwrap_err().contains("engine.acp must stay inside"));
        assert!(e(json!({ "acp": "acp.ts", "direct": "../d.ts" })).unwrap_err().contains("engine.direct must stay inside"));
        let v = |x| serde_json::to_value(e(x).unwrap().engine.unwrap()).unwrap();
        assert_eq!(v(json!({ "acp": "acp.ts" })), json!({ "label": "E", "script": "acp.ts", "ownModel": true }));
        assert_eq!(
            v(json!({ "acp": ["agent", "--acp"], "label": "Agent", "ownModel": false })),
            json!({ "label": "Agent", "command": ["agent", "--acp"], "ownModel": false })
        );
        assert!(ok(json!({ "id": "e", "engine": { "acp": "acp.ts" } })).engine.is_none(), "only when it provides one");
        let named = v(json!({ "acp": "acp.ts", "modes": { "default": "read-only", "bypassPermissions": "full-access" } }));
        assert_eq!(named["modes"], json!({ "default": "read-only", "bypassPermissions": "full-access" }));
        for m in [
            json!({ "ask": "x" }),
            json!({ "default": 5 }),
            json!({ "default": "bypassPermissions" }),
            json!({ "plan": "y", "bypassPermissions": "y" }),
        ] {
            assert!(e(json!({ "acp": "acp.ts", "modes": m })).unwrap_err().contains("engine.modes"), "{m}");
        }
    }

    #[test]
    fn texts_are_trimmed_and_cut_like_javascript_cuts() {
        assert_eq!(text(&json!("  ab  "), 40).as_deref(), Some("ab"));
        assert_eq!(text(&json!("   "), 40), None);
        assert_eq!(cut("กขค", 2), "กข");
        assert_eq!(cut("a😺b", 2), "a", "never half a character");
        let f = ok(
            json!({ "id": "f", "fields": [{ "key": "1x" }, { "key": "k", "type": "pass" }, null], "actions": [{ "id": "Go" }, { "id": "go" }] }),
        );
        assert_eq!((f.fields.len(), f.fields[0].kind, f.fields[0].label.as_str()), (1, FieldType::Pass, "k"));
        assert_eq!(f.actions[0].label, "go");
    }
}

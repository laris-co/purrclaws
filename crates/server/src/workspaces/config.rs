//! The settings every tab shares: `config.json` in the data folder. The page's own choices (theme, sidebar) stay in the
//! browser.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::App;
use crate::core::den::DenPath;
use crate::core::files;
use crate::http::Fail;

/// A model service besides the default one. The key is never stored: `key_ref` is the NAME of a `pass` entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub key_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<IndexMap<String, String>>,
}

/// One plugin's switch and settings. A "pass" field holds the NAME of a pass entry, never a secret.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<IndexMap<String, String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SigninConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admins: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_path: Option<String>,
    /// a new session's model when its bot has none chosen
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_auth: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_args: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charter_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_file_path: Option<String>,
    /// a terminal nobody watches ends after this many seconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orphan_seconds: Option<u64>,
    /// default (ask) | acceptEdits | bypassPermissions, for folders with none set
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_permission: Option<String>,
    /// the engine of a turn that names none; none here: the first one (thClaws)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// engines of this server that are switched off (an engine plugin's switch stands with the plugins)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub engines_off: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub providers: Option<Vec<Provider>>,
    /// where models besides Z.ai's are asked (`engines::services`); changed one by one, not with the page's Save
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<crate::engines::services::Row>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugins: Option<IndexMap<String, PluginConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signin: Option<SigninConfig>,
    /// the permission mode of every turn a person with role user runs
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_permission: Option<String>,
}

pub fn file(app: &App) -> DenPath {
    app.settings.data("config.json")
}

pub fn read(app: &App) -> Config {
    files::read_json(&file(app))
}

/// The settings to change them: a file that cannot be read whole is an error, or the next switch would write the defaults
/// over everything a slip of an editor made unreadable (providers, the sign-in mode, the folder permission).
fn read_all(app: &App) -> Result<Config, Fail> {
    let f = file(app);
    let bytes = match files::read(&f) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(e) => return Err(e.into()),
    };
    if bytes.trim_ascii().is_empty() {
        return Ok(Config::default());
    }
    serde_json::from_slice(&bytes).map_err(|e| {
        let f = f.display();
        Fail::new(
            500,
            format!("the settings file is broken ({e}), so nothing was changed. Repair it, or start a new one:\n  mv '{f}' '{f}.broken'"),
        )
    })
}

fn save(app: &App, c: Config) -> Result<Config, Fail> {
    files::write_json(&file(app), &c)?;
    Ok(c)
}

/// A name config.json and a folder's settings may hold for an engine, installed now or not.
pub fn is_engine_name(s: &str) -> bool {
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    s.len() <= 40 && s.bytes().next().is_some_and(ok) && s.bytes().all(|b| ok(b) || b == b'-')
}

/// Settings' Save sends the whole page: every field it knows is replaced; plugins, engines, model services and the sign-in
/// mode have their own ways in, so an old page never undoes a switch.
pub fn write(app: &App, input: &Value) -> Result<Config, Fail> {
    let _saving = app.saving();
    let was = read_all(app)?;
    let text = |k: &str| input[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(1000).collect::<String>());
    let up = if input["userPermission"].is_null() && input.get("userPermission").is_none() {
        was.user_permission.clone()
    } else {
        text("userPermission")
    };
    let next = Config {
        claude_path: text("claudePath"),
        default_model: text("defaultModel"),
        default_auth: text("defaultAuth"),
        default_args: text("defaultArgs"),
        charter_path: text("charterPath"),
        team_file_path: text("teamFilePath"),
        orphan_seconds: input["orphanSeconds"].as_f64().filter(|n| (5.0..=3600.0).contains(n)).map(|n| n.round() as u64),
        default_permission: text("defaultPermission"),
        engine: input["engine"].as_str().filter(|e| is_engine_name(e)).map(String::from),
        providers: input["providers"].as_array().map(|a| a.iter().filter_map(clean_provider).take(20).collect()),
        engines_off: was.engines_off,
        services: was.services,
        plugins: was.plugins,
        signin: was.signin,
        user_permission: up.filter(|u| u == "default" || u == "acceptEdits"),
    };
    if let Some(e) = next.engine.as_ref().filter(|e| next.engines_off.contains(e)) {
        return Err(Fail::conflict(format!("the engine {e} is off: turn it on before it can be the default")));
    }
    if let Some(p) = &next.claude_path
        && !std::path::Path::new(p).exists()
    {
        return Err(Fail::bad(format!("no such file: {p}")));
    }
    save(app, next)
}

/// One plugin's switch and/or settings. No switch in the patch and none saved: it stays unsaid, so the plugin's default
/// holds.
pub fn set_plugin(app: &App, id: &str, patch: PluginConfig) -> Result<Config, Fail> {
    let _saving = app.saving();
    let mut c = read_all(app)?;
    let all = c.plugins.get_or_insert_default();
    let was = all.get(id).cloned().unwrap_or_default();
    all.insert(id.into(), PluginConfig { on: patch.on.or(was.on), settings: Some(patch.settings.or(was.settings).unwrap_or_default()) });
    save(app, c)
}

/// The switch of an engine of this server.
pub fn set_engine(app: &App, id: &str, on: bool) -> Result<Config, Fail> {
    let _saving = app.saving();
    let mut c = read_all(app)?;
    c.engines_off.retain(|e| e != id);
    if !on {
        c.engines_off.push(id.into());
    }
    save(app, c)
}

/// Put a model service in its place, or at the end; `None` takes it away.
pub fn set_service(app: &App, id: &str, row: Option<crate::engines::services::Row>) -> Result<Config, Fail> {
    let _saving = app.saving();
    let mut c = read_all(app)?;
    match (c.services.iter().position(|r| r.id == id), row) {
        (Some(at), Some(row)) => c.services[at] = row,
        (Some(at), None) => drop(c.services.remove(at)),
        (None, Some(_)) if c.services.len() >= 20 => return Err(Fail::conflict("at most 20 model services: take one away first")),
        (None, Some(row)) => c.services.push(row),
        (None, None) => {}
    }
    save(app, c)
}

pub fn set_signin(app: &App, patch: SigninConfig) -> Result<Config, Fail> {
    let _saving = app.saving();
    let mut c = read_all(app)?;
    let was = c.signin.unwrap_or_default();
    c.signin = Some(SigninConfig { mode: patch.mode.or(was.mode), admins: patch.admins.or(was.admins) });
    save(app, c)
}

/// The mode a person with role user runs with: ask, or accept edits. Never the server's default: a server set to skip all
/// asks must not hand that to its users.
pub fn user_permission(app: &App) -> &'static str {
    if read(app).user_permission.as_deref() == Some("acceptEdits") { "acceptEdits" } else { "default" }
}
pub fn set_user_permission(app: &App, mode: Option<&str>) -> Result<Config, Fail> {
    let _saving = app.saving();
    let mut c = read_all(app)?;
    c.user_permission = mode.filter(|m| *m == "default" || *m == "acceptEdits").map(String::from);
    save(app, c)
}

pub fn provider(app: &App, id: &str) -> Option<Provider> {
    read(app).providers.unwrap_or_default().into_iter().find(|p| p.id == id)
}

// a provider as the browser sent it: checked, https only, models are plain names; else it is left out
fn clean_provider(v: &Value) -> Option<Provider> {
    let s = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
    let (id, name, base_url, key_ref) = (s("id"), s("name"), s("baseUrl"), s("keyRef"));
    let id_ok = id.len() <= 31 && is_engine_name(&id);
    let ref_ok = !key_ref.is_empty() && key_ref.len() <= 80 && key_ref.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b));
    if !id_ok || name.is_empty() || !ref_ok || url::Url::parse(&base_url).ok()?.scheme() != "https" {
        return None;
    }
    let empty = Map::new();
    let given = v["models"].as_object().unwrap_or(&empty);
    let model_ok = |m: &str| !m.is_empty() && m.len() <= 80 && m.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:[]-".contains(&b));
    let models = ["default", "opus", "sonnet", "haiku"]
        .iter()
        .filter_map(|k| {
            given.get(*k).and_then(Value::as_str).map(str::trim).filter(|m| model_ok(m)).map(|m| (k.to_string(), m.to_string()))
        })
        .collect();
    Some(Provider { id, name: name.chars().take(60).collect(), base_url, key_ref, models: Some(models) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_broken_file_is_left_as_it_is() {
        let (app, _d) = App::for_test();
        write(&app, &json!({ "engine": "omp" })).unwrap();
        let at = file(&app);
        let slip = String::from_utf8(files::read(&at).unwrap()).unwrap() + ",";
        files::write(&at, slip.as_bytes(), false).unwrap();
        let no = set_plugin(&app, "hello", PluginConfig { on: Some(true), settings: None }).unwrap_err();
        assert!(no.message.contains("the settings file is broken"), "{}", no.message);
        assert!(set_user_permission(&app, Some("acceptEdits")).is_err() && write(&app, &json!({})).is_err());
        assert_eq!(files::read(&at).unwrap(), slip.as_bytes(), "nothing was written over it");
    }

    #[test]
    fn saving_the_page_keeps_plugins_signin_and_the_users_mode() {
        let (app, _d) = App::for_test();
        set_plugin(&app, "mqtt", PluginConfig { on: Some(true), settings: None }).unwrap();
        set_signin(&app, SigninConfig { mode: Some("owner".into()), admins: None }).unwrap();
        set_user_permission(&app, Some("acceptEdits")).unwrap();
        let c = write(&app, &json!({ "engine": "omp", "orphanSeconds": 4, "defaultModel": " x " })).unwrap();
        assert_eq!((c.engine.as_deref(), c.orphan_seconds, c.default_model.as_deref()), (Some("omp"), None, Some("x")));
        assert_eq!(read(&app), c);
        assert_eq!(c.plugins.unwrap()["mqtt"].on, Some(true));
        assert_eq!(c.signin.unwrap().mode.as_deref(), Some("owner"));
        assert_eq!(user_permission(&app), "acceptEdits");
        write(&app, &json!({ "userPermission": "bypassPermissions" })).unwrap();
        assert_eq!(user_permission(&app), "default", "users never skip the asks");
    }

    #[test]
    fn only_https_providers_with_a_key_name() {
        let ok = json!({ "id": "zai", "name": "Z.ai", "baseUrl": "https://api.example.com/x", "keyRef": "glm/key", "models": { "default": "glm-5.4", "opus": "a b" } });
        assert_eq!(clean_provider(&ok).unwrap().models.unwrap().len(), 1);
        for (k, v) in [("baseUrl", "http://x"), ("id", "Zai"), ("keyRef", "sk 123"), ("name", "")] {
            let mut bad = ok.clone();
            bad[k] = json!(v);
            assert!(clean_provider(&bad).is_none(), "{k}");
        }
    }
}

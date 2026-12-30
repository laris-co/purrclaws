//! How each session lives between messages (`keep.json`):
//!
//! - **adhoc**: wakes for each message and sleeps again once it has answered;
//! - **short**: stays warm for a few minutes after an answer;
//! - **longrun**: awake in a herdr pane until somebody puts it to sleep, also after a restart.
//!
//! The data and the words; [`super::keeper`] holds the long runs awake.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::App;
use crate::core::debug::now_ms;
use crate::core::den::DenPath;
use crate::core::files;
use crate::http::Fail;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sleep {
    #[default]
    Adhoc,
    Short,
    Longrun,
}

/// A Sleep as a team file writes it (`Long run`, `long-run`), else none.
pub fn sleep_of(v: &Value) -> Option<Sleep> {
    match v.as_str()?.trim().to_lowercase().replace([' ', '_', '-'], "").as_str() {
        "adhoc" => Some(Sleep::Adhoc),
        "short" => Some(Sleep::Short),
        "longrun" => Some(Sleep::Longrun),
        _ => None,
    }
}

/// Quiet minutes in a team file: 240, "240", "90m", "4h".
pub fn quiet_of(v: &Value) -> Option<u64> {
    let n = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => {
            let s = s.trim().to_lowercase();
            let (num, by) = match s.trim_end_matches(char::is_alphabetic) {
                n if s.ends_with('h') => (n, 60.0),
                n => (n, 1.0),
            };
            if !["", "h", "m", "min"].contains(&&s[num.len()..]) {
                return None;
            }
            num.trim().parse::<f64>().ok()? * by
        }
        _ => return None,
    };
    (n > 0.0).then_some(n.round() as u64)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub ws: String,
    pub bot: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Keep {
    pub sleep: Sleep,
    #[serde(default)]
    pub since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hsession: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_min: Option<u64>,
    /// awake | waking | stopped | failed | slept
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// the herdr server it was last seen awake under
    #[serde(default, rename = "gen", skip_serializing_if = "Option::is_none")]
    pub generation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries: Option<Vec<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waking_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<Member>,
}

fn file(app: &App) -> DenPath {
    app.settings.data("keep.json")
}
pub fn all(app: &App) -> BTreeMap<String, Keep> {
    files::read_json(&file(app))
}
pub fn of(app: &App, id: &str) -> Option<Keep> {
    all(app).remove(id)
}
/// Save (or with `None`, forget) one session's choice.
pub fn set(app: &App, id: &str, k: Option<Keep>) -> Result<Option<Keep>, Fail> {
    let _one = app.lives.writing_keep();
    let mut a = all(app);
    match k {
        None => drop(a.remove(id)),
        Some(mut k) => {
            let was = a.get(id);
            k.since = was.filter(|w| w.sleep == k.sleep && !w.since.is_empty()).map(|w| w.since.clone()).unwrap_or_else(|| iso(now_ms()));
            if k.sleep != Sleep::Longrun {
                (k.hsession, k.pane, k.quiet_min, k.generation, k.tries, k.waking_since) = (None, None, None, None, None, None);
            }
            a.insert(id.into(), k);
        }
    }
    files::write_json(&file(app), &a)?;
    Ok(a.remove(id))
}
/// Change several at once: `change` gets the file as it is now, and what it leaves is written. One writer at a time.
pub(super) fn change(app: &App, change: impl FnOnce(&mut BTreeMap<String, Keep>)) -> std::io::Result<()> {
    let _one = app.lives.writing_keep();
    let mut a = all(app);
    change(&mut a);
    files::write_json(&file(app), &a)
}
/// A time as this file has it.
pub fn iso(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
pub fn member_key(ws: &str, bot: &str) -> String {
    format!("member:{ws}/{bot}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn words_of_a_team_file() {
        assert_eq!(sleep_of(&json!("Long run")), Some(Sleep::Longrun));
        assert_eq!(sleep_of(&json!("forever")), None);
        for (v, n) in [
            (json!(240), Some(240)),
            (json!("240"), Some(240)),
            (json!("90m"), Some(90)),
            (json!("4h"), Some(240)),
            (json!("1.5 h"), Some(90)),
            (json!("soon"), None),
            (json!(0), None),
        ] {
            assert_eq!(quiet_of(&v), n, "{v}");
        }
    }
}

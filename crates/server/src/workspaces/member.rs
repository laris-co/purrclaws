//! A member's engine and model: the names its team file or Bot settings give, checked against what this server has.

use serde_json::Value;

use super::store::WsBot;
use super::yaml::js;
use crate::{App, engines};

/// Always known, installed or not: a team file that names one is right, and a turn on one that is not ready says so.
const OURS: [(&str, &str); 2] = [("thclaws", "thClaws"), ("omp", "omp")];

/// The engines a team file may name, with what people call them: the default one first.
pub fn known(app: &App) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = OURS.iter().map(|(id, l)| (id.to_string(), l.to_string())).collect();
    all.extend(app.engines.list().iter().filter(|e| OURS.iter().all(|(id, _)| *id != e.id())).map(|e| (e.id().into(), e.label().into())));
    let first = engines::default_id(app);
    all.sort_by_key(|(id, _)| *id != first);
    all
}

/// What is wrong with an engine's name: nothing when this server has it, or when none is named.
pub fn engine_problem(app: &App, name: &Value) -> Option<String> {
    if name.is_null() || name.as_str() == Some("") {
        return None;
    }
    let known = known(app);
    if name.as_str().is_some_and(|n| known.iter().any(|(id, _)| id == n)) {
        return None;
    }
    let ids: Vec<_> = known.into_iter().map(|(id, _)| id).collect();
    Some(format!("engine \"{}\" is not one of: {}", js(name), ids.join(", ")))
}

/// What people call the engine that answers for a member: its own, else the default one.
pub fn label(app: &App, engine: Option<&str>) -> String {
    let id = engine.filter(|e| !e.is_empty()).map(String::from).unwrap_or_else(|| engines::default_id(app));
    known(app).into_iter().find(|(k, _)| *k == id).map_or(id, |(_, l)| l)
}

/// The model a member brings to a turn on `engine`. It belongs to the member's own engine: a turn on another one (the turn
/// or an older session named it) takes that engine's default. Our engines take provider/id; another name (`sonnet`, from an
/// old team file) is left out.
pub fn model_for<'a>(b: &'a WsBot, engine: &str) -> Option<&'a str> {
    let m = b.model.as_deref()?;
    (m.contains('/') && b.engine.as_deref().is_none_or(|e| e == engine)).then_some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn engines_and_models() {
        let (app, _d) = App::for_test();
        assert_eq!(engine_problem(&app, &json!(null)), None);
        assert_eq!(engine_problem(&app, &json!("omp")), None);
        assert_eq!(engine_problem(&app, &json!("gpt")).unwrap(), "engine \"gpt\" is not one of: thclaws, omp, fake");
        assert_eq!(engine_problem(&app, &json!(5)).unwrap(), "engine \"5\" is not one of: thclaws, omp, fake");
        assert_eq!((label(&app, None).as_str(), label(&app, Some("omp")).as_str()), ("thClaws", "omp"));
        let b = WsBot { engine: Some("omp".into()), model: Some("zai/x".into()), ..Default::default() };
        assert_eq!((model_for(&b, "omp"), model_for(&b, "thclaws")), (Some("zai/x"), None));
        assert_eq!(model_for(&WsBot { model: Some("sonnet".into()), ..Default::default() }, "omp"), None);
    }
}

//! What a request must look like. The rules are the Bun server's own, written out of its running app
//! (`docs/contract/schemas.json`, made by `scripts/contract/schemas.ts`), so both servers refuse the same requests with the
//! same words: 422 `{ error, on, property }`, the first thing that is wrong. A handler gets only what passed.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde_json::{Map, Value, json};

use super::Fail;

/// How a route reads its body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Parse {
    /// the route has no JSON body, or reads the raw one itself (an upload)
    #[default]
    None,
    /// JSON; an empty or broken one is a 400
    Strict,
    /// JSON; an empty or broken one is `{}`
    Lenient,
}

#[derive(Debug, Default)]
pub struct Route {
    pub params: Option<Value>,
    pub query: Option<Value>,
    pub body: Option<Value>,
    pub parse: Parse,
}

static ROUTES: LazyLock<HashMap<String, Route>> = LazyLock::new(|| {
    let raw: Map<String, Value> =
        serde_json::from_str(include_str!("../../../../docs/contract/schemas.json")).expect("docs/contract/schemas.json is JSON");
    raw.into_iter()
        .map(|(key, v)| {
            let parse = match v["parse"].as_str() {
                Some("none") => Parse::None,
                Some("lenient") => Parse::Lenient,
                Some(_) => Parse::Strict,
                None if v.get("body").is_some() => Parse::Strict,
                None => Parse::None,
            };
            (key, Route { params: v.get("params").cloned(), query: v.get("query").cloned(), body: v.get("body").cloned(), parse })
        })
        .collect()
});

/// The rules of a route (`GET`, `/api/sessions/:id`); `None`: the Bun server had no such route.
pub fn route(method: &str, pattern: &str) -> Option<&'static Route> {
    ROUTES.get(&format!("{} {pattern}", if method == "HEAD" { "GET" } else { method }))
}

/// Every route the Bun server had: `METHOD /path/:id`.
pub fn known() -> impl Iterator<Item = &'static str> {
    ROUTES.keys().map(String::as_str)
}

/// Does this request belong to a route of the Bun server? (A route not ported yet answers 501, an unknown path 404.)
pub fn is_known(method: &str, path: &str) -> bool {
    let method = if method == "HEAD" { "GET" } else { method };
    let parts: Vec<&str> = path.split('/').collect();
    ROUTES.keys().any(|k| {
        let Some((m, p)) = k.split_once(' ') else { return false };
        let want: Vec<&str> = p.split('/').collect();
        (m == method || m == "ALL")
            && want.len() == parts.len()
            && want.iter().zip(&parts).all(|(w, g)| w.starts_with(':') && !g.is_empty() || w == g)
    })
}

/// A query string or path parameters (all text) as the values their schema names: `limit=50` is a number.
pub fn read_text(on: &str, schema: Option<&Value>, given: impl IntoIterator<Item = (String, String)>) -> Result<Map<String, Value>, Fail> {
    let mut out = Map::new();
    for (k, v) in given {
        let kind = schema.map(|s| type_of(&s["properties"][&k])).unwrap_or_default();
        if kind == "array" {
            // a list is its key repeated: ?cwd=a&cwd=b
            if let Some(list) = out.entry(k).or_insert_with(|| json!([])).as_array_mut() {
                list.push(Value::String(v));
            }
            continue;
        }
        let value = match kind.as_str() {
            "number" | "integer" => match v.trim().parse::<f64>() {
                Ok(n) if n.is_finite() && !v.trim().is_empty() => number(n),
                _ => Value::String(v),
            },
            "boolean" => match v.as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => Value::String(v),
            },
            _ => Value::String(v),
        };
        out.insert(k, value);
    }
    let v = Value::Object(out);
    if let Some(s) = schema {
        check(on, s, &v)?;
    }
    Ok(match v {
        Value::Object(m) => m,
        _ => Map::new(),
    })
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 { json!(n as i64) } else { json!(n) }
}

fn type_of(s: &Value) -> String {
    if let Some(t) = s["type"].as_str() {
        return t.into();
    }
    s["anyOf"].as_array().and_then(|a| a.iter().map(type_of).find(|t| !t.is_empty() && t != "null")).unwrap_or_default()
}

/// The value fits its schema, or the first thing that is wrong with it as a 422.
pub fn check(on: &str, schema: &Value, v: &Value) -> Result<(), Fail> {
    match wrong(schema, v, &mut Vec::new()) {
        None => Ok(()),
        Some((path, message)) => Err(Fail::invalid(on, if path.is_empty() { "root" } else { &path }, &message)),
    }
}

type Wrong = (String, String);

// The words are TypeBox's (the Bun server's checker), in the order it finds things: the type, what is missing, then each
// field in the schema's order.
fn wrong(s: &Value, v: &Value, at: &mut Vec<String>) -> Option<Wrong> {
    let here = |at: &[String], m: String| Some((at.join("."), m));
    if let Some(any) = s["anyOf"].as_array() {
        // Elysia's t.Numeric: "a number, or a string that is one". The numbers among the strings were read before this
        let numeric = s["~elyTyp"] == 1 && any.first().is_some_and(|x| x["type"] == "number");
        let any = if numeric { &any[..1] } else { &any[..] };
        if any.iter().any(|x| wrong(x, v, &mut at.clone()).is_none()) {
            return None;
        }
        return any.first().and_then(|x| wrong(x, v, at)).or_else(|| here(at, "must match a schema in anyOf".into()));
    }
    if let Some(c) = s.get("const") {
        return if c == v { None } else { here(at, "must be equal to constant".into()) };
    }
    if let Some(e) = s["enum"].as_array() {
        return if e.contains(v) { None } else { here(at, "must be equal to one of the allowed values".into()) };
    }
    if let Some(t) = s["type"].as_str() {
        let fits = match t {
            "string" => v.is_string(),
            "number" => v.is_number(),
            "integer" => v.as_f64().is_some_and(|n| n.fract() == 0.0),
            "boolean" => v.is_boolean(),
            "object" => v.is_object(),
            "array" => v.is_array(),
            "null" => v.is_null(),
            _ => true,
        };
        if !fits {
            return here(at, format!("must be {t}"));
        }
    }
    match v {
        Value::Object(o) => {
            if let Some(r) = s["required"].as_array().and_then(|r| r.iter().filter_map(Value::as_str).find(|k| !o.contains_key(*k))) {
                at.push(r.into());
                let w = here(at, "required".into());
                at.pop();
                return w;
            }
            let props = s["properties"].as_object();
            if s["additionalProperties"] == Value::Bool(false)
                && o.keys().any(|k| !props.is_some_and(|p| p.contains_key(k)) && s["patternProperties"].is_null())
            {
                return here(at, "must not have additional properties".into());
            }
            for (k, ps) in props.into_iter().flatten() {
                if let Some(x) = o.get(k) {
                    at.push(k.clone());
                    let w = wrong(ps, x, at);
                    at.pop();
                    if w.is_some() {
                        return w;
                    }
                }
            }
            // a record: every other value has the one schema (its pattern is always "any name")
            if let Some(ps) = s["patternProperties"].as_object().and_then(|p| p.values().next()) {
                for (k, x) in o.iter().filter(|(k, _)| !props.is_some_and(|p| p.contains_key(*k))) {
                    at.push(k.clone());
                    let w = wrong(ps, x, at);
                    at.pop();
                    if w.is_some() {
                        return w;
                    }
                }
            }
            None
        }
        Value::Array(a) => {
            if let Some(n) = s["minItems"].as_u64().filter(|n| (a.len() as u64) < *n) {
                return here(at, format!("must not have fewer than {n} items"));
            }
            if let Some(n) = s["maxItems"].as_u64().filter(|n| a.len() as u64 > *n) {
                return here(at, format!("must not have more than {n} items"));
            }
            let items = s.get("items")?;
            for (i, x) in a.iter().enumerate() {
                at.push(i.to_string());
                let w = wrong(items, x, at);
                at.pop();
                if w.is_some() {
                    return w;
                }
            }
            None
        }
        Value::String(t) => {
            // JavaScript counts UTF-16 units
            let n = t.encode_utf16().count() as u64;
            if let Some(m) = s["maxLength"].as_u64().filter(|m| n > *m) {
                return here(at, format!("must not have more than {m} characters"));
            }
            s["minLength"].as_u64().filter(|m| n < *m).and_then(|m| here(at, format!("must not have fewer than {m} characters")))
        }
        Value::Number(n) => {
            let n = n.as_f64()?;
            if let Some(m) = s["minimum"].as_f64().filter(|m| n < *m) {
                return here(at, format!("must be >= {}", number(m)));
            }
            s["maximum"].as_f64().filter(|m| n > *m).and_then(|m| here(at, format!("must be <= {}", number(m))))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(key: &str, v: Value) -> String {
        let (m, p) = key.split_once(' ').unwrap();
        check("body", route(m, p).unwrap().body.as_ref().unwrap(), &v).err().map(|f| f.message).unwrap_or_else(|| "ok".into())
    }

    // every line here is an answer the running Bun server gave (2026-12-30)
    #[test]
    fn the_same_words_as_the_bun_server() {
        assert_eq!(body("POST /api/turn", json!({ "prompt": 5 })), "body.prompt: must be string");
        assert_eq!(
            body("POST /api/turn", json!({ "prompt": "x", "attachments": [{ "path": 1 }] })),
            "body.attachments.0.mediaType: required"
        );
        assert_eq!(body("POST /api/turn", json!([])), "body: must be object");
        assert_eq!(body("POST /api/turn", json!({ "prompt": null, "cwd": null })), "ok");
        assert_eq!(body("PUT /api/config", json!({ "orphanSeconds": "x" })), "body.orphanSeconds: must be number");
        assert_eq!(body("PUT /api/config", json!({ "providers": [{ "id": 1 }] })), "body.providers.0.id: must be string");
        assert_eq!(body("POST /api/rooms", json!({ "members": "a" })), "body.members: must be array");
        assert_eq!(body("PUT /api/users/settings", json!({ "permission": "zzz" })), "body.userPermission: required");
        assert_eq!(body("POST /api/orchestra/send", json!({ "ws": "a" })), "body.bot: required");
        assert_eq!(body("POST /api/approvals/:id", json!({ "allow": "yes" })), "body.allow: must be boolean");
    }

    #[test]
    fn a_query_is_read_by_its_schema() {
        let q = |key: &str, k: &str, v: &str| {
            let (m, p) = key.split_once(' ').unwrap();
            read_text("query", route(m, p).unwrap().query.as_ref(), [(k.to_string(), v.to_string())])
        };
        assert_eq!(q("GET /api/sessions", "limit", "50").unwrap()["limit"], json!(50));
        assert_eq!(q("GET /api/sessions", "limit", "abc").unwrap_err().message, "query.limit: must be number");
        assert_eq!(q("GET /api/sessions/:id/health", "lines", "999").unwrap_err().message, "query.lines: must be <= 200");
        assert_eq!(q("GET /api/orchestra/tree", "x", "y").unwrap_err().message, "query.ws: required");
        assert_eq!(q("GET /api/sessions", "unknown", "7").unwrap()["unknown"], json!("7"), "an unknown name passes, as text");
    }

    #[test]
    fn known_routes_and_unknown_paths() {
        assert!(is_known("GET", "/api/sessions/11111111-2222-3333-4444-555555555555/health"));
        assert!(is_known("HEAD", "/api/info"));
        assert!(!is_known("GET", "/api/nothing"));
        assert!(!is_known("GET", "/api/info/"));
        assert!(!is_known("DELETE", "/api/config"));
    }
}

//! YAML as the team files were read before (Bun.YAML): into JSON values, a key said twice counts once (the last one), a
//! tag is ignored, `<<` merges. And how JavaScript turns a value into text, because the old reader's messages and names
//! are made that way (`quiet: 90` and `quiet: "90"` read the same).

use serde::Deserialize;
use serde::de::{Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor};
use serde_json::{Map, Value, json};

/// The document, or the parser's words (they name the line). Nothing in it: null. Several documents: a list of them.
pub fn parse(text: &str) -> Result<Value, String> {
    let mut docs = Vec::new();
    for d in serde_yaml_ng::Deserializer::from_str(text) {
        docs.push(Doc::deserialize(d).map_err(|e| e.to_string())?.0);
    }
    Ok(if docs.len() > 1 { Value::Array(docs) } else { docs.pop().unwrap_or(Value::Null) })
}

struct Doc(Value);

impl<'de> Deserialize<'de> for Doc {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Read).map(Doc)
    }
}

struct Read;

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 { json!(n as i64) } else { json!(n) }
}

impl<'de> Visitor<'de> for Read {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("YAML")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(json!(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(json!(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(json!(v))
    }
    fn visit_i128<E>(self, v: i128) -> Result<Value, E> {
        Ok(number(v as f64))
    }
    fn visit_u128<E>(self, v: u128) -> Result<Value, E> {
        Ok(number(v as f64))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(number(v)) // .inf and .nan are null in JSON
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(json!(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(Doc(v)) = a.next_element()? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut own = Map::new();
        while let Some((k, Doc(v))) = a.next_entry::<String, Doc>()? {
            own.insert(k, v);
        }
        // `<<: *base`: what the base says, where the map itself says nothing
        let base = match own.get("<<") {
            Some(Value::Object(_)) | Some(Value::Array(_)) => own.shift_remove("<<"),
            _ => None,
        };
        let bases = match base {
            Some(Value::Array(a)) => a,
            other => other.into_iter().collect(),
        };
        for b in bases {
            for (k, v) in b.as_object().cloned().unwrap_or_default() {
                own.entry(k).or_insert(v);
            }
        }
        Ok(Value::Object(own))
    }
    // a tag (`!name value`): the value
    fn visit_enum<A: EnumAccess<'de>>(self, a: A) -> Result<Value, A::Error> {
        let (_tag, v) = a.variant::<String>()?;
        Ok(v.newtype_variant::<Doc>()?.0)
    }
}

/// `String(value)`
pub fn js(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(|x| if x.is_null() { String::new() } else { js(x) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
        other => other.to_string(),
    }
}

/// what `if (value)` says
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// A name or a title: text as it is, a number or a yes / no as its text; anything else says nothing.
pub fn word(v: &Value) -> Option<String> {
    match v {
        Value::String(_) | Value::Number(_) | Value::Bool(_) => Some(js(v)),
        _ => None,
    }
}

/// The length JavaScript counts (UTF-16 units): the 2,000 characters of a soul are these.
pub fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}
/// The first `n` of them.
pub fn cut16(s: &str, n: usize) -> String {
    let mut left = n;
    s.chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= left;
            left = left.saturating_sub(c.len_utf16());
            fits
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // every line is what Bun.YAML.parse gave (1.4.5)
    #[test]
    fn values_as_the_old_reader_took_them() {
        for (text, v) in [
            ("a: yes", json!({ "a": "yes" })),
            ("a: off", json!({ "a": "off" })),
            ("a: True", json!({ "a": true })),
            ("a: ~", json!({ "a": null })),
            ("a: NULL", json!({ "a": null })),
            ("a: 1.0", json!({ "a": 1 })),
            ("a: 1e3", json!({ "a": 1000 })),
            ("a: 0x1F", json!({ "a": 31 })),
            ("a: +5", json!({ "a": 5 })),
            ("a: 12:30", json!({ "a": "12:30" })),
            ("a: 2026-01-01", json!({ "a": "2026-01-01" })),
            ("a: 1.2.3", json!({ "a": "1.2.3" })),
            ("a: 1_000", json!({ "a": "1_000" })),
            ("a: .inf", json!({ "a": null })),
            ("1: x", json!({ "1": "x" })),
            ("true: x", json!({ "true": "x" })),
            ("a: 1\na: 2", json!({ "a": 2 })),
            ("a: &x 5\nb: *x", json!({ "a": 5, "b": 5 })),
            ("a: &x {p: 1, q: 0}\nb:\n  <<: *x\n  q: 2", json!({ "a": { "p": 1, "q": 0 }, "b": { "p": 1, "q": 2 } })),
            ("a: !!str 3", json!({ "a": "3" })),
            ("a: !foo x", json!({ "a": "x" })),
            ("", json!(null)),
            ("# c", json!(null)),
            ("a: 1\n---\nb: 2", json!([{ "a": 1 }, { "b": 2 }])),
            ("just text", json!("just text")),
            ("a: |\n  hi\n\n  there\n", json!({ "a": "hi\n\nthere\n" })),
            ("a: >\n  hi\n  there\n", json!({ "a": "hi there\n" })),
        ] {
            assert_eq!(parse(text), Ok(v), "{text:?}");
        }
        for bad in ["a: [omp\n", "a: b: c", "a: *zz", "\ta: 1", "a: 'x", "a: @x"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert!(parse("a: 1\nb: [omp\n").unwrap_err().contains("line"));
    }

    #[test]
    fn text_as_javascript_makes_it() {
        assert_eq!(js(&json!([1, null, "x", true])), "1,,x,true");
        assert_eq!(js(&json!({})), "[object Object]");
        assert_eq!((len16("ก😺"), cut16("ก😺x", 2).as_str(), cut16("ก😺x", 3).as_str()), (3, "ก", "ก😺"));
    }
}

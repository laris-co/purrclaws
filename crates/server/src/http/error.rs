//! Error answers: `{ "error": "<words a person can read>" }` with their status, for every route.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

/// An error that knows its status. A handler returns `Result<_, Fail>`; anything that is not a `Fail` becomes a 500 with
/// its own words, as the Bun server answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub status: StatusCode,
    pub message: String,
    /// more fields beside `error` (a 409 says who writes the session: `writer`)
    pub more: Map<String, Value>,
}

impl Fail {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            message: message.into(),
            more: Map::new(),
        }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(409, message)
    }
    /// a field beside `error`
    pub fn with(mut self, key: &str, value: Value) -> Self {
        self.more.insert(key.into(), value);
        self
    }
    /// The answer of a request that does not fit its route's schema: where it failed, too.
    pub fn invalid(on: &str, property: &str, message: &str) -> Self {
        let at = if property == "root" { String::new() } else { format!(".{property}") };
        Self::new(422, format!("{on}{at}: {message}")).with("on", json!(on)).with("property", json!(property))
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Fail {}

impl From<anyhow::Error> for Fail {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast::<Fail>() {
            Ok(f) => f,
            Err(e) => Self::new(500, format!("{e:#}")),
        }
    }
}
impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Self::new(500, e.to_string())
    }
}

/// The words of a [`Fail`], kept beside its answer: the call tree of the debug panel says why a call failed.
#[derive(Debug, Clone)]
pub struct Words(pub String);

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        let words = Words(self.message.clone());
        let mut body = Map::new();
        body.insert("error".into(), Value::String(self.message));
        body.extend(self.more);
        let mut r = (self.status, Json(Value::Object(body))).into_response();
        r.extensions_mut().insert(words);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_reads_like_the_old_answers() {
        let f = Fail::invalid("query", "limit", "must be number");
        assert_eq!((f.status.as_u16(), f.message.as_str()), (422, "query.limit: must be number"));
        assert_eq!(Fail::invalid("body", "root", "must be object").message, "body: must be object");
        assert_eq!(f.more["property"], "limit");
    }

    #[test]
    fn a_fail_inside_an_anyhow_error_keeps_its_status() {
        let e: anyhow::Error = Fail::conflict("busy").into();
        assert_eq!(Fail::from(e).status.as_u16(), 409);
        assert_eq!(Fail::from(anyhow::anyhow!("x")).status.as_u16(), 500);
    }
}

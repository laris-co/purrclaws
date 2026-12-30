//! What a handler takes in. The shell has read and checked the request already (`schema`), and a person's guard may have
//! narrowed it (`roles`): a handler takes it from here, never from the raw request again.

use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::{Fail, Who};

/// The request, read and checked (put in the request's extensions by the shell).
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub params: Map<String, Value>,
    pub query: Map<String, Value>,
    pub body: Value,
}

fn take<T: DeserializeOwned>(on: &str, v: Value) -> Result<T, Fail> {
    // the schema let it through, so this fails only where our type is stricter than the schema
    serde_json::from_value(v).map_err(|e| Fail::invalid(on, "root", &e.to_string()))
}

/// The query as `T`.
pub struct Q<T>(pub T);
/// The JSON body as `T`.
pub struct B<T>(pub T);
/// The path parameters as `T`.
pub struct P<T>(pub T);

impl<S: Sync, T: DeserializeOwned> FromRequestParts<S> for Q<T> {
    type Rejection = Fail;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Self, Fail> {
        take("query", Value::Object(p.extensions.get::<Input>().map(|i| i.query.clone()).unwrap_or_default())).map(Q)
    }
}
impl<S: Sync, T: DeserializeOwned> FromRequestParts<S> for B<T> {
    type Rejection = Fail;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Self, Fail> {
        take("body", p.extensions.get::<Input>().map(|i| i.body.clone()).unwrap_or_default()).map(B)
    }
}
impl<S: Sync, T: DeserializeOwned> FromRequestParts<S> for P<T> {
    type Rejection = Fail;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Self, Fail> {
        take("params", Value::Object(p.extensions.get::<Input>().map(|i| i.params.clone()).unwrap_or_default())).map(P)
    }
}

/// `:id` where it must be a session's (or an approval's) id: anything else was never that route, so it is a 404.
#[derive(Debug, Clone)]
pub struct SessionId(pub String);
impl<S: Sync> FromRequestParts<S> for SessionId {
    type Rejection = Fail;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Self, Fail> {
        let id = p.extensions.get::<Input>().and_then(|i| i.params.get("id")).and_then(Value::as_str).unwrap_or_default();
        if purr_engine::is_session_id(id) { Ok(Self(id.into())) } else { Err(Fail::not_found("not found")) }
    }
}

/// Who asks. On a public route (signing in) there may be nobody: take `Option<Who>` there.
impl<S: Sync> FromRequestParts<S> for Who {
    type Rejection = Fail;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Self, Fail> {
        p.extensions.get::<Who>().cloned().ok_or_else(|| Fail::new(401, "sign in first"))
    }
}
impl<S: Sync> OptionalFromRequestParts<S> for Who {
    type Rejection = Fail;
    async fn from_request_parts(p: &mut Parts, _: &S) -> Result<Option<Self>, Fail> {
        Ok(p.extensions.get::<Who>().cloned())
    }
}

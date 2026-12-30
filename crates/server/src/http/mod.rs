//! The HTTP side: who asks (identity, roles), what a request must look like (schema), and the shell around every route.
pub mod audit;
pub mod browser;
pub mod crowd;
pub mod error;
pub mod identity;
pub mod input;
pub mod model;
pub mod openapi;
pub mod pages;
pub mod pair;
pub mod pass;
pub mod passkeys;
pub mod peers;
pub mod roles;
pub mod schema;
pub mod shell;
pub mod signin;
pub mod signin_proxy;
pub mod statics;
pub mod tailnet;
pub mod users;
pub mod who;

pub use error::Fail;
pub use input::{B, P, Q, SessionId};
pub use who::{How, Role, Who};

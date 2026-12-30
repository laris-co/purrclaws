//! Who a request comes from.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::pass;
use super::users::{self, User};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
}

/// The way in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// this computer: loopback, no proxy in front
    Local,
    /// a paired device
    Pair,
    /// a tailnet login, through `tailscale serve`
    Tailnet,
    /// a sign-in cookie
    Session,
    /// a personal API token
    Token,
    /// something this server started: a chat's command, a terminal, a plugin ([`pass`])
    Pass,
}

/// How a sign-in cookie was made: the sign-in mode may close that way later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionHow {
    Password,
    Passkey,
    Invite,
    Signin,
}

#[derive(Debug, Clone, Serialize)]
pub struct Who {
    /// a user's id, or `local` / `pair` / the tailnet login of a built-in admin
    pub id: String,
    pub login: String,
    pub name: String,
    pub role: Role,
    pub how: How,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionHow>,
    /// the person in users.json; `None` for the built-in admins. Never sent as it is (it holds hashes)
    #[serde(skip)]
    pub user: Option<User>,
    /// what they came in with, as its SHA-256: a sign-in cookie, an API token, the pairing token. What stays open asks with
    /// it whether that still counts (`users::still_in`)
    #[serde(skip)]
    pub key: Option<String>,
    /// what a program inside may do; it is never an admin, and nobody of users.json
    #[serde(skip)]
    pub pass: Option<Arc<pass::Pass>>,
}

impl Who {
    pub fn local() -> Self {
        Self {
            id: "local".into(),
            login: "local".into(),
            name: "This computer".into(),
            role: Role::Admin,
            how: How::Local,
            session: None,
            user: None,
            key: None,
            pass: None,
        }
    }
    /// The same person, and the key they showed.
    pub fn by_key(mut self, key: &str) -> Self {
        self.key = Some(users::sha(key));
        self
    }
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }
}

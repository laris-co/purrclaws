//! Every route and who may call it. ONE table, by the route's pattern:
//!
//! - **public**: answered before sign-in (signing in itself);
//! - **user**: a signed-in person may call it, under the rule's guard (owner checks, a cleaned request) and filter (only
//!   their own rows in a list); an admin calls it as it is;
//! - **admin**: admins only (this computer, a paired device, the tailnet owner, a person with role admin).
//!
//! A route that is not in the table is admins only (deny by default), and the server says so at start. HEAD follows GET.
//! The shell runs [`guard`] before a handler and [`filter`] on its answer.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use serde_json::{Map, Value, json};

use super::input::Input;
use super::who::Who;
use super::{Fail, users};
use crate::App;
use crate::{chat, sessions, workspaces};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Public,
    User,
    Admin,
}

/// What a person with role user may do with a route, checked before its handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    None,
    /// `:id` is their own session
    OwnSession,
    /// as [`Guard::OwnSession`], and no lines of a pane's screen
    OwnSessionNoScreen,
    /// a turn: their own session, or a new chat with a team bot in their own folder; nothing of the admin's
    Turn,
    /// stop their own turn
    Stop,
    /// the cards of a session of theirs
    ApprovalsOf,
    /// answer a card of theirs that is not an admin's
    Approval,
    /// the whole list is read, then cut to their own and to the limit they asked for
    WholeList,
}

/// What a person with role user sees of an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    None,
    OwnIds,
    OwnBySession,
    OwnSessions,
    OwnTable,
    OwnCards,
    HealthOfTranscript,
    CleanWorkspace,
    CleanInfo,
}

#[derive(Debug, Clone, Copy)]
pub struct Rule {
    pub access: Access,
    pub guard: Guard,
    pub filter: Filter,
    /// a login that waits for approval may call it too
    pub pending: bool,
    pub why: &'static str,
}

type Row = (&'static str, Access, Guard, Filter, bool, &'static str);
#[rustfmt::skip]
const TABLE: &[Row] = &[
    ("POST /api/auth/login", Access::Public, Guard::None, Filter::None, false, "name + password"),
    ("POST /api/auth/invite", Access::Public, Guard::None, Filter::None, false, "an invite link sets the first password"),
    ("POST /api/auth/logout", Access::Public, Guard::None, Filter::None, false, "ends this sign-in"),
    ("POST /api/auth/passkey/options", Access::Public, Guard::None, Filter::None, false, "a passkey sign-in challenge"),
    ("POST /api/auth/passkey/verify", Access::Public, Guard::None, Filter::None, false, "a passkey sign-in"),
    ("GET /api/auth/signin/:id", Access::Public, Guard::None, Filter::None, false, "a sign-in plugin (Google): the way to its provider"),
    ("GET /api/auth/signin/:id/callback", Access::Public, Guard::None, Filter::None, false, "a sign-in plugin: the way back from its provider"),
    ("GET /api/me", Access::User, Guard::None, Filter::None, true, "who I am, my role (a pending login too)"),
    ("POST /api/me/password", Access::User, Guard::None, Filter::None, false, "change my password"),
    ("GET /api/me/tokens", Access::User, Guard::None, Filter::None, false, "my API tokens"),
    ("POST /api/me/tokens", Access::User, Guard::None, Filter::None, false, "make an API token"),
    ("DELETE /api/me/tokens/:id", Access::User, Guard::None, Filter::None, false, "revoke my API token"),
    ("GET /api/me/passkeys", Access::User, Guard::None, Filter::None, false, "my passkeys"),
    ("POST /api/me/passkeys/options", Access::User, Guard::None, Filter::None, false, "start adding a passkey"),
    ("POST /api/me/passkeys/verify", Access::User, Guard::None, Filter::None, false, "add a passkey"),
    ("DELETE /api/me/passkeys/:id", Access::User, Guard::None, Filter::None, false, "remove my passkey"),
    ("* /mcp", Access::User, Guard::None, Filter::None, false, "MCP: each tool calls the API as the same person, so this table holds there too"),
    ("GET /api/users", Access::Admin, Guard::None, Filter::None, false, "everyone, pending first"),
    ("POST /api/users/invite", Access::Admin, Guard::None, Filter::None, false, "invite a person / reset a password"),
    ("PUT /api/users/:id", Access::Admin, Guard::None, Filter::None, false, "approve, role, block"),
    ("GET /api/users/settings", Access::Admin, Guard::None, Filter::None, false, "the users' permission mode"),
    ("PUT /api/users/settings", Access::Admin, Guard::None, Filter::None, false, "the users' permission mode"),
    ("GET /api/users/signin", Access::Admin, Guard::None, Filter::None, false, "the sign-in mode and the e-mails a sign-in plugin makes admin"),
    ("PUT /api/users/signin", Access::Admin, Guard::None, Filter::None, false, "the sign-in mode (refused when it would lock the caller out)"),
    ("DELETE /api/users/:id", Access::Admin, Guard::None, Filter::None, false, "remove a person"),
    ("GET /api/roles", Access::Admin, Guard::None, Filter::None, false, "this table"),
    ("GET /api/bot-memory", Access::Admin, Guard::None, Filter::None, false, "a bot's memory"),
    ("DELETE /api/bot-memory", Access::Admin, Guard::None, Filter::None, false, "clear a bot's memory"),
    ("POST /api/turn", Access::User, Guard::Turn, Filter::None, false, "talk: own session, or a new chat with a team bot"),
    ("POST /api/turn/stop", Access::User, Guard::Stop, Filter::None, false, "stop my own turn"),
    ("GET /api/approvals", Access::User, Guard::ApprovalsOf, Filter::OwnCards, false, "my sessions' permission cards (not the admin's to answer)"),
    ("POST /api/approvals/:id", Access::User, Guard::Approval, Filter::None, false, "answer my session's card"),
    ("POST /api/approvals/ask", Access::Admin, Guard::None, Filter::None, false, "the claude -p engine's prompt (mcp/approve.ts, this computer)"),
    ("POST /api/upload", Access::User, Guard::None, Filter::None, false, "stage a file for my turn (only staged files reach a turn)"),
    ("GET /api/file", Access::Admin, Guard::None, Filter::None, false, "reads any image path on this computer"),
    ("GET /api/proof", Access::Admin, Guard::None, Filter::None, false, "every turn's credentials and engine"),
    ("GET /api/proof/started", Access::Admin, Guard::None, Filter::None, false, "folders"),
    ("POST /api/proof/run", Access::Admin, Guard::None, Filter::None, false, "runs a script"),
    ("GET /api/timings", Access::User, Guard::None, Filter::OwnBySession, false, "my sessions' turns only (#146)"),
    ("POST /api/github", Access::Admin, Guard::None, Filter::None, false, "reads any folder's git remote"),
    ("GET /api/sessions", Access::User, Guard::WholeList, Filter::OwnSessions, false, "my sessions only"),
    ("GET /api/events", Access::User, Guard::None, Filter::None, false, "hears about my own sessions only (cut in the stream)"),
    ("GET /api/sessions/table", Access::User, Guard::WholeList, Filter::OwnTable, false, "my sessions only, with project and folder"),
    ("GET /api/sessions/:id", Access::User, Guard::OwnSession, Filter::None, false, "read my session"),
    ("GET /api/sessions/:id/meta", Access::User, Guard::OwnSession, Filter::None, false, "my session's title"),
    ("GET /api/sessions/:id/tail", Access::User, Guard::OwnSession, Filter::None, false, "the end of my session, with times"),
    ("GET /api/sessions/:id/writer", Access::User, Guard::OwnSession, Filter::None, false, "who writes my session"),
    ("GET /api/sessions/:id/status", Access::User, Guard::OwnSession, Filter::None, false, "what runs my session"),
    ("POST /api/sessions/:id/rename", Access::User, Guard::OwnSession, Filter::None, false, "rename my session"),
    ("POST /api/sessions/:id/send", Access::Admin, Guard::None, Filter::None, false, "types into a live herdr pane or terminal, which runs outside any sandbox (review 2 #6)"),
    ("POST /api/sessions/:id/open-herdr", Access::Admin, Guard::None, Filter::None, false, "opens a window on this computer"),
    ("POST /api/sessions/:id/summon", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("POST /api/sessions/:id/fork-herdr", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("GET /api/sessions/:id/ask", Access::Admin, Guard::None, Filter::None, false, "reads a herdr pane's screen"),
    ("GET /api/sessions/:id/health", Access::User, Guard::OwnSessionNoScreen, Filter::HealthOfTranscript, false, "why my session may not answer (transcript checks, no screen)"),
    ("POST /api/sessions/:id/ask", Access::Admin, Guard::None, Filter::None, false, "presses keys in a herdr pane, which runs outside any sandbox"),
    ("POST /api/sessions/:id/fork", Access::Admin, Guard::None, Filter::None, false, "copies a transcript"),
    ("POST /api/sessions/:id/file", Access::Admin, Guard::None, Filter::None, false, "files a session under a team bot"),
    ("POST /api/sessions/:id/release", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("GET /api/sessions/:id/keep", Access::Admin, Guard::None, Filter::None, false, "sleep settings"),
    ("POST /api/sessions/:id/keep", Access::Admin, Guard::None, Filter::None, false, "sleep settings"),
    ("GET /api/working", Access::User, Guard::None, Filter::OwnIds, false, "my sessions being written"),
    ("GET /api/session-states", Access::User, Guard::None, Filter::OwnBySession, false, "my live sessions"),
    ("GET /api/workspaces", Access::User, Guard::None, Filter::None, false, "the list of teams"),
    ("GET /api/workspaces/:ws", Access::User, Guard::None, Filter::CleanWorkspace, false, "a team and its bots (no keys, no soul)"),
    ("GET /api/workspaces/new", Access::User, Guard::None, Filter::CleanWorkspace, false, "a team that is called New"),
    ("GET /api/workspaces/import", Access::User, Guard::None, Filter::CleanWorkspace, false, "a team that is called Import"),
    ("GET /api/workspaces/check", Access::User, Guard::None, Filter::CleanWorkspace, false, "a team that is called Check"),
    ("* /api/workspaces/new", Access::Admin, Guard::None, Filter::None, false, "delete a team that is called New"),
    ("* /api/workspaces/import", Access::Admin, Guard::None, Filter::None, false, "delete a team that is called Import"),
    ("* /api/workspaces/check", Access::Admin, Guard::None, Filter::None, false, "delete a team that is called Check"),
    ("POST /api/workspaces/new", Access::Admin, Guard::None, Filter::None, false, "make a team"),
    ("POST /api/workspaces/import", Access::Admin, Guard::None, Filter::None, false, "import a team"),
    ("POST /api/workspaces/check", Access::Admin, Guard::None, Filter::None, false, "reads a file"),
    ("DELETE /api/workspaces/:ws", Access::Admin, Guard::None, Filter::None, false, "delete a team"),
    ("POST /api/workspaces/:ws/add", Access::Admin, Guard::None, Filter::None, false, "add a bot"),
    ("PUT /api/workspaces/:ws/bots/:bot", Access::Admin, Guard::None, Filter::None, false, "edit a bot"),
    ("POST /api/workspaces/:ws/bots/:bot/trust", Access::Admin, Guard::None, Filter::None, false, "folder trust"),
    ("* /api/workspaces/:ws/:what", Access::Admin, Guard::None, Filter::None, false, "team wake / sleep"),
    ("* /api/workspaces/:ws/bots/:bot/:act", Access::Admin, Guard::None, Filter::None, false, "bot wake / sleep"),
    ("GET /api/workspaces/:ws/charter", Access::Admin, Guard::None, Filter::None, false, "charter"),
    ("GET /api/workspaces/:ws/charter/file", Access::Admin, Guard::None, Filter::None, false, "reads a charter file"),
    ("POST /api/workspaces/:ws/charter/members", Access::Admin, Guard::None, Filter::None, false, "charter"),
    ("POST /api/local/status", Access::Admin, Guard::None, Filter::None, false, "this computer's folders"),
    ("POST /api/local/:act", Access::Admin, Guard::None, Filter::None, false, "wake / sleep a folder"),
    ("POST /api/bots", Access::Admin, Guard::None, Filter::None, false, "make a bot"),
    ("POST /api/bots/identities", Access::Admin, Guard::None, Filter::None, false, "reads folders"),
    ("GET /api/bots/icon", Access::Admin, Guard::None, Filter::None, false, "reads a folder's icon"),
    ("PUT /api/bots/icon", Access::Admin, Guard::None, Filter::None, false, "writes an icon"),
    ("DELETE /api/bots/icon", Access::Admin, Guard::None, Filter::None, false, "removes an icon"),
    ("GET /api/teams", Access::Admin, Guard::None, Filter::None, false, "charter teams, live panes"),
    ("GET /api/keep", Access::Admin, Guard::None, Filter::None, false, "the keeper"),
    ("GET /api/info", Access::User, Guard::None, Filter::CleanInfo, false, "machine name and version (paths left out)"),
    ("GET /api/models", Access::User, Guard::None, Filter::None, false, "the model picker"),
    ("GET /api/peer", Access::Admin, Guard::None, Filter::None, false, "peers"),
    ("GET /api/peers", Access::Admin, Guard::None, Filter::None, false, "the tailnet"),
    ("GET /api/pair", Access::Admin, Guard::None, Filter::None, false, "the pairing key"),
    ("POST /api/pair", Access::Admin, Guard::None, Filter::None, false, "the pairing key"),
    ("GET /api/audit", Access::Admin, Guard::None, Filter::None, false, "the audit log"),
    ("GET /api/pool", Access::Admin, Guard::None, Filter::None, false, "engine pool"),
    ("GET /api/pool/omp", Access::Admin, Guard::None, Filter::None, false, "engine pool"),
    ("POST /api/pool/release", Access::Admin, Guard::None, Filter::None, false, "engine pool"),
    ("GET /api/repos", Access::Admin, Guard::None, Filter::None, false, "every repo on this computer"),
    ("GET /api/where", Access::Admin, Guard::None, Filter::None, false, "git state of any folder"),
    ("GET /api/agents", Access::Admin, Guard::None, Filter::None, false, "every herdr pane"),
    ("GET /api/spaces", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("GET /api/herdr", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("GET /api/herdr/layout", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("GET /api/herdr/map", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("POST /api/herdr/show", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("GET /api/herdr/targets", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("POST /api/herdr/move", Access::Admin, Guard::None, Filter::None, false, "herdr"),
    ("GET /api/term", Access::Admin, Guard::None, Filter::None, false, "a terminal: runs anything"),
    ("GET /api/config", Access::Admin, Guard::None, Filter::None, false, "settings"),
    ("PUT /api/config", Access::Admin, Guard::None, Filter::None, false, "settings"),
    ("GET /api/prefs", Access::Admin, Guard::None, Filter::None, false, "per-folder settings"),
    ("PUT /api/prefs", Access::Admin, Guard::None, Filter::None, false, "per-folder settings"),
    ("POST /api/reset", Access::Admin, Guard::None, Filter::None, false, "reset"),
    ("GET /api/auth", Access::Admin, Guard::None, Filter::None, false, "credentials"),
    ("GET /api/omp/models", Access::Admin, Guard::None, Filter::None, false, "omp"),
    ("GET /api/engines", Access::Admin, Guard::None, Filter::None, false, "engines"),
    ("PUT /api/engines/:id", Access::Admin, Guard::None, Filter::None, false, "engines"),
    ("GET /api/engines/:id/models", Access::Admin, Guard::None, Filter::None, false, "engines"),
    ("GET /api/model-choice", Access::Admin, Guard::None, Filter::None, false, "which model answers in a chat"),
    ("PUT /api/model-choice", Access::Admin, Guard::None, Filter::None, false, "which model answers in a chat"),
    ("GET /api/model-services", Access::Admin, Guard::None, Filter::None, false, "where models besides Z.ai's are asked"),
    ("PUT /api/model-services/:id", Access::Admin, Guard::None, Filter::None, false, "where models besides Z.ai's are asked"),
    ("DELETE /api/model-services/:id", Access::Admin, Guard::None, Filter::None, false, "where models besides Z.ai's are asked"),
    ("GET /api/plugin-library", Access::Admin, Guard::None, Filter::None, false, "plugins"),
    ("PUT /api/plugin-library/:id", Access::Admin, Guard::None, Filter::None, false, "plugins"),
    ("POST /api/plugin-library/:id/action/:action", Access::Admin, Guard::None, Filter::None, false, "plugins"),
    ("GET /api/plugins", Access::Admin, Guard::None, Filter::None, false, "plugins"),
    ("POST /api/plugins/:name", Access::Admin, Guard::None, Filter::None, false, "plugins"),
    ("GET /api/machines", Access::Admin, Guard::None, Filter::None, false, "other machines"),
    ("GET /api/machines/:machine/pane/:pane", Access::Admin, Guard::None, Filter::None, false, "other machines' panes"),
    ("GET /api/rooms", Access::Admin, Guard::None, Filter::None, false, "rooms"),
    ("POST /api/rooms", Access::Admin, Guard::None, Filter::None, false, "rooms"),
    ("GET /api/rooms/:id", Access::Admin, Guard::None, Filter::None, false, "rooms"),
    ("PUT /api/rooms/:id", Access::Admin, Guard::None, Filter::None, false, "rooms"),
    ("POST /api/rooms/:id/messages", Access::Admin, Guard::None, Filter::None, false, "rooms"),
    ("GET /api/tasks/stats", Access::Admin, Guard::None, Filter::None, false, "tasks"),
    ("GET /api/tasks", Access::Admin, Guard::None, Filter::None, false, "tasks"),
    ("POST /api/tasks", Access::Admin, Guard::None, Filter::None, false, "tasks"),
    ("GET /api/tasks/:id", Access::Admin, Guard::None, Filter::None, false, "tasks"),
    ("PUT /api/tasks/:id", Access::Admin, Guard::None, Filter::None, false, "tasks"),
    ("POST /api/tasks/:id/run", Access::Admin, Guard::None, Filter::None, false, "tasks"),
    ("GET /api/data", Access::Admin, Guard::None, Filter::None, false, "data"),
    ("POST /api/data/import", Access::Admin, Guard::None, Filter::None, false, "data import"),
    ("GET /api/data/export", Access::Admin, Guard::None, Filter::None, false, "data export"),
    ("GET /api/brain", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("PUT /api/brain", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("POST /api/brain/build", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("POST /api/brain/build/stop", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("GET /api/brain/graph", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("GET /api/brain/node", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("GET /api/brain/overview", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("POST /api/brain/search", Access::Admin, Guard::None, Filter::None, false, "brain"),
    ("POST /api/orchestra/reply", Access::Admin, Guard::None, Filter::None, false, "hub"),
    ("POST /api/orchestra/send", Access::Admin, Guard::None, Filter::None, false, "hub"),
    ("POST /api/orchestra/sync", Access::Admin, Guard::None, Filter::None, false, "hub"),
    ("GET /api/orchestra/sync/:id", Access::Admin, Guard::None, Filter::None, false, "hub"),
    ("POST /api/orchestra/sync/:id/report", Access::Admin, Guard::None, Filter::None, false, "hub"),
    ("GET /api/orchestra/tree", Access::Admin, Guard::None, Filter::None, false, "hub"),
    ("GET /api/debug", Access::Admin, Guard::None, Filter::None, false, "debug stream"),
    ("POST /api/debug/client", Access::Admin, Guard::None, Filter::None, false, "debug"),
    ("GET /api/debug/handlers", Access::Admin, Guard::None, Filter::None, false, "debug"),
    ("GET /api/debug/routes", Access::Admin, Guard::None, Filter::None, false, "debug"),
    ("POST /otel/v1/*signal", Access::Admin, Guard::None, Filter::None, false, "OpenTelemetry into the debug log"),
    ("GET /openapi", Access::Admin, Guard::None, Filter::None, false, "API document"),
    ("GET /openapi/json", Access::Admin, Guard::None, Filter::None, false, "API document"),
    ("* /api/*", Access::User, Guard::None, Filter::None, false, "the API's 404"),
    ("* /*", Access::User, Guard::None, Filter::None, false, "the web page and its assets (no data in them)"),
];

static RULES: LazyLock<HashMap<&'static str, Rule>> = LazyLock::new(|| {
    TABLE.iter().map(|&(key, access, guard, filter, pending, why)| (key, Rule { access, guard, filter, pending, why })).collect()
});

/// The rule of a route; `None`: nobody classified it, so admins only.
pub fn rule_for(method: &str, pattern: &str) -> Option<Rule> {
    let m = if method == "HEAD" { "GET" } else { method };
    RULES.get(format!("{m} {pattern}").as_str()).or_else(|| RULES.get(format!("* {pattern}").as_str())).copied()
}

/// May this person call this route? (Then its guard.)
pub fn allowed(who: Option<&Who>, rule: Option<Rule>) -> Result<(), Fail> {
    if rule.is_some_and(|r| r.access == Access::Public) {
        return Ok(());
    }
    let Some(who) = who else { return Err(Fail::new(401, "sign in first")) };
    if let Some(u) = &who.user
        && u.status != users::Status::Approved
    {
        return if rule.is_some_and(|r| r.pending) { Ok(()) } else { Err(Fail::new(403, "waiting for approval")) };
    }
    if who.is_admin() || rule.is_some_and(|r| r.access == Access::User) { Ok(()) } else { Err(Fail::new(403, "admins only")) }
}

fn not_yours() -> Fail {
    Fail::new(403, "not your session")
}

/// Is this session this person's? Everything is an admin's.
pub fn owns(app: &App, who: &Who, session: Option<&str>) -> bool {
    who.is_admin() || session.is_some_and(|s| sessions::origin::owner_of(app, s).as_deref() == Some(who.login.as_str()))
}

/// A person's turn id lives in their own namespace, so nobody can claim or stop another person's.
fn user_turn_id(who: &Who, id: &str) -> String {
    format!("u:{}:{}", who.id, id.chars().take(40).collect::<String>())
}

/// The rule's check for a person with role user. It may narrow the request in place.
pub fn guard(app: &Arc<App>, g: Guard, who: &Who, input: &mut Input) -> Result<(), Fail> {
    let own_param = |input: &Input| {
        let id = input.params.get("id").and_then(Value::as_str);
        if owns(app, who, id) { Ok(()) } else { Err(not_yours()) }
    };
    match g {
        Guard::None => Ok(()),
        Guard::OwnSession => own_param(input),
        Guard::OwnSessionNoScreen => {
            own_param(input)?;
            input.query.insert("lines".into(), json!(0));
            Ok(())
        }
        Guard::WholeList => {
            // the filter cuts to what they asked for; the handler reads all, or their rows could be cut away before
            input.query.insert("limit".into(), json!(5000));
            Ok(())
        }
        Guard::ApprovalsOf => match input.query.get("session").and_then(Value::as_str) {
            Some(s) if !s.is_empty() && !owns(app, who, Some(s)) => Err(not_yours()),
            _ => Ok(()),
        },
        Guard::Approval => {
            let id = input.params.get("id").and_then(Value::as_str).unwrap_or_default();
            let card = chat::approvals::card(app, id);
            if !owns(app, who, card.as_ref().and_then(|c| c.session.as_deref())) {
                return Err(Fail::new(403, "not your session's card"));
            }
            if card.is_none_or(|c| c.admin_only) { Err(Fail::new(403, "an admin answers this one")) } else { Ok(()) }
        }
        Guard::Stop => {
            let Some(b) = input.body.as_object_mut() else { return Ok(()) };
            if let Some(t) = b.get("turnId").and_then(Value::as_str).filter(|t| !t.is_empty()).map(|t| user_turn_id(who, t)) {
                b.insert("turnId".into(), json!(t));
            }
            match b.get("sessionId").and_then(Value::as_str) {
                Some(s) if !s.is_empty() && !owns(app, who, Some(s)) => Err(not_yours()),
                _ => Ok(()),
            }
        }
        Guard::Turn => {
            let mut b = input.body.as_object().cloned().unwrap_or_default();
            let text = |b: &Map<String, Value>, k: &str| b.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
            if let Some(s) = text(&b, "sessionId") {
                if !owns(app, who, Some(&s)) {
                    return Err(not_yours());
                }
                // a continued chat runs where it started, with the bot it started with: never what the client says; and
                // only in the person's own folder
                let at = sessions::origin::owned_where(app, &s).filter(|w| w.cwd.contains("/.purrbot-users/"));
                let Some(at) = at else { return Err(Fail::new(403, "this chat has no recorded bot: start a new chat")) };
                b.insert("cwd".into(), json!(at.cwd));
                b.insert("workspace".into(), json!(at.ws));
                b.insert("bot".into(), json!(at.bot));
            } else {
                let bot = text(&b, "workspace").zip(text(&b, "bot")).and_then(|(ws, bot)| workspaces::store::bot(app, &ws, &bot));
                let Some(bot) = bot else { return Err(Fail::new(403, "start a chat with one of the team's bots (workspace + bot)")) };
                // the person's own folder inside the bot's: their writes never become the bot's files
                b.insert("cwd".into(), json!(chat::fence::user_scratch(&bot.cwd, &who.login)?));
            }
            // a message that starts with "/" is text, never a command of the engine
            if let Some(p) = text(&b, "prompt").filter(|p| p.trim_start().starts_with('/')) {
                b.insert("prompt".into(), json!(format!("\u{200b}{p}")));
            }
            // credentials, flags, engine and debug of a turn are the admin's
            for k in ["auth", "args", "engine", "debug"] {
                b.remove(k);
            }
            // and so is the mode: the admin's choice for all users (Settings > People), never the person's own
            b.insert("permissionMode".into(), json!(workspaces::config::user_permission(app)));
            b.insert("origin".into(), json!("human"));
            if let Some(t) = text(&b, "turnId") {
                b.insert("turnId".into(), json!(user_turn_id(who, &t)));
            }
            input.body = Value::Object(b);
            Ok(())
        }
    }
}

/// What a person with role user sees of an answer. `asked` is the limit of their own request.
pub fn filter(app: &App, f: Filter, who: &Who, v: Value, asked: Option<usize>) -> Value {
    let own_by = |v: Value, key: &str| match v {
        Value::Array(a) => {
            Value::Array(a.into_iter().filter(|x| owns(app, who, if key.is_empty() { x.as_str() } else { x[key].as_str() })).collect())
        }
        other => other,
    };
    let cut = |v: Value, n: usize| match v {
        Value::Array(mut a) => {
            a.truncate(asked.filter(|n| *n > 0).unwrap_or(n));
            Value::Array(a)
        }
        other => other,
    };
    // a team bot as a person sees it: who it is and where, not its keys, soul, sessions or Discord body
    const HIDE: [&str; 7] = ["soul", "token", "tokenRef", "stateDir", "mainSession", "session", "discord"];
    match (f, v) {
        (Filter::None, v) => v,
        (Filter::OwnIds, v) => own_by(v, ""),
        (Filter::OwnBySession, v) => own_by(v, "session"),
        (Filter::OwnSessions, v) => cut(own_by(v, "sessionId"), 50),
        (Filter::OwnTable, Value::Object(mut o)) => {
            if let Some(rows) = o.remove("rows") {
                o.insert("rows".into(), cut(own_by(rows, "sessionId"), 1000));
            }
            Value::Object(o)
        }
        // also the ones an admin answers (`forAdmin`): who comes back to a chat that waits is told what for. The Bun server
        // left those out, and the page said "Working" for as long as nobody answered
        (Filter::OwnCards, v) => own_by(v, "session"),
        (Filter::HealthOfTranscript, Value::Object(mut o)) => {
            // a check read from the screen or from herdr names the pane, which is the admin's: only what the transcript
            // says stays, and the level follows
            for k in ["screen", "pane", "hsession", "status"] {
                o.remove(k);
            }
            let checks: Vec<Value> = o
                .get("checks")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter(|c| c["from"] == "transcript").cloned().collect())
                .unwrap_or_default();
            let level = ["bad", "warn"].into_iter().find(|l| checks.iter().any(|c| c["level"] == *l)).unwrap_or("ok");
            o.insert("level".into(), json!(level));
            o.insert("checks".into(), json!(checks));
            Value::Object(o)
        }
        (Filter::CleanWorkspace, Value::Object(mut o)) => {
            if let Some(Value::Array(bots)) = o.get_mut("bots") {
                for b in bots.iter_mut().filter_map(Value::as_object_mut) {
                    b.retain(|k, _| !HIDE.contains(&k.as_str()));
                }
            }
            Value::Object(o)
        }
        (Filter::CleanInfo, v) => json!({
            "host": v["host"], "port": v["port"], "machine": v["machine"], "version": v["version"], "sites": v["sites"], "claude": "",
            "claudeVersion": v["claudeVersion"], "configFile": "", "charter": null, "uploads": null, "gateway": null, "terminals": []
        }),
        (_, v) => v,
    }
}

/// The table as GET /api/roles shows it, for the routes this server really has and what answers where there is none.
pub fn table(routes: impl IntoIterator<Item = String>) -> Value {
    let mut keys: Vec<String> = routes.into_iter().chain(["* /*".into(), "* /api/*".into()]).collect();
    keys.sort_by_cached_key(|k| {
        let (method, path) = k.split_once(' ').unwrap_or_default();
        let nth = ["GET", "POST", "PUT", "DELETE"].iter().position(|m| *m == method);
        (path.to_string(), nth, method.to_string())
    });
    keys.dedup();
    let rule = |k: &str| k.split_once(' ').and_then(|(m, p)| rule_for(m, p));
    let rows: Vec<Value> = keys
        .iter()
        .map(|k| {
            let r = rule(k);
            json!({
                "route": k,
                "role": match r.map(|r| r.access) { Some(Access::Public) => "public", Some(Access::User) => "user", _ => "admin" },
                "why": r.map(|r| r.why).unwrap_or("not classified: admins only"),
                "guard": r.is_some_and(|r| r.guard != Guard::None),
                "filter": r.is_some_and(|r| r.filter != Filter::None),
            })
        })
        .collect();
    let left: Vec<&String> = keys.iter().filter(|k| rule(k).is_none()).collect();
    json!({ "routes": rows, "unclassified": left })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::who::{How, Role};

    fn person(role: Role) -> Who {
        Who { id: "u1".into(), login: "ann".into(), name: "Ann".into(), role, how: How::Session, ..Who::local() }
    }

    #[test]
    fn deny_by_default() {
        let user = person(Role::User);
        assert_eq!(allowed(Some(&user), None).unwrap_err().message, "admins only");
        assert!(allowed(Some(&person(Role::Admin)), None).is_ok());
        assert_eq!(allowed(None, rule_for("GET", "/api/config")).unwrap_err().status.as_u16(), 401);
        assert!(allowed(None, rule_for("POST", "/api/auth/login")).is_ok());
        assert!(allowed(Some(&user), rule_for("GET", "/api/me")).is_ok());
        assert!(allowed(Some(&user), rule_for("PUT", "/api/config")).is_err());
    }

    #[test]
    fn head_follows_get_and_stars_match_any_method() {
        assert_eq!(rule_for("HEAD", "/api/info").unwrap().access, Access::User);
        assert_eq!(rule_for("POST", "/mcp").unwrap().access, Access::User);
        assert_eq!(rule_for("PUT", "/api/workspaces/:ws/:what").unwrap().access, Access::Admin);
        // a team whose id is one of the route's own words is a team like any other
        for w in ["new", "import", "check"] {
            let of = |m: &str| rule_for(m, &format!("/api/workspaces/{w}")).unwrap();
            assert_eq!((of("GET").access, of("GET").filter), (Access::User, Filter::CleanWorkspace));
            assert_eq!((of("POST").access, of("DELETE").access), (Access::Admin, Access::Admin));
        }
    }

    #[test]
    fn every_route_of_the_bun_server_has_a_rule() {
        let left: Vec<&str> = crate::http::schema::known()
            .filter(|k| k.split_once(' ').is_some_and(|(m, p)| rule_for(if m == "ALL" { "*" } else { m }, p).is_none()))
            .collect();
        assert_eq!(left, ["GET /api/roles"].iter().filter(|_| false).copied().collect::<Vec<&str>>(), "unclassified routes");
    }
}

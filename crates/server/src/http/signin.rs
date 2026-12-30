//! Sign-in modes: which ways in are open on this server.
//!
//!   - `owner`       this computer, a paired device, the tailnet owner (and `PURRBOT_TAILNET_USERS`). No sign-in form;
//!     people's sign-in cookies, API tokens and other tailnet logins are refused.
//!   - `nopassword`  and sign-in plugins (Google), passkeys, other tailnet logins, API tokens. No password, no invite link.
//!   - `everything`  and name and password, invite links. The default.
//!
//! The owner's doors (this computer, the pairing token, the tailnet owner) are open in every mode, so the machine itself
//! can always switch back. `PURRBOT_SIGNIN=<mode>` where the server starts wins over config.json, and then the mode cannot
//! be changed from Settings.
//!
//! A sign-in plugin only proves who somebody is (`routes::signin`). Who is an admin is decided here and in
//! `users::of_identity`: an e-mail on the admin list below, never the plugin.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;

use super::{Fail, How, Who};
use crate::App;
use crate::host::manager::{self, SigninButton};
use crate::host::manifest::SigninKind;
use crate::http::who::SessionHow;
use crate::workspaces::config::{self, SigninConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Owner,
    NoPassword,
    Everything,
}

/// A way in that a mode may close. The owner's doors are not ways: no mode closes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Password,
    Invite,
    Passkey,
    Signin,
    Tailnet,
    Token,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Owner, Self::NoPassword, Self::Everything];
    pub fn name(self) -> &'static str {
        ["owner", "nopassword", "everything"][self as usize]
    }
    pub fn words(self) -> &'static str {
        ["owner only", "no password", "everything"][self as usize]
    }
    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
    pub fn ways(self) -> &'static [Way] {
        use Way::*;
        match self {
            Self::Owner => &[],
            Self::NoPassword => &[Passkey, Signin, Tailnet, Token],
            Self::Everything => &[Password, Invite, Passkey, Signin, Tailnet, Token],
        }
    }
    pub fn opens(self, w: Way) -> bool {
        self.ways().contains(&w)
    }
}
impl Way {
    pub fn name(self) -> &'static str {
        ["password", "invite", "passkey", "signin", "tailnet", "token"][self as usize]
    }
    pub fn words(self) -> &'static str {
        ["name and password", "invite links", "passkeys", "sign-in plugins (Google)", "tailnet logins", "API tokens"][self as usize]
    }
}

/// `PURRBOT_SIGNIN`, when it names a mode. (A wrong value is said once, at the start: [`warn`].)
pub fn env_mode(app: &App) -> Option<Mode> {
    Mode::of(app.settings.signin.as_deref()?)
}
pub fn warn(app: &App) {
    if let Some(v) = app.settings.signin.as_deref().filter(|v| Mode::of(v).is_none()) {
        eprintln!("PURRBOT_SIGNIN={v} is not a sign-in mode ({}): ignored", Mode::ALL.map(Mode::name).join(", "));
    }
}
/// The mode config.json names.
pub fn config_mode(app: &App) -> Option<Mode> {
    Mode::of(&config::read(app).signin?.mode?)
}
pub fn mode(app: &App) -> Mode {
    env_mode(app).or_else(|| config_mode(app)).unwrap_or(Mode::Everything)
}
pub fn open(app: &App, w: Way) -> bool {
    mode(app).opens(w)
}
/// The words for a way that is closed.
pub fn closed(app: &App, w: Way) -> String {
    format!("{}: off on this purrclaws (sign-in: {})", w.words(), mode(app).words())
}

pub fn is_email(s: &str) -> bool {
    static EMAIL: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"^[^\s@<>"]{1,100}@[^\s@<>"]{1,100}\.[^\s@<>".]{1,40}$"#).ok());
    EMAIL.as_ref().is_some_and(|r| r.is_match(s))
}
/// The e-mails a sign-in plugin makes admin.
pub fn admins(app: &App) -> Vec<String> {
    let all = config::read(app).signin.and_then(|s| s.admins).unwrap_or_default();
    all.iter().filter(|e| is_email(e)).map(|e| e.to_lowercase()).collect()
}

/// The way a request came in; `None` for the owner's doors.
pub fn way_of(who: &Who) -> Option<Way> {
    match who.how {
        How::Local | How::Pair | How::Pass => None,
        How::Tailnet => who.user.as_ref().map(|_| Way::Tailnet), // nobody of users.json: the owner
        How::Token => Some(Way::Token),
        How::Session => Some(of_session(who.session.unwrap_or(SessionHow::Password))),
    }
}
pub fn of_session(how: SessionHow) -> Way {
    match how {
        SessionHow::Password => Way::Password,
        SessionHow::Passkey => Way::Passkey,
        SessionHow::Invite => Way::Invite,
        SessionHow::Signin => Way::Signin,
    }
}

/// Settings or the CLI: change the mode, the admin list, or both. Refused when `PURRBOT_SIGNIN` fixes the mode, or when the
/// new mode closes the way the caller came in by: they would lock themselves out of this page.
pub fn set(app: &App, mode: Option<&str>, admins: Option<&[String]>, who: &Who) -> Result<(), Fail> {
    let mut next = SigninConfig::default();
    if let Some(m) = mode {
        let to = Mode::of(m).ok_or_else(|| Fail::bad(format!("a sign-in mode is {}", Mode::ALL.map(Mode::name).join(", "))))?;
        if let Some(env) = env_mode(app).filter(|e| *e != to) {
            return Err(Fail::conflict(format!("PURRBOT_SIGNIN={} is set where purrclaws starts: change it there", env.name())));
        }
        if let Some(way) = way_of(who).filter(|w| !to.opens(*w)) {
            return Err(Fail::conflict(format!(
                "{} closes {}, the way you came in: you would be locked out. Switch it from this computer (purrbot signin mode {}), a paired device or the tailnet owner's login.",
                to.words(),
                way.words(),
                to.name()
            )));
        }
        next.mode = Some(to.name().into());
    }
    if let Some(list) = admins {
        if list.len() > 50 {
            return Err(Fail::bad("admins is a list of at most 50 e-mails"));
        }
        let mut all: Vec<String> = vec![];
        for e in list.iter().map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()) {
            if !all.contains(&e) {
                all.push(e);
            }
        }
        if let Some(bad) = all.iter().find(|e| !is_email(e)) {
            return Err(Fail::bad(format!("not an e-mail: {bad}")));
        }
        next.admins = Some(all);
    }
    config::set_signin(app, next).map(drop)
}

/// A sign-in plugin that is installed, on or off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub label: String,
    pub provider: String,
    /// a front proxy names the person; else the browser goes to the provider and back
    pub proxy: bool,
    pub on: bool,
}

/// What signing in asks of the plugin host. The host answers for itself; a test puts its own provider here.
#[async_trait]
pub trait Outside: Send + Sync {
    /// the buttons of the sign-in page: redirect plugins that are on and ready
    fn buttons(&self, app: &App) -> Vec<SigninButton>;
    /// every sign-in plugin there is
    fn installed(&self, app: &App) -> Vec<Installed>;
    /// the proxy sign-in providers that are on
    fn proxies(&self, app: &App) -> Vec<String>;
    async fn call(&self, app: &Arc<App>, plugin: &str, method: &str, params: Value, wait: Duration) -> Result<Value, Fail>;
}
struct Host;
#[async_trait]
impl Outside for Host {
    fn buttons(&self, app: &App) -> Vec<SigninButton> {
        app.plugins.signin_buttons()
    }
    fn installed(&self, app: &App) -> Vec<Installed> {
        let switches = config::read(app).plugins.unwrap_or_default();
        let of = |f: manager::Found| {
            let on = manager::is_on(&f, switches.get(&f.manifest.id));
            let s = f.manifest.signin?;
            let proxy = s.kind == SigninKind::Proxy;
            Some(Installed { id: f.manifest.id, name: f.manifest.name, label: s.label, provider: s.provider, proxy, on })
        };
        manager::discover(app).into_iter().filter_map(of).collect()
    }
    fn proxies(&self, app: &App) -> Vec<String> {
        app.plugins.proxy_providers()
    }
    async fn call(&self, app: &Arc<App>, plugin: &str, method: &str, params: Value, wait: Duration) -> Result<Value, Fail> {
        // nobody is signed in yet, so the plugin is told of nobody
        manager::call(app, plugin, method, params, None, wait).await
    }
}

/// What the routes of sign-in plugins keep in memory.
#[derive(Default)]
pub struct State {
    pub flows: Mutex<indexmap::IndexMap<String, crate::routes::signin::Flow>>,
    stand_in: std::sync::OnceLock<Arc<dyn Outside>>,
}
impl State {
    /// For a test: a provider of its own in place of the plugin host.
    pub fn stand_in(&self, o: Arc<dyn Outside>) {
        let _ = self.stand_in.set(o);
    }
}
pub fn outside(app: &App) -> Arc<dyn Outside> {
    app.people.signin.stand_in.get().cloned().unwrap_or_else(|| Arc::new(Host))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::users::{self, User};

    fn local() -> Who {
        Who::local()
    }
    fn person(how: How, session: Option<SessionHow>) -> Who {
        let u: User = serde_json::from_value(serde_json::json!({ "id": "u_1", "login": "nat@example.com", "name": "Nat", "role": "admin", "status": "approved", "via": "invite", "createdAt": 1 })).unwrap();
        u.as_who(how, session)
    }
    fn app(signin: Option<&str>) -> (Arc<App>, crate::tempdir::Dir) {
        let d = crate::tempdir::Dir::new();
        let mut s = crate::Settings::for_test(d.path());
        s.signin = signin.map(String::from);
        (App::for_test_with(s), d)
    }

    #[test]
    fn everything_by_default_then_config_then_the_environment() {
        let (a, _d) = app(None);
        assert_eq!(mode(&a), Mode::Everything);
        set(&a, Some("nopassword"), None, &local()).unwrap();
        assert_eq!(mode(&a), Mode::NoPassword);
        let (a, _d) = app(Some("owner"));
        config::set_signin(&a, SigninConfig { mode: Some("nopassword".into()), admins: None }).unwrap();
        assert_eq!(mode(&a), Mode::Owner);
        let (a, _d) = app(Some("nopass"));
        config::set_signin(&a, SigninConfig { mode: Some("nopassword".into()), admins: None }).unwrap();
        assert_eq!((env_mode(&a), mode(&a)), (None, Mode::NoPassword), "a wrong value is ignored");
    }

    #[test]
    fn which_ways_each_mode_leaves_open() {
        let names = |m: Mode| m.ways().iter().map(|w| w.name()).collect::<Vec<_>>();
        assert_eq!(names(Mode::Everything).len(), 6);
        assert_eq!(names(Mode::NoPassword), ["passkey", "signin", "tailnet", "token"]);
        assert!(names(Mode::Owner).is_empty());
    }

    #[test]
    fn the_owners_doors_are_no_way() {
        assert_eq!(way_of(&local()), None);
        assert_eq!(way_of(&Who { how: How::Pair, ..local() }), None);
        assert_eq!(way_of(&Who { how: How::Tailnet, ..local() }), None);
        assert_eq!(way_of(&person(How::Tailnet, None)), Some(Way::Tailnet));
        assert_eq!(way_of(&person(How::Token, None)), Some(Way::Token));
        assert_eq!(way_of(&person(How::Session, Some(SessionHow::Signin))), Some(Way::Signin));
        assert_eq!(way_of(&person(How::Session, None)), Some(Way::Password));
    }

    #[test]
    fn nobody_locks_themselves_out_and_this_computer_always_may() {
        let (a, _d) = app(None);
        let by = |h| person(How::Session, Some(h));
        for (m, h) in [("nopassword", SessionHow::Password), ("owner", SessionHow::Signin), ("nopassword", SessionHow::Invite)] {
            let e = set(&a, Some(m), None, &by(h)).unwrap_err();
            assert!(e.status.as_u16() == 409 && e.message.contains("locked out"), "{e}");
        }
        set(&a, Some("nopassword"), None, &by(SessionHow::Signin)).unwrap();
        for m in ["owner", "everything"] {
            set(&a, Some(m), None, &local()).unwrap();
            assert_eq!(mode(&a).name(), m);
        }
    }

    #[test]
    fn the_environment_fixes_the_mode_but_not_the_admin_list() {
        let (a, _d) = app(Some("nopassword"));
        let e = set(&a, Some("everything"), None, &local()).unwrap_err();
        assert!(e.message.contains("PURRBOT_SIGNIN=nopassword"), "{e}");
        set(&a, None, Some(&["Nat@Example.com".into(), " nat@example.com ".into(), "".into()]), &local()).unwrap();
        assert_eq!(admins(&a), ["nat@example.com"]);
        assert_eq!(set(&a, None, Some(&["not an email".into()]), &local()).unwrap_err().message, "not an e-mail: not an email");
        // Settings' own Save keeps it
        config::write(&a, &serde_json::json!({ "defaultArgs": "--effort high" })).unwrap();
        assert_eq!(admins(&a), ["nat@example.com"]);
    }

    #[test]
    fn who_a_plugins_answer_is() {
        let (a, _d) = app(None);
        let google = |email: &str, subject: &str| users::Identity {
            provider: "google".into(),
            subject: subject.into(),
            email: email.into(),
            name: None,
        };
        let boss = ["nat@example.com".to_string()];
        let nat = users::of_identity(&a, &google("Nat@Example.com", "s1"), &boss).unwrap();
        assert_eq!(
            (nat.login.as_str(), nat.role, nat.status, nat.via.as_str()),
            ("nat@example.com", users_role(true), users::Status::Approved, "signin")
        );
        // somebody new waits, and comes back as the same person
        let mai = users::of_identity(&a, &google("mai@example.com", "s2"), &boss).unwrap();
        assert_eq!((mai.role, mai.status, mai.name.as_str()), (users_role(false), users::Status::Pending, "mai"));
        assert_eq!(
            users::of_identity(&a, &google("other@example.com", "s2"), &boss).unwrap().id,
            mai.id,
            "the account counts, not the e-mail"
        );
        // the list lets in somebody who still waits; a blocked person stays blocked
        let on = ["mai@example.com".to_string()];
        let mai = users::of_identity(&a, &google("mai@example.com", "s2"), &on).unwrap();
        assert_eq!((mai.role, mai.status), (users_role(true), users::Status::Approved));
        users::update(&a, |all| {
            all.iter_mut().find(|u| u.id == mai.id).unwrap().status = users::Status::Blocked;
            Ok(())
        })
        .unwrap();
        assert_eq!(users::of_identity(&a, &google("mai@example.com", "s2"), &on).unwrap().status, users::Status::Blocked);
        // linked once: another account with the same e-mail is refused
        let e = users::of_identity(&a, &google("mai@example.com", "s3"), &on).unwrap_err();
        assert_eq!(
            (e.status.as_u16(), e.message.as_str()),
            (403, "mai@example.com is linked to another google account on this purrclaws: ask the admin")
        );
        // at most 50 wait; the admin list still gets in
        for i in 0..users::MAX_PENDING {
            users::of_identity(&a, &google(&format!("p{i}@example.com"), &format!("p{i}")), &[]).unwrap();
        }
        assert_eq!(users::of_identity(&a, &google("late@example.com", "late"), &[]).unwrap_err().status.as_u16(), 429);
        assert!(users::of_identity(&a, &google("boss@example.com", "boss"), &["boss@example.com".into()]).unwrap().is_approved());
    }
    fn users_role(admin: bool) -> crate::http::Role {
        if admin { crate::http::Role::Admin } else { crate::http::Role::User }
    }
}

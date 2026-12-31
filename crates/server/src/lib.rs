//! purrclaws' server: the web app's API in Rust.
//!
//! - [`http`]: who asks, what a request must look like, and the shell around every route
//! - [`routes`]: the routes, one file per group
//! - [`chat`]: turns, permission cards, the fence around a person who is not an admin
//! - [`engines`]: what runs a turn: thClaws inside this program, omp through its own SDK
//! - [`command`]: `purrclaws ask …`, the command line in `bin/`
//! - [`sessions`], [`workspaces`], [`herdr`], [`host`], [`brain`], [`hub`]: what the routes work on
//! - [`core::den`], [`http::pass`], [`owner`]: the fence between this server and the commands of its agents
//!
//! Every function that needs the server takes `&App`. Files are the truth (the same ones the Bun server used); what is in
//! memory is a cache or belongs to a running turn.

pub mod brain;
pub mod chat;
pub mod command;
pub mod core;
pub mod engines;
pub mod herdr;
pub mod host;
pub mod http;
pub mod hub;
pub mod owner;
pub mod routes;
pub mod sessions;
pub mod settings;
#[doc(hidden)]
pub mod testing;
pub mod workspaces;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::Router;
use axum::serve::{ListenerExt, TapIo};
pub use settings::Settings;
use tokio::net::{TcpListener, TcpStream};

/// package.json's version: what the page, the CLI and /api/info compare.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The running server.
pub struct App {
    pub settings: Settings,
    /// the port it really listens on (settings may say 0: any free one)
    port: AtomicU16,
    pub bus: core::bus::Bus,
    pub log: core::debug::Log,
    pub env: core::env::Env,
    saving: Mutex<()>,
    pub stats: http::shell::Stats,
    pub engines: engines::Engines,
    /// who may ask the model through this server ([`http::model`])
    pub tickets: Arc<engines::tickets::Tickets>,
    /// what the model services of Settings said they offer
    pub services: engines::services::Lists,
    pub chat: chat::Chat,
    pub origins: sessions::origin::Origins,
    pub transcripts: sessions::transcripts::Transcripts,
    pub sessions: sessions::Sessions,
    pub lives: sessions::live::Lives,
    pub panes: herdr::panes::Panes,
    pub herdr: herdr::State,
    pub terminals: herdr::terminals::Terminals,
    pub plugins: host::manager::Plugins,
    pub hub: hub::State,
    pub people: http::users::People,
    /// what the programs this server starts may ask it
    pub passes: http::pass::Passes,
    pub tailnet: http::tailnet::Tailnet,
    pub refused: http::audit::Refused,
    pub crowd: http::crowd::Crowd,
    pub teams: workspaces::teams::Teams,
    pub brains: brain::Brains,
    pub repos: workspaces::repos::Repos,
    pub peers: http::peers::Peers,
    /// cancelled when the server stops: what never ends by itself (event streams, watchers) ends then
    pub closing: purr_engine::CancellationToken,
    pub rooms: workspaces::rooms::Rooms,
}

impl App {
    pub fn new(settings: Settings) -> Arc<Self> {
        core::files::enough_open_files();
        let port = AtomicU16::new(settings.port);
        let chat = chat::Chat::new(settings.data("locks"));
        let panes = herdr::panes::Panes::new(&settings);
        let app = Arc::new(Self {
            settings,
            port,
            bus: Default::default(),
            log: Default::default(),
            env: Default::default(),
            saving: Default::default(),
            stats: Default::default(),
            engines: Default::default(),
            tickets: Default::default(),
            services: Default::default(),
            chat,
            origins: Default::default(),
            transcripts: Default::default(),
            sessions: Default::default(),
            lives: Default::default(),
            panes,
            herdr: Default::default(),
            terminals: Default::default(),
            plugins: Default::default(),
            hub: Default::default(),
            people: Default::default(),
            passes: Default::default(),
            tailnet: Default::default(),
            refused: Default::default(),
            crowd: Default::default(),
            teams: Default::default(),
            brains: Default::default(),
            repos: Default::default(),
            peers: Default::default(),
            closing: Default::default(),
            rooms: Default::default(),
        });
        app.glm_key(); // known by heart from the first line on, so the log can mask it
        engines::install(&app);
        host::manager::install(&app);
        app
    }

    /// The GLM key, read now (a rotated key counts from the next turn on). `None`: no key was given.
    pub fn glm_key(&self) -> Option<core::secret::Secret> {
        let s = &self.settings;
        let key = if s.key_on_stdin() { s.glm_key.clone() } else { core::secret::Secret::from_file(&s.glm_key_file) };
        key.inspect(|k| self.log.hide(k.expose()))
    }

    /// Hold this while config.json or prefs.json is read, changed and written back: of two requests at once, neither undoes
    /// the other. Never over an await.
    pub fn saving(&self) -> MutexGuard<'_, ()> {
        self.saving.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    /// This server's own address, for programs it starts (a plugin).
    pub fn own_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port())
    }

    /// The address a browser on the computer itself opens, for links that people get. A container's port may be published
    /// under another number (`PURRCLAWS_PORT`); [`Self::own_url`] is for what runs beside this server.
    pub fn browser_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.settings.published_port.unwrap_or_else(|| self.port()))
    }

    /// An app on a fresh temporary folder with the scripted engine. The folder goes when the second value is dropped.
    pub fn for_test() -> (Arc<Self>, tempdir::Dir) {
        let d = tempdir::Dir::new();
        (Self::for_test_with(Settings::for_test(d.path())), d)
    }

    /// The same with settings of its own. It never asks the tailscaled of the machine the test runs on.
    pub fn for_test_with(settings: Settings) -> Arc<Self> {
        let socket = settings.home.join("tailscaled.sock");
        let app = Self::new(settings);
        app.env.set("TS_SOCKET", &socket.to_string_lossy());
        app
    }
}

/// A temporary folder for tests, without a dependency in the server itself.
pub mod tempdir {
    use std::path::{Path, PathBuf};

    pub struct Dir(PathBuf);
    impl Default for Dir {
        fn default() -> Self {
            Self::new()
        }
    }
    impl Dir {
        pub fn new() -> Self {
            let base = std::env::temp_dir();
            let base = std::fs::canonicalize(&base).unwrap_or(base);
            // the path of a socket has room for 104 bytes on a Mac, and its own temporary folder takes 57 of them
            let base = if base.as_os_str().len() > 45 { PathBuf::from("/tmp") } else { base };
            let id = uuid::Uuid::new_v4().simple().to_string();
            let p = base.join(format!("purr-{}", &id[..12]));
            std::fs::create_dir_all(&p).expect("a temporary folder");
            Self(std::fs::canonicalize(&p).unwrap_or(p))
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// The whole HTTP app: the routes, with the shell around them.
pub fn router(app: Arc<App>) -> Router {
    routes::all()
        .fallback(http::statics::fallback)
        .method_not_allowed_fallback(http::statics::fallback)
        .layer(axum::middleware::from_fn_with_state(app.clone(), http::shell::shell))
        .with_state(app.clone())
        // outside the shell: a program with a ticket asks there, no person
        .merge(http::model::routes(app))
}

/// A listener whose connections send every piece at once. Without this the second small piece of a stream (a word of the
/// model, an event for the page) waits until the other side confirmed the first: 40 ms, measured.
pub fn at_once(l: TcpListener) -> TapIo<TcpListener, fn(&mut TcpStream)> {
    l.tap_io(|c| drop(c.set_nodelay(true)))
}

/// How long the answers that run may take to end once the server is told to stop.
const LAST_WORDS: std::time::Duration = std::time::Duration::from_secs(5);

/// Connections that wait until they are taken. `TcpListener::bind` lets 128 wait: after a restart every open page comes back
/// in the same moment, and whoever finds the queue full tries again a second later.
const QUEUE: u32 = 1024;

async fn listen(address: &str) -> std::io::Result<tokio::net::TcpListener> {
    let mut why = std::io::Error::other("no such address");
    for a in tokio::net::lookup_host(address).await? {
        let s = if a.is_ipv4() { tokio::net::TcpSocket::new_v4()? } else { tokio::net::TcpSocket::new_v6()? };
        // as `bind` does it: a port whose last server has just ended is free
        #[cfg(unix)]
        s.set_reuseaddr(true)?;
        match s.bind(a).and_then(|()| s.listen(QUEUE)) {
            Ok(l) => return Ok(l),
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// Listen, say where, and serve until the program is told to stop.
pub async fn serve(settings: Settings) -> anyhow::Result<()> {
    let app = App::new(settings);
    http::signin::warn(&app);
    let address = format!("{}:{}", app.settings.host, app.settings.port);
    let listener = listen(&address).await.map_err(|e| {
        // `purrclaws` with no word starts a server: in the container that already runs one, that is what was typed
        let taken = e.kind() == std::io::ErrorKind::AddrInUse;
        let hint = if taken { ". A purrclaws that already runs has the port: `purrclaws help` lists the commands" } else { "" };
        anyhow::anyhow!("could not listen on {address}: {e}{hint}")
    })?;
    let at = listener.local_addr()?;
    app.port.store(at.port(), Ordering::Relaxed);
    app.chat.listens_on(at.port());
    // only now that the port is ours: a second server that could not start must not end the first one's tasks
    workspaces::rooms::settle(&app);
    workspaces::tasks::settle(&app);
    // the team that comes with the app, before the first answer: who asks earlier waits in the port's queue
    let team = app.clone();
    let lines = tokio::task::spawn_blocking(move || {
        let var = |k: &str| std::env::var(k).ok();
        workspaces::charter_start::start(&team, var("PURRBOT_CHARTER").as_deref(), var("PURRBOT_CHARTER_HOME").as_deref())
    });
    match lines.await {
        Ok(lines) => lines.iter().for_each(|l| println!("team charter: {l}")),
        // a server without its team is worth more than none
        Err(e) => eprintln!("team charter: not read, the reader broke: {e}"),
    }
    println!("purrclaws {VERSION} on http://{at}");
    app.tickets.read(&app);
    let at = app.clone();
    tokio::spawn(async move { at.tickets.clone().sweep(&at).await });
    owner::welcome(&app);
    sessions::watch::start(&app);
    workspaces::repos::warm(&app);
    core::handover::start(&app);
    sessions::keeper::start(&app);
    sessions::catch_up::start(&app);
    hub::start(&app);
    let service = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    // beside the requests: a plugin may ask this server something as it starts, and as it stops
    let running = app.clone();
    let plugins = tokio::spawn(async move {
        host::manager::apply(&running).await;
        running.closing.cancelled().await;
        host::manager::stop_all(&running).await;
    });
    let ending = app.clone();
    let stop = async move {
        stopped().await;
        ending.terminals.stop_all();
        ending.closing.cancel();
        // turns end cleanly: their transcripts are closed, and so are the streams somebody reads
        ending.chat.stop_all();
        brain::build::stop_all(&ending);
    };
    let closing = app.closing.clone();
    let late = async move {
        closing.cancelled().await;
        tokio::time::sleep(LAST_WORDS).await;
    };
    // a client that reads no more must not hold the server up
    tokio::select! {
        r = axum::serve(at_once(listener), service).with_graceful_shutdown(stop) => r?,
        _ = late => {}
    }
    app.chat.ended(std::time::Duration::from_secs(3)).await;
    // a plugin that does not go by itself is made to (6 s at most, counted from the stop)
    let _ = plugins.await;
    app.terminals.stopped().await;
    for e in app.engines.list() {
        e.close().await;
    }
    let at = app.clone();
    let _ = tokio::task::spawn_blocking(move || sessions::index::save(&at)).await;
    Ok(())
}

async fn stopped() {
    let int = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(t) => t,
            Err(_) => return drop(int.await),
        };
        tokio::select! { _ = int => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    drop(int.await);
}

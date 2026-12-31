//! Where this server listens and keeps its things: from the environment, read once at the start. Names are purrbot's
//! (`PURRBOT_*`), so its compose files, its CLI and its tests work with this server too. Everything a person can change
//! while it runs lives in config.json instead (`workspaces::config`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::core::den::DenPath;
use crate::core::secret::Secret;

#[derive(Debug, Clone)]
pub struct Settings {
    /// `PURRBOT_HOST`: loopback, always, on a computer; `0.0.0.0` only in a container
    pub host: String,
    /// `PURRBOT_PORT`; 0 picks a free one
    pub port: u16,
    /// `PURRBOT_MACHINE`, else the host's short name; lower case
    pub machine: String,
    /// the person's home folder (`HOME`)
    pub home: PathBuf,
    /// `PURRBOT_DATA_DIR`, else `~/.config/purrbot`: settings, people, keys, teams. In the container it is behind the fence
    /// (`core::den`): only `core::files` opens what is in it, and no program this server starts can
    pub data: PathBuf,
    /// `PURRCLAWS_OPEN_DIR`, else the data folder: what the programs this server starts keep themselves (omp's host, the
    /// plugins), and so every command of an agent can read and change. Nothing the server trusts belongs here
    pub open: PathBuf,
    /// this server has a folder that the commands of its agents cannot open: then nobody is its owner for coming from this
    /// computer (`http::identity`)
    pub fenced: bool,
    /// `PURRBOT_HOME`, else `~/.purrbot`: transcripts of the engines' sessions
    pub transcripts: PathBuf,
    /// `PURRBOT_UPLOADS`, else `~/.cache/purrbot/uploads`
    pub uploads: PathBuf,
    /// `PURRCLAWS_DIST`, else `dist` beside the program or in the working folder: the built web page
    pub dist: PathBuf,
    /// `PURRCLAWS_ROOT`, else the working folder: where `plugins/`, `charter/` and `package.json` are
    pub root: PathBuf,
    /// `PURRBOT_PLUGIN_DIRS` (a `:` list), else `plugins/` in the root (the library), then in the data folder
    pub plugin_dirs: Vec<PathBuf>,
    /// `PURRBOT_SITES`: other origins whose page may use this server (exact origins)
    pub sites: Vec<String>,
    /// `PURRBOT_PAIR_BASE`: the address other devices use, when it is not the one `tailscale serve` has for this port
    pub pair_base: Option<String>,
    /// `PURRBOT_TAILNET_USERS`: tailnet logins that are admins besides the owner of this machine's node; lower case
    pub tailnet_users: Vec<String>,
    /// `PURRBOT_SIGNIN`: the sign-in mode, fixed where the server starts (`http::signin`)
    pub signin: Option<String>,
    /// `PURRCLAWS_PROXIES`: addresses besides loopback a proxy of ours connects from, so its headers say who asks. Unsaid,
    /// in a container: the gateway, which is where the host's own `tailscale serve` comes from; `none` trusts nobody else
    pub proxies: Vec<String>,
    /// `PURRBOT_PEERS`: the purrbots of other machines, whose bots answer there (`https://<host>...`, no slash at the end)
    pub peers: Vec<String>,
    /// `PURRCLAWS_GLM_KEY_FILE`, else the compose secret, else `secrets/glm_key` in the root: the file with the model key
    pub glm_key_file: PathBuf,
    /// the model key itself, when `PURRCLAWS_GLM_KEY_FILE` is `-`: read from standard input once, at the start. Then it is in
    /// no file that a command of an agent could open. A new key needs a new start
    pub glm_key: Option<Secret>,
    /// the keys of the model services, by the name of the address each belongs to, when they came the same way
    pub keys: std::collections::BTreeMap<String, Secret>,
    /// Z.ai's address, for the calls this server passes on (`http::model`). Not from the environment: only a test changes it
    pub model_host: String,
    /// `ZAI_BASE_URL`, the name thClaws' own program reads: where GLM is asked, when that is not Z.ai's coding plan. Only
    /// https, or this computer: the key goes there with every call
    pub zai_base_url: Option<String>,
    /// `PURRCLAWS_OMP_BASE_URL`: the same for omp, which reads no `ZAI_BASE_URL`: one address for both of its ways to talk
    /// (`/v1/messages`, `/chat/completions`). Only from this server's environment: its `models.yml` lies where a command of
    /// an agent can write, and the key goes where this says
    pub omp_base_url: Option<String>,
    /// `PURRCLAWS_GLM_KEY_ON_HOST`: where that file is on the computer around the container, for what a chat says without a key
    pub glm_key_on_host: Option<String>,
    /// `PURRCLAWS_KEYS_ON_HOST`: the same for the folder with the keys of the model services
    pub keys_on_host: Option<String>,
    /// `PURRCLAWS_CONTAINER=1`, which the image sets. There no browser is ever "this computer" for the server, and the
    /// `tailscale` of the computer around it is out of sight. Listening on `0.0.0.0` alone says nothing of that: where
    /// others reach the port, any of them can send `Host: 127.0.0.1`.
    pub container: bool,
    /// `PURRCLAWS_PORT`: the port on the computer itself, when a container's is published under another one
    pub published_port: Option<u16>,
    /// `PURRCLAWS_FAKE_ENGINE=1`: the scripted engine for tests is in the list
    pub fake_engine: bool,
    /// thClaws and omp are in the list (not in a unit test)
    pub real_engines: bool,
    /// `PURRBOT_WATCH=0` and `PURRBOT_KEEPER=0` switch the background work off
    pub watch: bool,
    pub keeper: bool,
    /// How many times longer than usual whoever is asked may take: 1. More in a test, see [`Settings::limit`].
    pub slack: u32,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn list(name: &str) -> Vec<String> {
    var(name).unwrap_or_default().split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect()
}

/// The default gateway, when this is a container. Outside one that address is a router: whoever it lets in is a stranger.
fn container_gateway() -> Option<String> {
    let inside = ["/.dockerenv", "/run/.containerenv"].iter().any(|f| Path::new(f).exists());
    gateway_of(&std::fs::read_to_string("/proc/net/route").ok().filter(|_| inside)?)
}
// /proc/net/route: name, destination, gateway ... in hexadecimal, the first byte last
fn gateway_of(table: &str) -> Option<String> {
    let hex = table.lines().skip(1).map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|c| c.get(1) == Some(&"00000000"))?;
    let n = u32::from_str_radix(hex.get(2)?, 16).ok().filter(|n| *n != 0)?;
    Some(std::net::Ipv4Addr::from(n.swap_bytes()).to_string())
}

/// A comma list of addresses, without the slash at the end.
fn addresses(name: &str) -> Vec<String> {
    let all = std::env::var(name).unwrap_or_default();
    all.split(',').map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty()).collect()
}

/// An address the model key may go to, without the slash at the end.
fn model_address(text: &str) -> Option<String> {
    let url = reqwest::Url::parse(text).ok()?;
    let here = matches!(url.host_str()?, "localhost" | "127.0.0.1" | "[::1]");
    let clean = url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none();
    (clean && (url.scheme() == "https" || (url.scheme() == "http" && here))).then(|| text.trim_end_matches('/').to_string())
}

/// The key's file when nobody named one: where docker compose mounts it, else `secrets/glm_key` in the root, where the
/// README has a person put it. `/run` is not there at all on a Mac.
fn key_file(mounted: &Path, root: &Path) -> PathBuf {
    let own = root.join("secrets/glm_key");
    if !mounted.exists() && own.parent().is_some_and(Path::is_dir) { own } else { mounted.into() }
}

impl Settings {
    pub fn from_env() -> Self {
        let home = PathBuf::from(var("HOME").unwrap_or_else(|| "/".into()));
        let root = var("PURRCLAWS_ROOT").map(PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| ".".into());
        let beside =
            std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("dist"))).filter(|d| d.join("index.html").is_file());
        let machine = var("PURRBOT_MACHINE").unwrap_or_else(|| gethostname::gethostname().to_string_lossy().into_owned());
        let data = var("PURRBOT_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| home.join(".config/purrbot"));
        let plugin_dirs = var("PURRBOT_PLUGIN_DIRS")
            .map(|d| std::env::split_paths(&d).filter(|d| !d.as_os_str().is_empty()).collect())
            .unwrap_or_else(|| vec![root.join("plugins"), data.join("plugins")]);
        Self {
            host: var("PURRBOT_HOST").unwrap_or_else(|| "127.0.0.1".into()),
            port: var("PURRBOT_PORT").and_then(|p| p.parse().ok()).unwrap_or(4747),
            machine: machine.split('.').next().unwrap_or("local").to_lowercase(),
            open: var("PURRCLAWS_OPEN_DIR").map(PathBuf::from).unwrap_or_else(|| data.clone()),
            fenced: crate::core::den::is_on(),
            data,
            plugin_dirs: plugin_dirs.into_iter().map(|d| std::path::absolute(&d).unwrap_or(d)).collect(),
            transcripts: var("PURRBOT_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".purrbot")),
            uploads: var("PURRBOT_UPLOADS").map(PathBuf::from).unwrap_or_else(|| home.join(".cache/purrbot/uploads")),
            dist: var("PURRCLAWS_DIST").map(PathBuf::from).or(beside).unwrap_or_else(|| root.join("dist")),
            sites: addresses("PURRBOT_SITES"),
            peers: addresses("PURRBOT_PEERS"),
            pair_base: var("PURRBOT_PAIR_BASE").map(|b| b.trim_end_matches('/').to_string()).filter(|b| !b.is_empty()),
            tailnet_users: list("PURRBOT_TAILNET_USERS"),
            signin: var("PURRBOT_SIGNIN"),
            proxies: match var("PURRCLAWS_PROXIES") {
                Some(_) => list("PURRCLAWS_PROXIES"),
                None => container_gateway().into_iter().collect(),
            },
            glm_key_file: var("PURRCLAWS_GLM_KEY_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| key_file(Path::new("/run/secrets/glm_key"), &root)),
            glm_key: None,
            keys: Default::default(),
            model_host: crate::http::model::ZAI.into(),
            zai_base_url: var("ZAI_BASE_URL").and_then(|u| {
                let taken = model_address(&u);
                if taken.is_none() {
                    eprintln!("ZAI_BASE_URL is left out: the GLM key goes only to an https:// address, or to http://127.0.0.1");
                }
                taken
            }),
            omp_base_url: var("PURRCLAWS_OMP_BASE_URL").and_then(|u| {
                let taken = model_address(&u);
                if taken.is_none() {
                    eprintln!("PURRCLAWS_OMP_BASE_URL is left out: the GLM key goes only to an https:// address, or to http://127.0.0.1");
                }
                taken
            }),
            glm_key_on_host: var("PURRCLAWS_GLM_KEY_ON_HOST"),
            keys_on_host: var("PURRCLAWS_KEYS_ON_HOST"),
            container: var("PURRCLAWS_CONTAINER").as_deref() == Some("1"),
            published_port: var("PURRCLAWS_PORT").and_then(|p| p.parse().ok()),
            fake_engine: var("PURRCLAWS_FAKE_ENGINE").as_deref() == Some("1"),
            real_engines: true,
            watch: var("PURRBOT_WATCH").as_deref() != Some("0"),
            keeper: var("PURRBOT_KEEPER").as_deref() != Some("0"),
            slack: 1,
            root,
            home,
        }
    }

    /// Settings for a test: everything in `dir`, a free port, the scripted engine, no background work.
    pub fn for_test(dir: &Path) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 0,
            machine: "testbox".into(),
            home: dir.to_path_buf(),
            data: dir.join("data"),
            open: dir.join("open"),
            fenced: false,
            transcripts: dir.join("transcripts"),
            uploads: dir.join("uploads"),
            dist: dir.join("dist"),
            root: dir.join("root"),
            plugin_dirs: vec![dir.join("root/plugins"), dir.join("data/plugins")],
            sites: vec![],
            pair_base: None,
            tailnet_users: vec![],
            signin: None,
            proxies: vec![],
            peers: vec![],
            glm_key_file: dir.join("glm_key"),
            glm_key: None,
            keys: Default::default(),
            model_host: "http://127.0.0.1:9".into(), // nobody is there
            zai_base_url: None,
            omp_base_url: None,
            glm_key_on_host: None,
            keys_on_host: None,
            container: false,
            published_port: None,
            fake_engine: true,
            real_engines: false,
            watch: false,
            keeper: false,
            slack: 8,
        }
    }

    /// A limit for somebody who answers in milliseconds: herdr, an engine's list, another machine. In a test the one who is
    /// asked is played in this process, and when the machine stands still for five seconds nobody is to blame.
    pub fn limit(&self, usual: Duration) -> Duration {
        usual * self.slack
    }

    /// The key comes on standard input, not from a file.
    pub fn key_on_stdin(&self) -> bool {
        self.glm_key_file == Path::new("-")
    }

    /// The keys of the model services, one file each: beside the file with the GLM key.
    pub fn keys_dir(&self) -> PathBuf {
        self.glm_key_file.parent().unwrap_or(Path::new(".")).join("keys")
    }

    /// A file or folder of purrclaws' own data.
    pub fn data(&self, part: impl AsRef<Path>) -> DenPath {
        DenPath::folder(&self.data).join(part)
    }
    /// A file or folder that programs this server starts have to reach too.
    pub fn open(&self, part: impl AsRef<Path>) -> PathBuf {
        self.open.join(part)
    }

    /// A folder as a person types it: empty is home, `~` is home.
    pub fn expand(&self, dir: &str) -> PathBuf {
        let d = dir.trim();
        match d.strip_prefix('~') {
            _ if d.is_empty() => self.home.clone(),
            Some("") => self.home.clone(),
            Some(rest) => self.home.join(rest.trim_start_matches('/')),
            None => PathBuf::from(d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_as_people_type_them() {
        let s = Settings::for_test(Path::new("/home/ann"));
        assert_eq!(s.expand(""), Path::new("/home/ann"));
        assert_eq!(s.expand("~"), Path::new("/home/ann"));
        assert_eq!(s.expand("~/Code/x"), Path::new("/home/ann/Code/x"));
        assert_eq!(s.expand(" /srv/y "), Path::new("/srv/y"));
    }

    #[test]
    fn the_model_key_goes_out_encrypted_or_stays_here() {
        assert_eq!(model_address("https://api.z.ai/api/paas/v4/").as_deref(), Some("https://api.z.ai/api/paas/v4"));
        assert_eq!(model_address("http://127.0.0.1:8080/v4").as_deref(), Some("http://127.0.0.1:8080/v4"));
        for bad in ["http://api.z.ai/v4", "http://127.0.0.1.example.com", "https://me:pw@api.z.ai", "ftp://127.0.0.1", "api.z.ai", ""] {
            assert_eq!(model_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_key_without_a_container_is_where_the_readme_puts_it() {
        let d = crate::tempdir::Dir::new();
        let (mounted, root) = (d.path().join("run/glm_key"), d.path().join("purrclaws"));
        assert_eq!(key_file(&mounted, &root), mounted, "not a copy of our repository");
        std::fs::create_dir_all(root.join("secrets")).unwrap();
        assert_eq!(key_file(&mounted, &root), root.join("secrets/glm_key"), "also before it is there: the page says its name");
        std::fs::create_dir_all(d.path().join("run")).unwrap();
        std::fs::write(&mounted, "made up").unwrap();
        assert_eq!(key_file(&mounted, &root), mounted);
    }

    #[test]
    fn the_gateway_of_a_container() {
        let table = "Iface\tDestination\tGateway \tFlags\neth0\t000013AC\t00000000\t0001\neth0\t00000000\t010013AC\t0003\n";
        assert_eq!(gateway_of(table).as_deref(), Some("172.19.0.1"));
        assert_eq!(gateway_of("Iface\tDestination\tGateway\neth0\t00000000\t00000000\t0001\n"), None);
        assert_eq!(gateway_of(""), None);
    }
}

//! Where this server listens and keeps its things: from the environment, read once at the start. Names are purrbot's
//! (`PURRBOT_*`), so its compose files, its CLI and its tests work with this server too. Everything a person can change
//! while it runs lives in config.json instead (`workspaces::config`).

use std::path::{Path, PathBuf};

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
    /// `PURRBOT_DATA_DIR`, else `~/.config/purrbot`
    pub data: PathBuf,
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
    /// `PURRBOT_PEERS`: the purrbots of other machines, whose bots answer there (`https://<host>...`, no slash at the end)
    pub peers: Vec<String>,
    /// `PURRCLAWS_GLM_KEY_FILE`, else the compose secret: the file with the model key
    pub glm_key_file: PathBuf,
    /// `PURRCLAWS_FAKE_ENGINE=1`: the scripted engine for tests is in the list
    pub fake_engine: bool,
    /// thClaws and omp are in the list (not in a unit test)
    pub real_engines: bool,
    /// `PURRBOT_WATCH=0` and `PURRBOT_KEEPER=0` switch the background work off
    pub watch: bool,
    pub keeper: bool,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// A comma list of addresses, without the slash at the end.
fn addresses(name: &str) -> Vec<String> {
    let all = std::env::var(name).unwrap_or_default();
    all.split(',').map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty()).collect()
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
            data,
            plugin_dirs: plugin_dirs.into_iter().map(|d| std::path::absolute(&d).unwrap_or(d)).collect(),
            transcripts: var("PURRBOT_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".purrbot")),
            uploads: var("PURRBOT_UPLOADS").map(PathBuf::from).unwrap_or_else(|| home.join(".cache/purrbot/uploads")),
            dist: var("PURRCLAWS_DIST").map(PathBuf::from).or(beside).unwrap_or_else(|| root.join("dist")),
            sites: addresses("PURRBOT_SITES"),
            peers: addresses("PURRBOT_PEERS"),
            glm_key_file: PathBuf::from(var("PURRCLAWS_GLM_KEY_FILE").unwrap_or_else(|| "/run/secrets/glm_key".into())),
            fake_engine: var("PURRCLAWS_FAKE_ENGINE").as_deref() == Some("1"),
            real_engines: true,
            watch: var("PURRBOT_WATCH").as_deref() != Some("0"),
            keeper: var("PURRBOT_KEEPER").as_deref() != Some("0"),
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
            transcripts: dir.join("transcripts"),
            uploads: dir.join("uploads"),
            dist: dir.join("dist"),
            root: dir.join("root"),
            plugin_dirs: vec![dir.join("root/plugins"), dir.join("data/plugins")],
            sites: vec![],
            peers: vec![],
            glm_key_file: dir.join("glm_key"),
            fake_engine: true,
            real_engines: false,
            watch: false,
            keeper: false,
        }
    }

    /// A file or folder of purrclaws' own data.
    pub fn data(&self, part: impl AsRef<Path>) -> PathBuf {
        self.data.join(part)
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
}

//! Sessions: which there are, what was said in them, who started them, who writes them now, how they live between messages.
pub mod bot_memory;
pub mod fork;
pub mod health;
pub mod history;
pub mod home;
pub mod index;
pub mod keep;
pub mod names;
pub mod origin;
pub mod proof;
pub mod table;
pub mod timings;
pub mod transcripts;
pub mod uploads;
pub mod watch;
pub mod writer;

/// What is kept in memory about sessions. The files are the truth.
#[derive(Default)]
pub struct Sessions {
    pub index: index::Index,
    pub history: history::Loads,
}

/// The first `n` characters as the web page counts them (UTF-16 units), never half of one.
pub fn cut(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (at, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..at];
        }
    }
    s
}

#[cfg(test)]
pub(crate) mod testing {
    use std::io::Write;
    use std::path::{Path, PathBuf};

    use serde_json::{Value, json};

    use crate::App;

    pub fn user(uuid: &str, text: &str) -> Value {
        json!({ "type": "user", "uuid": uuid, "at": 2, "message": { "role": "user", "content": [{ "type": "text", "text": text }] } })
    }
    pub fn assistant(uuid: &str, text: &str) -> Value {
        json!({ "type": "assistant", "uuid": uuid, "at": 3, "message": { "role": "assistant", "model": "m/1", "content": [{ "type": "text", "text": text }] } })
    }
    pub fn add(file: &Path, lines: &[Value]) {
        let mut f = std::fs::OpenOptions::new().append(true).open(file).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }
    /// a transcript as a turn writes it
    pub fn transcript(app: &App, id: &str, cwd: &str, engine: &str, lines: &[Value]) -> PathBuf {
        let file = super::home::transcript(app, Path::new(cwd), id);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            format!("{}\n", json!({ "type": "engine-session", "engine": engine, "session": id, "cwd": cwd, "at": 1000 })),
        )
        .unwrap();
        add(&file, lines);
        file
    }
    pub fn age(file: &Path, ms: u64) {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms);
        std::fs::File::options().append(true).open(file).unwrap().set_modified(t).unwrap();
    }
    /// 11111111-2222-3333-4444-00000000000n
    pub fn id(n: u32) -> String {
        format!("11111111-2222-3333-4444-{n:012x}")
    }

    #[test]
    fn cut_counts_like_the_page_does() {
        assert_eq!((super::cut("สวัสดี", 3), super::cut("a😺b", 2), super::cut("a😺b", 3), super::cut("ab", 9)), ("สวั", "a", "a😺", "ab"));
    }
}

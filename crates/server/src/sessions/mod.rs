//! Sessions: which there are, what was said in them, who started them, who writes them now, how they live between messages.
pub mod answer;
pub mod bot_memory;
pub mod catch_up;
pub mod fork;
pub mod health;
pub mod history;
pub mod home;
pub mod index;
pub mod keep;
pub mod keeper;
pub mod live;
pub mod names;
pub mod origin;
pub mod proof;
pub mod table;
pub mod tail;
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

/// A line of a transcript. Two things that Bun writes and reads, and that serde_json refuses, must not cost the whole
/// message: half an emoji (JavaScript cuts a text between its two halves and writes `\ud83d`) and bytes that are no
/// UTF-8. Both become `U+FFFD`.
pub fn from_line<T: serde::de::DeserializeOwned>(line: &[u8]) -> Option<T> {
    match serde_json::from_slice(line) {
        Ok(v) => Some(v),
        Err(e) if e.is_syntax() => serde_json::from_str(&whole_letters(&String::from_utf8_lossy(line))).ok(),
        Err(_) => None,
    }
}

// JSON text with every `\uXXXX` that is half a letter replaced
fn whole_letters(json: &str) -> String {
    let unit = |s: &str| u16::from_str_radix(s.strip_prefix("\\u")?.get(..4)?, 16).ok();
    let (mut out, mut rest) = (String::with_capacity(json.len()), json);
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let n = match unit(rest) {
            Some(0xd800..=0xdbff) if rest.get(6..).and_then(unit).is_some_and(|u| (0xdc00..0xe000).contains(&u)) => 12,
            Some(0xd800..=0xdfff) => {
                out.push('\u{fffd}');
                rest = &rest[6..];
                continue;
            }
            Some(_) => 6,
            // the backslash and what it stands before
            None => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
        };
        out.push_str(&rest[..n]);
        rest = &rest[n..];
    }
    out + rest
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
    fn half_letters_are_replaced_and_whole_ones_stay() {
        let read = |s: &str| super::from_line::<String>(s.as_bytes());
        assert_eq!(read(r#""a \ud83d b""#).as_deref(), Some("a \u{fffd} b"));
        assert_eq!(read(r#""\ude00\ud83d\ude00\ud83d\n\\ud83d \u0e01""#).as_deref(), Some("\u{fffd}😀\u{fffd}\n\\ud83d ก"));
        assert_eq!(super::from_line::<String>(b"\"a\xffb\"").as_deref(), Some("a\u{fffd}b"));
        for no in ["", "\"", "\"\\", "\"\\u", "\"\\ud8", "\"\\ud83d", "\"\\uก", "{x}"] {
            assert_eq!(read(no), None, "{no}");
        }
    }

    #[test]
    fn cut_counts_like_the_page_does() {
        assert_eq!((super::cut("สวัสดี", 3), super::cut("a😺b", 2), super::cut("a😺b", 3), super::cut("ab", 9)), ("สวั", "a", "a😺", "ab"));
    }
}

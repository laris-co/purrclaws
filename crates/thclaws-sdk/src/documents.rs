//! Documents of an office program are zip files, and thClaws reads one whole into memory: 2.5 MB of .docx can be a gigabyte
//! of text, and a sheet with one number in its last corner a table of a hundred million cells. In a program for one
//! person that is their own problem; here it ends the turns of everybody. So a document is measured before it is read.

use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use regex::bytes::Regex;
use serde_json::Value;
use thclaws_core::Error;
use thclaws_core::sandbox::Sandbox;
use thclaws_core::tools::{Tool, req_str};

/// The file itself.
const FILE: u64 = 100 << 20;
/// The text in it, unpacked. Pictures and films do not count: they are not read.
const TEXT: u64 = 100 << 20;
/// The cells of a sheet, the empty ones between the first and the last included.
const CELLS: u64 = 5_000_000;

pub struct Measured(pub Arc<dyn Tool>);

#[async_trait]
impl Tool for Measured {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn description(&self) -> &'static str {
        self.0.description()
    }
    fn input_schema(&self) -> Value {
        self.0.input_schema()
    }
    fn parallelizable(&self) -> bool {
        self.0.parallelizable()
    }
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        let path = Sandbox::check(req_str(&input, "path")?)?;
        measure(&path, self.0.name() == "XlsxRead").map_err(|why| Error::Tool(format!("{} is not read: {why}", path.display())))?;
        self.0.call(input).await
    }
}

fn measure(path: &Path, table: bool) -> Result<(), String> {
    let mb = |n: u64| n >> 20;
    let kind = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if table && !matches!(kind.as_str(), "xlsx" | "xlsm" | "xls") {
        return Err("how large it becomes in memory cannot be told before; save it as .xlsx".into());
    }
    // a file that cannot be opened, or is no zip (an old .xls, which has at most 65,536 rows): the tool itself says so
    let Ok(file) = std::fs::File::open(path) else { return Ok(()) };
    if file.metadata().is_ok_and(|m| m.len() > FILE) {
        return Err(format!("it is larger than {} MB", mb(FILE)));
    }
    let Ok(mut zip) = zip::ZipArchive::new(BufReader::new(file)) else { return Ok(()) };
    let mut left = TEXT;
    for i in 0..zip.len() {
        let Ok(part) = zip.by_index(i) else { continue };
        // a table names its sheets as it likes; the others read parts with these names only
        if !table && !part.name().to_ascii_lowercase().ends_with(".xml") {
            continue;
        }
        // counted while it is unpacked: the size a zip gives for itself can be a lie
        let mut text = Vec::new();
        let _ = part.take(left + 1).read_to_end(&mut text);
        left = left.checked_sub(text.len() as u64).ok_or_else(|| format!("unpacked, its text is larger than {} MB", mb(TEXT)))?;
        if table && cells(&text) > CELLS {
            return Err(format!("a sheet in it spans more than {CELLS} cells, the empty ones included; delete the cells far away"));
        }
    }
    Ok(())
}

/// The table from the first cell to the last, as a reader makes it.
fn cells(sheet: &[u8]) -> u64 {
    static AT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"\br\s*=\s*["']([A-Za-z]{1,3})([0-9]{1,7})["']"#).ok());
    let Some(at) = AT.as_ref() else { return u64::MAX };
    let (mut low, mut high) = ((u64::MAX, u64::MAX), (0, 0));
    for c in at.captures_iter(sheet) {
        let col = c[1].iter().fold(0, |n, b| n * 26 + u64::from(b.to_ascii_uppercase() - b'A') + 1);
        let row = c[2].iter().fold(0, |n, b| n * 10 + u64::from(b - b'0'));
        low = (low.0.min(row), low.1.min(col));
        high = (high.0.max(row), high.1.max(col));
    }
    if low.0 > high.0 { 0 } else { (high.0 - low.0 + 1) * (high.1 - low.1 + 1) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn file(dir: &Path, name: &str, part: &str, text: &[u8]) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        z.start_file(part, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(text).unwrap();
        z.finish().unwrap();
        path
    }

    #[test]
    fn a_document_that_would_fill_the_memory_is_not_read() {
        let d = tempfile::tempdir().unwrap();
        let bomb = file(d.path(), "a.docx", "word/document.xml", &vec![b'a'; TEXT as usize + 1]);
        assert!(std::fs::metadata(&bomb).unwrap().len() < 1 << 20);
        assert!(measure(&bomb, false).unwrap_err().contains("larger than 100 MB"));
        let sheet = |far: &str| format!(r#"<sheetData><row r="1"><c r="A1"/></row><row><c s="1" r="{far}"><v>1</v></c></row></sheetData>"#);
        let of = |far: &str| measure(&file(d.path(), "b.xlsx", "xl/any.name", sheet(far).as_bytes()), true);
        assert!(of("CV90000").is_err(), "9,000,000 cells");
        assert!(of("Z100000").is_ok());
        assert!(measure(&d.path().join("c.ods"), true).unwrap_err().contains("save it as .xlsx"));
        // a film in a presentation is not read, so it may be large
        assert!(measure(&file(d.path(), "d.pptx", "ppt/media/film.mp4", &vec![b'a'; TEXT as usize + 1]), false).is_ok());
        assert!(measure(&d.path().join("not there.docx"), false).is_ok());
    }
}

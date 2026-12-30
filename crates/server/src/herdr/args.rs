//! Extra arguments for a terminal's program, as a person types them: quotes and backslashes as in a shell, flags only.

/// Flags the server sets itself, or that would make the program something else than a terminal to talk in.
const MANAGED: [&str; 15] = [
    "--resume",
    "-r",
    "--continue",
    "-c",
    "--print",
    "-p",
    "--output-format",
    "--input-format",
    "--session-id",
    "--fork-session",
    "--include-partial-messages",
    "--verbose",
    "--session",
    "--fork",
    "--restore",
];

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub argv: Vec<String>,
    /// a `--model` (thClaws: also `-m`) is among them
    pub model: bool,
}

pub fn split(text: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut any, mut quote) = (Vec::new(), String::new(), false, None);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') if it.peek().is_some() => {
                cur.extend(it.next());
                any = true;
            }
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            (None, c) => cur.push(c),
        }
    }
    if quote.is_some() {
        return Err("unclosed quote in arguments".into());
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

pub fn parse(text: &str) -> Result<Args, String> {
    let words = split(&text.chars().take(2000).collect::<String>())?;
    let mut out = Args::default();
    let mut it = words.into_iter().peekable();
    while let Some(w) = it.next() {
        if !w.starts_with('-') {
            return Err(format!("unexpected argument \"{w}\" (flags only, e.g. --model zai/glm-5.4)"));
        }
        let (flag, inline) = match w.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (w, None),
        };
        if MANAGED.contains(&flag.as_str()) {
            return Err(format!("{flag} is managed by purrbot"));
        }
        let value = inline.or_else(|| it.next_if(|n| !n.starts_with('-')));
        out.model |= ["--model", "-m"].contains(&flag.as_str()) && value.is_some();
        out.argv.push(flag);
        out.argv.extend(value);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_as_a_shell_reads_them() {
        assert_eq!(split(r#"--a "b c" 'd "e"' f\ g """#).unwrap(), ["--a", "b c", "d \"e\"", "f g", ""]);
        assert_eq!(split("--a 'b").unwrap_err(), "unclosed quote in arguments");
        assert!(split("  ").unwrap().is_empty());
    }

    #[test]
    fn flags_only_and_not_ours() {
        let a = parse("--model=zai/glm-5.4 --accept-all --max-iterations 5").unwrap();
        assert_eq!((a.argv.join(" ").as_str(), a.model), ("--model zai/glm-5.4 --accept-all --max-iterations 5", true));
        assert_eq!(parse("hello").unwrap_err(), "unexpected argument \"hello\" (flags only, e.g. --model zai/glm-5.4)");
        assert_eq!(parse("--resume=x").unwrap_err(), "--resume is managed by purrbot");
        assert!(parse("-m zai/glm-5.4").unwrap().model);
        assert_eq!(parse(""), Ok(Args::default()));
    }
}

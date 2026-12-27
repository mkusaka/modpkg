//! Presentation options for the embedded help-search index.
use std::io::{self, IsTerminal};

pub(super) struct Options<'a> {
    pub(super) terms: Vec<&'a str>,
    pub(super) long: bool,
    color: bool,
}

impl<'a> Options<'a> {
    pub(super) fn parse(args: &'a [String]) -> Result<Self, String> {
        let mut long = false;
        let mut color = false;
        let mut terms = Vec::new();
        let mut flags = true;
        let mut args = args.iter().map(String::as_str).peekable();
        while let Some(arg) = args.next() {
            if arg.is_empty() || arg.chars().any(char::is_control) {
                return Err("EUSAGE: invalid search term".into());
            }
            if !flags {
                terms.push(arg);
                continue;
            }
            match arg {
                "--" => flags = false,
                "-l" | "--long" | "--long=true" => long = true,
                "--no-long" | "--long=false" => long = false,
                "--color=always" => color = true,
                "--no-color" | "--color=false" => color = false,
                "--color=true" => color = io::stdout().is_terminal(),
                "--color" => {
                    let mode = args.next_if(|v| matches!(*v, "always" | "true" | "false"));
                    color = match mode {
                        Some("always") => true,
                        Some("false") => false,
                        _ => io::stdout().is_terminal(),
                    };
                }
                _ => terms.push(arg),
            }
        }
        if terms.is_empty() {
            return Err("EUSAGE: mod help-search <text...>".into());
        }
        Ok(Self { terms, long, color })
    }

    // Match the original ASCII command text before inserting ANSI escapes.
    // Prefer the longest match so overlapping terms never color escapes.
    pub(super) fn highlight(&self, content: &str) -> String {
        if !self.color {
            return content.to_owned();
        }
        let mut out = String::new();
        let mut end = 0;
        for (i, ch) in content.char_indices() {
            if i < end {
                continue;
            }
            let suffix = &content[i..];
            let matched = self
                .terms
                .iter()
                .filter_map(|term| {
                    let prefix = suffix.get(..term.len())?;
                    prefix.eq_ignore_ascii_case(term).then_some(prefix)
                })
                .max_by_key(|word| word.len());
            if let Some(word) = matched {
                end = i + word.len();
                out.push_str("\x1b[34m");
                out.push_str(word);
                out.push_str("\x1b[39m");
            } else {
                out.push(ch);
            }
        }
        out
    }
}

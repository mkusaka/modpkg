//! Search installed Markdown or the built-in index, following npm/cli help-search.js.
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs,
    io::{self, IsTerminal},
    path::Path,
};

pub(super) struct Options<'a> {
    pub(super) terms: Vec<&'a str>,
    pub(super) long: bool,
    pub(super) viewer: Option<String>,
    pub(super) unknown: Vec<&'a str>,
    pub(super) quiet: bool,
    color: bool,
}

impl<'a> Options<'a> {
    pub(super) fn parse(args: &'a [String]) -> Result<Self, String> {
        let mut long = std::env::var("npm_config_long").is_ok_and(|s| s == "true");
        let mut viewer = std::env::var("npm_config_viewer").ok();
        let mut unknown = Vec::new();
        let mut quiet = false;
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
                "-l" | "--long" | "--no-long" => {
                    let enabled = args.next_if(|v| matches!(*v, "true" | "false")) != Some("false");
                    long = enabled != (arg == "--no-long");
                }
                "--long=true" | "--no-long=false" => long = true,
                "--long=false" | "--no-long=true" => long = false,
                "--viewer" => {
                    viewer = Some(args.next().ok_or("EUSAGE: missing viewer")?.to_owned())
                }
                s if s.starts_with("--viewer=") => viewer = Some(s["--viewer=".len()..].to_owned()),
                "-s" | "--silent" => quiet = true,
                "-q" | "--quiet" => quiet = false,
                "--loglevel" => {
                    quiet = matches!(args.next_if(|v| *v != "--"), Some("silent" | "error"))
                }
                s if s.starts_with("--loglevel=") => {
                    quiet = matches!(s, "--loglevel=silent" | "--loglevel=error")
                }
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
                flag if flag.starts_with("--") => {
                    // nopt removes config flags before looking for a topic.
                    // A literal search for an option must follow the separator.
                    let key = flag[2..].trim_start_matches("no-");
                    if let Some(name) = crate::utils::cmd_list::unknown_option(flag) {
                        unknown.push(name);
                    }
                    if !key.contains('=') {
                        if modpkg_config::typed_field::npm_boolean(key)
                            || !modpkg_config::valid_option(key)
                        {
                            args.next_if(|v| matches!(*v, "true" | "false"));
                        } else {
                            args.next_if(|v| *v != "--");
                        }
                    }
                }
                _ => terms.push(arg),
            }
        }
        Ok(Self {
            terms,
            long,
            color,
            viewer,
            unknown,
            quiet,
        })
    }

    fn highlight(&self, content: &str, word: &str) -> String {
        if !self.color {
            return content.to_owned();
        }
        let mut out = String::new();
        let mut end = 0;
        for (i, ch) in content.char_indices() {
            if i < end {
                continue;
            }
            let prefix = content[i..].get(..word.len());
            if let Some(hit) = prefix.filter(|hit| hit.eq_ignore_ascii_case(word)) {
                end = i + hit.len();
                out.push_str("\x1b[34m");
                out.push_str(hit);
                out.push_str("\x1b[39m");
            } else {
                out.push(ch);
            }
        }
        out
    }
}

fn strip_front_matter(text: &str) -> &str {
    if let Some(body) = text.strip_prefix("---\n") {
        let mut rest = body;
        while let Some((line, tail)) = rest.split_once('\n') {
            if line == "---" {
                return tail.trim();
            }
            rest = tail;
        }
    }
    text.trim()
}

fn installed(root: &Path) -> io::Result<Vec<(String, String)>> {
    let mut paths = Vec::new();
    for section in fs::read_dir(root)? {
        let section = section?;
        let hidden = section.file_name().to_string_lossy().starts_with('.');
        if hidden || !section.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(section.path())? {
            let file = file?;
            let path = file.path();
            if file.file_type()?.is_file()
                && path.extension().is_some_and(|ext| ext == "md")
                && !file.file_name().to_string_lossy().starts_with('.')
            {
                paths.push(path);
            }
        }
    }
    paths.sort();
    let mut docs = Vec::new();
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let name = stem.strip_prefix("npm-").unwrap_or(stem);
        let text = fs::read_to_string(&path)?;
        docs.push((name.to_owned(), strip_front_matter(&text).to_owned()));
    }
    Ok(docs)
}

pub(super) fn documents() -> io::Result<Vec<(String, String)>> {
    let exe = std::env::current_exe()?;
    if let Some(prefix) = exe.parent().and_then(Path::parent) {
        let root = prefix.join("share/mod/docs/content");
        if root.is_dir() && !root.is_symlink() {
            return installed(&root);
        }
    }
    Ok(super::COMMANDS
        .iter()
        .map(|(name, usage, description)| {
            (
                name.to_string(),
                format!("mod {name} {usage}\n{description}"),
            )
        })
        .collect())
}

// Preserve npm's lookahead and collapse gaps before applying the four-slot
// excerpt limit. An internal gap counts as a slot but prints no text.
fn context<'a>(text: &'a str, needles: &[String]) -> Vec<Option<&'a str>> {
    let lines: Vec<_> = text.split('\n').filter(|line| !line.is_empty()).collect();
    let matches = |line: &str| {
        let lower = line.to_lowercase();
        needles.iter().any(|word| lower.contains(word))
    };
    let mut kept = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let count = if lines.get(i + 1).is_some_and(|line| matches(line)) {
            3
        } else if matches(lines[i]) {
            2
        } else {
            if matches!(kept.last(), Some(Some(_))) {
                kept.push(None);
            }
            i += 1;
            continue;
        };
        let end = (i + count).min(lines.len());
        kept.extend(lines[i..end].iter().copied().map(Some));
        i = end;
    }
    if kept.last() == Some(&None) {
        kept.pop();
    }
    kept
}

impl Options<'_> {
    pub(super) fn render(&self, docs: &[(String, String)], long: bool) -> String {
        let needles: Vec<_> = self.terms.iter().map(|term| term.to_lowercase()).collect();
        let mut results = Vec::new();
        for (name, content) in docs {
            let lines = context(content, &needles);
            if lines.is_empty() {
                continue;
            }
            let mut hits = BTreeMap::<&str, usize>::new();
            for line in lines.iter().flatten() {
                let lower = line.to_lowercase();
                for (term, word) in self.terms.iter().zip(&needles) {
                    let count = lower.matches(word).count();
                    if count > 0 {
                        *hits.entry(term).or_default() += count;
                    }
                }
            }
            let rank = Reverse((hits.len(), hits.values().sum::<usize>(), lines.len()));
            let mut counts: Vec<_> = hits
                .iter()
                .map(|(term, count)| format!("{term}:{count}"))
                .collect();
            counts.sort();
            results.push((rank, name, counts.join(" "), lines));
        }
        if results.is_empty() {
            return format!("No matches in help for: {}\n", self.terms.join(" "));
        }
        results.sort_by_key(|entry| entry.0);
        let mut output = Vec::new();
        for (_, name, counts, lines) in results.into_iter().take(10) {
            let cmd = format!("mod help {name}");
            let width = cmd.encode_utf16().count() + counts.encode_utf16().count();
            let spaces = 80usize.saturating_sub(width).max(1);
            let mut row = format!("{cmd}{}{counts}", " ".repeat(spaces));
            if long {
                row.push('\n');
                row.push_str(&"-".repeat(80));
                for line in lines.iter().take(4).flatten() {
                    row.push('\n');
                    for term in &self.terms {
                        row.push_str(&self.highlight(line, term));
                    }
                }
            }
            output.push(row);
        }
        if long {
            return output.join("\n\n\n\n").trim().to_owned();
        }
        let terms = self
            .terms
            .iter()
            .map(|term| serde_json::Value::from(*term).to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let rule = "—".repeat(80);
        let rows = output.join("\n");
        format!(
            "Top hits for {terms}\n{rule}\n{rows}\n{rule}\n(run with -l or --long to see more context)"
        )
    }
}

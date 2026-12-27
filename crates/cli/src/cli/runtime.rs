//! Optional host callbacks for npm/cli's process title and cooked argv.
//! Ordinary loads never log argv or mutate process globals. The host
//! supplies an invocation starting at the command, excluding node and npm.
use super::Npm;
use std::{collections::BTreeMap, io};

/// An embedding application can maintain its own process metadata. Only
/// mark known public literals as visible, never approve arbitrary arguments.
pub trait Runtime {
    fn set_title(&mut self, title: &str);
    fn info(&mut self, _message: &str) {}
    fn verbose(&mut self, key: &str, value: &str);

    /// A short public identifier (e.g. a command, token label or username)
    /// or a public registry base URL without userinfo. Deny by default.
    fn public(&self) -> &[&str] {
        &[]
    }
}

impl Npm {
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Use the npm-compatible host identity, without replacing the args used
    /// for dispatch. The host owns the original arguments and parsed options.
    pub fn load_with_runtime(
        &mut self,
        cli: &BTreeMap<String, String>,
        invocation: &[String],
        runtime: &mut impl Runtime,
        log: impl FnMut(&str, &str),
    ) -> io::Result<()> {
        self.load(cli, log)?;
        let (title, cooked) = metadata(invocation, runtime);
        self.title = title;
        runtime.set_title(&self.title);
        runtime.verbose("cli", "node npm");
        runtime.verbose("title", &self.title);
        runtime.verbose("argv", &cooked);
        Ok(())
    }
}

fn label(value: &str, runtime: &impl Runtime) -> String {
    if value.contains("npm_") {
        return "npm_***".into();
    }
    if !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && runtime.public().contains(&value)
    {
        value.to_owned()
    } else {
        "***".into()
    }
}

fn registry(raw: &str, runtime: &impl Runtime) -> Option<String> {
    let mut url = url::Url::parse(raw).ok()?;
    if url.scheme() != "https" || raw.contains('\\') || raw.chars().any(char::is_control) {
        return None;
    }
    let user = label(url.username(), runtime);
    let has_user = !url.username().is_empty() || url.password().is_some();
    url.set_password(None).ok()?;
    url.set_username("").ok()?;
    url.set_query(None);
    url.set_fragment(None);
    if url.as_str().contains("npm_") || !runtime.public().contains(&url.as_str()) {
        return None;
    }
    let mut base = url.to_string();
    if url.path() == "/" && !raw.ends_with('/') {
        base.pop();
    }
    if has_user {
        base.insert_str("https://".len(), &format!("{user}:***@"));
    }
    Some(base)
}

fn metadata(invocation: &[String], runtime: &impl Runtime) -> (String, String) {
    let mut title = String::from("npm");
    let mut cooked = Vec::new();
    let mut args = invocation.iter();
    if let Some(command) = args.next() {
        let command = label(command, runtime);
        title.push(' ');
        title.push_str(&command);
        cooked.push(command);
    }
    while let Some(arg) = args.next() {
        if arg == "--registry" || arg.starts_with("--registry=") {
            cooked.push("--registry".into());
            let value = arg
                .strip_prefix("--registry=")
                .or_else(|| args.next().map(String::as_str));
            cooked.push(
                value
                    .and_then(|s| registry(s, runtime))
                    .unwrap_or_else(|| "***".into()),
            );
        } else if matches!(arg.as_str(), "--versions" | "--json" | "--usage") {
            cooked.push(arg.clone());
        } else if arg.starts_with('-') {
            // Unknown switches may consume a value or introduce script args.
            cooked.push("***".into());
            break;
        } else {
            let text = label(arg, runtime);
            title.push(' ');
            title.push_str(&text);
            cooked.push(text);
        }
    }
    let argv = cooked
        .iter()
        .map(|s| serde_json::to_string(s).unwrap())
        .collect::<Vec<_>>()
        .join(" ");
    (title, argv)
}

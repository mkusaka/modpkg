//! Error details and display redaction from npm/cli lib/utils/error-message.js.
use std::borrow::Cow;

pub fn redact(input: &str) -> Cow<'_, str> {
    if !input.contains("://") && !input.contains("npm_") {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len());
    let mut text = input;
    while let Some((head, rest)) = text.split_once("://") {
        out.push_str(head);
        out.push_str("://");
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '\\'))
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some((user, host)) = authority.rsplit_once('@')
            && let Some((name, _)) = user.split_once(':')
        {
            out.push_str(name);
            out.push_str(":***@");
            out.push_str(host);
        } else {
            out.push_str(authority);
        }
        text = &rest[end..];
    }
    out.push_str(text);
    if !out.contains("npm_") {
        return Cow::Owned(out);
    }
    let mut clean = String::new();
    let mut text = out.as_str();
    while let Some((head, rest)) = text.split_once("npm_") {
        clean.push_str(head);
        clean.push_str("npm_");
        let suffix = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
        if rest.len() - suffix.len() >= 36 {
            clean.push_str("***");
            text = suffix;
        } else {
            text = rest;
        }
    }
    clean.push_str(text);
    Cow::Owned(clean)
}

pub fn describe(message: &str) -> (&str, String) {
    let (code, summary) = message.split_once(": ").unwrap_or(("", message));
    match code {
        "ENOLOCK"=>("This command requires an existing lockfile.",format!("Try creating one first with: mod i --package-lock-only\nOriginal error: {summary}")),
        "ENOENT"=>(summary,"This is related to mod not being able to find a file.\n".into()),
        "EJSONPARSE" if summary.starts_with("Merge conflict detected in your package.json.")=>("",summary.into()),
        "EJSONPARSE"=>(summary,"Failed to parse JSON data.\nNote: package.json must be actual JSON, not just JavaScript.".into()),
        _=>(message,String::new())
    }
}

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

pub fn missing_manifest(file: &std::path::Path) -> String {
    format!(
        "ENOENT: Could not read package.json: Error: ENOENT: no such file or directory, open '{}'",
        file.display()
    )
}

/// A failed spawn identifies the executable in the syscall and the project
/// in the path field. Do not include scripts, arguments or child variables.
pub fn missing_shell(shell: &std::path::Path, cwd: &std::path::Path) -> String {
    let clean = |path: &std::path::Path| {
        let text: String = path
            .to_string_lossy()
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        redact(&text).into_owned()
    };
    format!("ENOENT: spawn {} ENOENT\npath {}", clean(shell), clean(cwd))
}

/// Extract the syscall, path and printable error from native filesystem failures.
pub fn missing_file(message: &str) -> Option<(&str, &str, &str)> {
    let summary = message.strip_prefix("ENOENT: ")?;
    if summary.starts_with("spawn ")
        && let Some((summary, path)) = summary.split_once("\npath ")
    {
        return Some((summary.strip_suffix(" ENOENT")?, path, summary));
    }
    if let Some(path) = summary.strip_prefix("no such file or directory, open '") {
        return Some(("open", path.strip_suffix('\'')?, message));
    }
    if let Some(path) = summary.strip_prefix("no such file or directory, lstat '") {
        return Some(("lstat", path.strip_suffix('\'')?, message));
    }
    let path = summary.strip_prefix(
        "Could not read package.json: Error: ENOENT: no such file or directory, open '",
    )?;
    Some(("open", path.strip_suffix('\'')?, summary))
}

// npm prints these codes on a separate terminal line. The JSON summary
// contains only the message and does not repeat the code.
pub fn separate_code(code: &str) -> bool {
    matches!(
        code,
        "EUNKNOWNCONFIG"
            | "ERR_INVALID_ARG_TYPE"
            | "ENOTCACHED"
            | "EALLOWDIRECTORY"
            | "EALLOWFILE"
            | "EALLOWGIT"
            | "EALLOWREMOTE"
            | "ESTRICTALLOWSCRIPTS"
            | "ECIGLOBAL"
            | "EDEDUPEGLOBAL"
            | "ERMARGS"
            | "EUPDATEARGS"
            | "ECIPATCHFLAG"
            | "ENOWORKSPACES"
            | "EPKGGLOBAL"
            | "EINVALIDCIDR"
            | "EUNSUPPORTED"
            | "EUNSUPPORTEDPROTOCOL"
            | "EINVALIDTAGNAME"
            | "EINVALIDPACKAGENAME"
            | "EINVALIDSYNTAX"
            | "EOVERRIDEVALUE"
            | "ENOAPPEND"
            | "ENOADDPROP"
            | "ENOQUERYABLEOBJ"
            | "ESEMVERFUNC"
            | "ESEMVERVALUE"
            | "EQUERYINVALIDSEMVER"
            | "EQUERYINVALIDOPERATOR"
            | "EQUERYNOSELECTOR"
            | "EQUERYNOPSEUDO"
            | "EQUERYNODEPTYPE"
            | "EQUERYATTR"
            | "EFORBIDDENKEY"
    )
}

pub fn non_directory_manifest(file: &std::path::Path) -> String {
    format!(
        "ENOTDIR: Could not read package.json: Error: ENOTDIR: not a directory, open '{}'",
        file.display()
    )
}

pub fn directory_error(message: &str) -> Option<(Option<&str>, &str)> {
    match message {
        modpkg_package_json::MANIFEST_IS_DIRECTORY => {
            Some((None, message.strip_prefix("EISDIR: ")?))
        }
        "EISDIR: illegal operation on a directory, read" => Some((None, message)),
        _ => {
            let path = message
                .strip_prefix("EISDIR: illegal operation on a directory, open '")?
                .strip_suffix('\'')?;
            Some((Some(path), message))
        }
    }
}

pub fn existing_mkdir(message: &str) -> Option<&str> {
    message
        .strip_prefix("EEXIST: file already exists, mkdir '")?
        .strip_suffix('\'')
}

pub fn non_directory_file(message: &str) -> Option<(&str, &str, &str)> {
    let detail = message.strip_prefix("ENOTDIR: ")?;
    if let Some(path) = detail.strip_prefix(
        "Could not read package.json: Error: ENOTDIR: not a directory, open '",
    ) {
        return Some(("open", path.strip_suffix('\'')?, detail));
    }
    let (syscall, path) = detail.strip_prefix("not a directory, ")?.split_once(" '")?;
    matches!(syscall, "open" | "lstat" | "mkdir")
        .then_some((syscall, path.strip_suffix('\'')?, message))
}

pub fn describe(message: &str) -> (&str, String) {
    if let Some((signal, command)) = message
        .strip_prefix("command failed\nsignal ")
        .and_then(|rest| rest.split_once("\ncommand "))
    {
        return ("command failed", format!("{signal}\n{command}"));
    }
    if existing_mkdir(message).is_some() {
        return (
            message,
            "Remove the existing file and try again, or run mod\n\
             with --force to overwrite files recklessly."
                .into(),
        );
    }
    if let Some((_, summary)) = directory_error(message) {
        return (summary, String::new());
    }
    if let Some((_, _, summary)) = non_directory_file(message) {
        return (summary, String::new());
    }
    if let Some((_, _, summary)) = missing_file(message) {
        return (
            summary,
            "This is related to mod not being able to find a file.".into(),
        );
    }
    let (code, summary) = message.split_once(": ").unwrap_or(("", message));
    if code == "EOTP" || (code == "E401" && summary.contains("one-time pass")) {
        return (
            "This operation requires a one-time password from your authenticator.",
            "You can provide a one-time password by passing --otp=<code> to the command you ran.\nIf you already provided a one-time password then it is likely that you either typoed it, or it timed out. Please try again.".into()
        );
    }
    match code {
        // npm's jsonError joins the detail object as a JavaScript string.
        // Terminal output keeps the full inspected object on separate lines.
        "EBADDEVENGINES" => summary.rsplit_once("\n{").map_or(
            (summary, String::new()),
            |(message, _)| (message.trim(), "[object Object]".into()),
        ),
        "EALLOWGIT" | "EALLOWREMOTE" | "EBADPLATFORM" => summary.split_once('\n').map_or((summary, String::new()),|(top,detail)|(top,detail.to_owned())),
        "E404" => not_found(summary),
        "EMISSINGTARGET" if summary.starts_with("Missing target in lock file: ") => (summary, String::new()),
        "ELOCKFILEVERSION" if summary.starts_with("Unsupported lockfileVersion ") => (summary, String::new()),
        _ if separate_code(code) => (summary, String::new()),
        "EUSAGE" if summary.contains("\n\nUsage:\n") => (summary, String::new()),
        "E401" | "ENOAUDIT" => (summary, String::new()),
        "ENEEDAUTH" => (summary, "You need to authorize this machine using `mod login`".into()),
        "EPUBLISHCONFLICT" => ("Cannot publish over existing version.", "Update the 'version' field in package.json and try again.\n\nTo automatically increment version numbers, see:\n  mod help version".into()),
        "ENOGIT" => (summary, "\nFailed using git.\nPlease check if you have git installed and in your PATH.".into()),
        "ETARGET" => (summary,"In most cases you or one of your dependencies are requesting a package version that doesn't exist.".into()),
        "E403" => (summary, "In most cases, you or one of your dependencies are requesting a package version that is forbidden by your security policy, or on a server you do not have access to.".into()),
        "ECONNRESET" | "ENOTFOUND" | "ETIMEDOUT" | "ERR_SOCKET_TIMEOUT" | "EAI_FAIL" => (summary,"This is a problem related to network connectivity.\nIn most cases you are behind a proxy or have bad network settings.\n\nIf you are behind a proxy, please make sure that the 'proxy' config is set properly.  See: 'mod help config'".into()),
        "ECONNREFUSED" => (summary, "\nIf you are behind a proxy, please make sure that the 'proxy' config is set properly.  See: 'mod help config'".into()),
        "EROFS" => (summary,"Often virtualized file systems, or other file systems that don't support symlinks, give this error.".into()),
        "ENOSPC" => (summary,"There appears to be insufficient space on your system to finish.\nClear up some disk space and try again.".into()),
        "ENOLOCK"=>("This command requires an existing lockfile.",format!("Try creating one first with: mod i --package-lock-only\nOriginal error: {summary}")),
        "ENOENT"=>(summary,"This is related to mod not being able to find a file.\n".into()),
        "EJSONPARSE" if summary.starts_with("Merge conflict detected in your package.json.")=>("",summary.into()),
        "EJSONPARSE"=>(summary,"Failed to parse JSON data.\nNote: package.json must be actual JSON, not just JavaScript.".into()),
        _=>(message,String::new())
    }
}

fn not_found(text: &str) -> (&str, String) {
    // Commands such as view carry the package id separately from the
    // registry failure, using the format "E404: <id>: <summary>".
    let (id, summary) = text.split_once(": ").unwrap_or(("", text));
    let summary = match summary.strip_prefix("404") {
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => summary,
    };
    if matches!(id, "" | "-") {
        return (summary, String::new());
    }
    let name = id
        .char_indices()
        .skip(1)
        .find_map(|(i, c)| (c == '@').then_some(&id[..i]))
        .unwrap_or(id);
    let mut detail = format!(
        "\nThe requested resource '{}' could not be found or you do not have permission to access it.",
        redact(id)
    );
    let result = modpkg_validate_npm_package_name::validate(name);
    if !result.valid_for_new_packages {
        detail.push_str("\nThis package name is not valid, because");
        for (index, item) in result.errors.into_iter().chain(result.warnings).enumerate() {
            detail.push_str(&format!("\n {}. {item}", index + 1));
        }
    }
    detail.push_str(
        "\n\nNote that you can also install from a\ntarball, folder, http url, or git url.",
    );
    (summary, detail)
}

// npm's display formatter splits human and parseable output at CRLF or
// LF. JSON values keep the original line endings in their escaped strings.
pub fn terminal_lines(text: &str) -> Cow<'_, str> {
    let text = terminal(text);
    if text.contains("\r\n") {
        text.replace("\r\n", "\n").into()
    } else {
        text
    }
}

// display.js formats the serialized JSON, so C0 escapes survive while DEL
// and C1 still get caret notation. Keep U+009C's caret backslash JSON-safe.
pub fn terminal_json(text: &str) -> Cow<'_, str> {
    if text.contains('\u{9c}') {
        let escaped = text.replace('\u{9c}', "^\\\\");
        return terminal(&escaped).into_owned().into();
    }
    terminal(text)
}

/// Render controls in caret notation for terminal output only. npm preserves
/// spacing and short SGR color sequences. JSON keeps its own escaping.
pub fn terminal(input: &str) -> Cow<'_, str> {
    let text = redact(input);
    let control = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\x0b' | '\r');
    if !text.contains(control) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        if !control(c) {
            out.push(c);
            continue;
        }
        if c == '\x1b'
            && let Some(params) = text[i + 1..].strip_prefix('[')
        {
            let n = params
                .bytes()
                .take(9)
                .take_while(|b| b.is_ascii_digit() || *b == b';')
                .count();
            if n <= 8 && params.as_bytes().get(n) == Some(&b'm') {
                out.push(c);
                continue;
            }
        }
        out.push('^');
        let byte = c as u8;
        out.push(char::from(if byte < 32 { byte + 64 } else { byte - 64 }));
    }
    Cow::Owned(out)
}

#[test]
fn terminal_json_preserves_escaped_newlines_and_quotes_the_c1_terminator() {
    let encoded = serde_json::to_string("a\n\u{9c}b").unwrap();
    let decoded: String = serde_json::from_str(&terminal_json(&encoded)).unwrap();
    assert_eq!(decoded, "a\n^\\b");
}

#[test]
fn terminal_lines_normalizes_crlf_without_removing_lone_cr() {
    assert_eq!(terminal_lines("a\r\nb\rc\n"), "a\nb\rc\n");
}

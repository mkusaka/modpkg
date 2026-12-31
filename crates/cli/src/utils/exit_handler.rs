//! Terminal error reporting following npm/cli lib/cli/exit-handler.js.
use super::error_message;
#[path = "exit_handler/diagnostics.rs"]
mod diagnostics;
use modpkg_cli::update_notifier::Notification;
use serde_json::{Value, json};
use std::sync::mpsc::Receiver;

// display.js merges a single object into an array if it owns index zero.
// The caller supplies JavaScript property order. Stream holes in sparse arrays.
pub fn print_json_object(fields: serde_json::Map<String, Value>) -> Result<(), String> {
    use super::error_message::terminal_json;
    if !fields.contains_key("0") {
        let text = modpkg_cli::display::pretty_json(&fields).map_err(|e| e.to_string())?;
        println!("{}", terminal_json(&text));
        return Ok(());
    }
    print_indexed_json(fields, 0)
}

pub fn print_indexed_json(
    mut fields: serde_json::Map<String, Value>,
    members: usize,
) -> Result<(), String> {
    use super::error_message::terminal_json;
    use modpkg_cli::display::array_index;
    use std::io::{BufWriter, Write};

    let invalid = || "Invalid array length".to_owned();
    let length = if let Some(value) = fields.get("length") {
        // Object.assign([], fields) assigns length after the index keys.
        // ArraySetLength accepts any numeric spelling equal to its uint32.
        value
            .as_str()
            .and_then(crate::utils::queryable::numeric_key)
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))
            .map(|n| n as u32)
            .ok_or_else(invalid)?
    } else {
        fields
            .keys()
            .filter_map(|key| array_index(key))
            .max()
            .unwrap_or(0)
            + 1
    };
    // Object.assign applies the root's length before assigning consecutive
    // workspace keys 1..=members. These replace every root index in that
    // range and grow the array again, but cannot restore a truncated zero.
    let length = if members == 0 {
        length
    } else {
        if length == 0 {
            fields.insert("0".into(), Value::Null);
        }
        let last = u32::try_from(members).map_err(|_| invalid())?;
        length.max(last.checked_add(1).ok_or_else(invalid)?)
    };
    // Each hole adds at least "null," to the compact intermediate string
    // in npm. Reject impossible lengths before emitting any partial output.
    if u64::from(length).saturating_sub(fields.len() as u64) * 5 > (1 << 29) - 24 {
        return Err("Invalid string length".into());
    }
    let mut values = fields
        .iter()
        .filter_map(|(key, value)| array_index(key).map(|i| (i, value)))
        .peekable();
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut render = || -> std::io::Result<()> {
        write!(out, "[")?;
        for i in 0..length {
            if i != 0 {
                write!(out, ",")?;
            }
            let value = values
                .next_if(|(key, _)| *key == i)
                .map_or(&Value::Null, |(_, value)| value);
            if value.is_null() {
                write!(out, "\n  null")?;
            } else if value.is_object() || value.is_array() {
                // Numeric workspace names can make a nested script map an
                // array item alongside an unnamed root's index keys.
                let nested = modpkg_cli::display::pretty_json(value)
                    .map_err(std::io::Error::other)?
                    .replace('\n', "\n  ");
                write!(out, "\n  {}", terminal_json(&nested))?;
            } else {
                write!(out, "\n  {}", terminal_json(&value.to_string()))?;
            }
        }
        if length != 0 {
            writeln!(out)?;
        }
        writeln!(out, "]")?;
        out.flush()
    };
    render().map_err(|e| e.to_string())
}

// libuv uses UV_ENOENT on Windows and the negated system errno on Unix.
pub(crate) fn missing_errno() -> i32 {
    if cfg!(windows) { -4058 } else { -2 }
}

fn directory_errno() -> i32 {
    if cfg!(windows) { -4068 } else { -21 }
}

fn exists_errno() -> i32 {
    if cfg!(windows) { -4075 } else { -17 }
}

fn non_directory_errno() -> i32 {
    if cfg!(windows) { -4052 } else { -20 }
}

pub fn merge_error(
    buffers: impl IntoIterator<Item = Value>,
    code: Option<&str>,
    summary: &str,
    detail: &str,
) -> Value {
    let mut output = serde_json::Map::new();
    for value in buffers {
        if let Value::Object(fields) = value {
            output.extend(fields);
        }
    }
    let code = code.or_else(|| modpkg_cli::entry::error_code(summary));
    let mut error = json!({});
    if let Some(code) = code {
        error["code"] = code.into();
    }
    error["summary"] = json!(error_message::redact(summary));
    error["detail"] = json!(error_message::redact(detail));
    output.insert("error".into(), error);
    Value::Object(output)
}

fn owner_failure(message: &str) -> Option<(i32, &str, Option<&str>)> {
    let (status, command) = message
        .strip_prefix("ELIFECYCLE: command failed\ncode ")?
        .split_once("\ncommand ")?;
    let code = status.parse::<i32>().ok()?;
    let (command, path) = command
        .split_once("\npath ")
        .map_or((command, None), |(cmd, path)| (cmd, Some(path)));
    (code > 0
        && !command.chars().any(char::is_control)
        && !path.is_some_and(|p| p.chars().any(char::is_control)))
    .then_some((code, command, path))
}

pub(crate) fn report_nested_script_error(message: &str, json: bool, silent: bool) {
    ExitHandler {
        json,
        silent,
        ..Default::default()
    }
    .report(message);
}

pub(crate) fn report_shellout_exit(code: i32) {
    let report = json!({"error":{"code":code,"summary":"","detail":""}});
    println!("{report:#}");
}

fn report_listing(command: &str, color: bool, text: &str) -> bool {
    let prefix = |title| modpkg_cli::display::log_prefix("mod", "error", title, color);
    let Some((code, body)) = text.split_once(": ") else {
        if text == "Cannot read properties of undefined (reading 'description')" {
            eprintln!("{} {text}", prefix(""));
            return true;
        }
        return false;
    };
    let (title, summary, detail) = match code {
        "ENOLOCK" => {
            let (summary, detail) = error_message::describe(text);
            (command, summary, detail)
        }
        "EJSONPARSE" if body == "Failed to parse root package.json" => {
            ("JSON.parse", body, error_message::describe(text).1)
        }
        "EMISSINGTARGET"
        | "ELOCKFILEVERSION"
        | "ELSPROBLEMS"
        | "EINVALIDTAGNAME"
        | "EINVALIDPACKAGENAME" => ("", body, String::new()),
        _ => return false,
    };
    eprintln!("{} {code}", prefix("code"));
    let label = prefix(title);
    for line in summary.lines().chain(detail.lines()) {
        eprintln!("{label} {line}");
    }
    true
}

#[derive(Default)]
pub struct ExitHandler {
    pub json: bool,
    pub silent: bool,
    pub versions: bool,
    pub written: bool,
    pub json_overwrite_warning_color: Option<bool>,
    pub listing: Option<(&'static str, bool)>,
    diagnostics: diagnostics::Diagnostics,
    pub timers: modpkg_cli::timers::Timers,
    pub update_check: Option<Receiver<Option<Notification>>>,
    pub status: i32,
    shellout: bool,
}

impl ExitHandler {
    /// Replace the early argument scan once the command resolves its CLI,
    /// project, user and environment settings. Silent mode suppresses
    /// terminal diagnostics while retaining JSON errors on stdout.
    pub fn configure_output(&mut self, cfg: &modpkg_config::Config) {
        self.json = cfg.get("json") == Some("true");
        self.silent = cfg.get("loglevel") == Some("silent");
    }

    pub fn configure(
        &mut self,
        args: &mut Vec<String>,
        end: usize,
        invocation: Option<&std::path::Path>,
    ) -> Result<(), String> {
        self.shellout = args
            .first()
            .is_some_and(|s| matches!(s.as_str(), "exec" | "x" | "explore"));
        self.diagnostics
            .configure(args, end, invocation, &mut self.timers)
    }
    pub fn finish(&mut self, result: Result<(), String>) -> i32 {
        self.finish_with_notice_output(result, &mut std::io::stderr())
    }
    pub fn finish_with_notice_output(
        &mut self,
        result: Result<(), String>,
        stderr: &mut impl std::io::Write,
    ) -> i32 {
        let result = modpkg_cli::entry::finish_with_notice(
            result,
            self.update_check.take(),
            self.silent,
            stderr,
        );
        self.finish_command(result)
    }
    fn finish_command(&mut self, result: Result<(), String>) -> i32 {
        let error = result.err();
        let code = if let Some(message) = &error {
            self.report(message);
            // display.js warns at flush time, after the primary diagnostic.
            if let Some(color) = self.json_overwrite_warning_color {
                let prefix = modpkg_cli::display::log_prefix("mod", "warn", "", color);
                eprintln!("{prefix} overwriting existing error on json output");
            }
            // npm forwards signed system and zlib errors through process.exit.
            match message.split_once(": ") {
                _ if error_message::missing_file(message).is_some() => missing_errno(),
                _ if error_message::non_directory_file(message).is_some() => non_directory_errno(),
                _ if error_message::existing_mkdir(message).is_some() => exists_errno(),
                _ if error_message::directory_error(message).is_some() => directory_errno(),
                Some(("Z_DATA_ERROR", _)) => -3,
                Some(("Z_BUF_ERROR", _)) => -5,
                _ => owner_failure(message).map_or(1, |(code, _, _)| code),
            }
        } else {
            if self.shellout && self.status != 0 && self.json && !self.written {
                report_shellout_exit(self.status);
            }
            self.status
        };
        let timers = std::mem::take(&mut self.timers);
        self.diagnostics
            .finish(code, error.as_deref(), self.silent, timers);
        code
    }
    pub fn options(&mut self, args: &[String]) {
        let mut iter = args.iter().map(String::as_str).take_while(|a| *a != "--");
        while let Some(arg) = iter.next() {
            match arg {
                "--call" | "-c" | "--workspace" | "-w" | "--package" | "--prefix"
                | "--registry" | "--script-shell" | "--cache" | "--logs-dir" | "--logs-max" => {
                    iter.next();
                }
                "--message" | "-m" | "--otp" | "--tag" | "--omit" | "--include" | "--node-gyp"
                | "--save-prefix" | "--lockfile-version" => {
                    iter.next();
                }
                "--install-strategy"
                | "--scope"
                | "--viewer"
                | "--before"
                | "--min-release-age"
                | "--min-release-age-exclude"
                | "--fetch-timeout"
                | "--fetch-retries"
                | "--allow-git"
                | "--allow-directory"
                | "--allow-scripts" => {
                    iter.next();
                }
                "--versions" | "--versions=true" => self.versions = true,
                "--no-versions" | "--versions=false" => self.versions = false,
                "--json" | "--json=true" | "--no-json=false" => self.json = true,
                "--json=false" | "--no-json" | "--no-json=true" => self.json = false,
                "--silent" | "-s" => self.silent = true,
                "--loglevel" => self.silent = iter.next() == Some("silent"),
                s if s.starts_with("--loglevel=") => self.silent = s == "--loglevel=silent",
                _ => {}
            }
        }
    }
    pub fn report(&self, message: &str) {
        // npm's #logConsoleError runs before the JSON and logging options
        // take effect when config loading itself fails.
        if message.starts_with("Exit prior to config file resolving\ncause\n") {
            eprintln!("{}", error_message::terminal(message));
            return;
        }
        if let Some((code, command, path)) = owner_failure(message) {
            let safe = error_message::terminal(command);
            if self.json && !self.written {
                let report =
                    json!({"error":{"code":code,"summary":"command failed","detail":safe}});
                println!("{report:#}");
            }
            if !self.silent {
                eprintln!("mod error code {code}");
                if let Some(path) = path {
                    eprintln!("mod error path {}", error_message::terminal(path));
                } else if let Ok(cwd) = std::env::current_dir() {
                    eprintln!(
                        "mod error path {}",
                        error_message::terminal(&cwd.to_string_lossy())
                    );
                }
                eprintln!("mod error command failed");
                eprintln!("mod error command {safe}");
            }
            return;
        }
        if let Some(detail) = message.strip_prefix("EBADENGINE: Unsupported engine\n")
            && let Some((reason, _)) = detail.split_once("\nRequired: ")
        {
            let summary = format!("Unsupported engine\n{reason}");
            if self.json && !self.written {
                let error = merge_error([], Some("EBADENGINE"), &summary, detail);
                println!("{error:#}");
            }
            if !self.silent {
                eprintln!("mod error code EBADENGINE");
                for (label, text) in [("engine", summary.as_str()), ("notsup", detail)] {
                    for line in error_message::terminal(text).lines() {
                        eprintln!("mod error {label} {line}");
                    }
                }
            }
            return;
        }
        if let Some(report) = modpkg_cli::error_report::labeled_report(message) {
            if self.json && !self.written {
                let error = merge_error([], Some(report.code), report.summary, &report.detail);
                println!("{error:#}");
            }
            if !self.silent {
                eprintln!("mod error code {}", report.code);
                for body in [report.summary, report.detail.as_str()] {
                    for line in error_message::terminal(body).lines() {
                        if line.is_empty() {
                            eprintln!("mod error {}", report.label);
                        } else {
                            eprintln!("mod error {} {line}", report.label);
                        }
                    }
                }
            }
            return;
        }
        // Preserve Arborist's ETAR classification for optional dependencies.
        // node-tar parse.js reports an empty or unrecognized stream this way.
        const GZIP_DATA_ERRORS: &[&str] = &[
            "incorrect header check",
            "unknown compression method",
            "unknown header flags set",
            "header crc mismatch",
            "incorrect data check",
            "incorrect length check",
            "invalid stored block lengths",
            "invalid block type",
            "invalid literal/length code",
            "invalid code lengths set",
            "invalid bit length repeat",
            "invalid code -- missing end-of-block",
            "invalid distance code",
            "invalid distance too far back",
            "too many length or distance symbols",
        ];
        let archive = match message.split_once(": ") {
            Some(("ETAR", "unrecognized archive")) => Some(("TAR_BAD_ARCHIVE", "", None)),
            Some(("ETAR", reason)) if reason.starts_with("Truncated input (needed ") => {
                Some(("TAR_BAD_ARCHIVE", "", None))
            }
            Some(("Z_BUF_ERROR", _)) => Some(("Z_BUF_ERROR", "unexpected end of file", Some(-5))),
            Some(("Z_DATA_ERROR", detail)) if GZIP_DATA_ERRORS.contains(&detail) => {
                Some(("Z_DATA_ERROR", detail, Some(-3)))
            }
            _ => None,
        };
        if let Some((code, detail, errno)) = archive {
            let summary = match errno {
                Some(_) => format!("zlib: {detail}"),
                None => {
                    let reason = message
                        .strip_prefix("ETAR: ")
                        .filter(|s| *s != "unrecognized archive")
                        .unwrap_or("Unrecognized archive format");
                    format!("{code}: {}", error_message::terminal(reason))
                }
            };
            if self.json && !self.written {
                let error = merge_error([], Some(code), &summary, detail);
                println!("{error:#}");
            }
            if !self.silent {
                eprintln!("mod error code {code}");
                if let Some(errno) = errno {
                    eprintln!("mod error errno {errno}");
                }
                eprintln!("mod error {summary}");
                if !detail.is_empty() {
                    eprintln!("mod error cause {detail}");
                }
            }
            return;
        }
        // package-json reports Node's path.basename TypeError on malformed
        // bin arrays as a plain message. Restore its code for both renderers.
        let prefix = r#"The "path" argument must be of type string. Received "#;
        let message = message
            .strip_prefix("EINVALIDPACKAGEDATA: ")
            .filter(|text| {
                text.starts_with(prefix)
                    || *text == "ref.replace is not a function"
                    || *text == modpkg_package_json::NO_CONTENT
            })
            .unwrap_or(message);
        let coded_path = message
            .starts_with(prefix)
            .then(|| format!("ERR_INVALID_ARG_TYPE: {message}"));
        let message = coded_path.as_deref().unwrap_or(message);
        let deprecated = message.contains(" option is deprecated, and cannot be set in this way");
        if self.json && !self.written {
            let (summary, detail) = error_message::describe(message);
            // npm's jsonError trims the outer whitespace of the joined summary.
            let summary = if deprecated { summary.trim() } else { summary };
            let code = message
                .split_once(": ")
                .map(|(code, _)| code)
                .filter(|code| {
                    (code.starts_with('E') || matches!(*code, "Z_DATA_ERROR" | "Z_BUF_ERROR"))
                        && code.len() > 1
                        && code
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                });
            let existing = error_message::existing_mkdir(message)
                .map(|path| format!("{summary}\nFile exists: {path}"));
            let summary = existing.as_deref().unwrap_or(summary);
            let error = merge_error([], code, summary, &detail);
            println!("{}", serde_json::to_string_pretty(&error).unwrap());
        }
        if !self.silent {
            let text = error_message::terminal(message);
            // The listing may have written a complete JSON tree already.
            // Format its diagnostic separately using stderr's color policy.
            if let Some((command, color)) = self.listing
                && report_listing(command, color, &text)
            {
                return;
            }
            if let Some((syscall, path, summary)) = error_message::missing_file(&text) {
                let (_, detail) = error_message::describe(&text);
                eprintln!("mod error code ENOENT");
                eprintln!("mod error syscall {syscall}");
                eprintln!("mod error path {path}");
                eprintln!("mod error errno {}", missing_errno());
                eprintln!("mod error enoent {summary}");
                eprintln!("mod error enoent {detail}");
                eprintln!("mod error enoent");
                return;
            }
            if text.starts_with("EJSONPARSE: ")
                && !text.starts_with("EJSONPARSE: Merge conflict detected in your package.json.")
            {
                let (summary, detail) = error_message::describe(&text);
                eprintln!("mod error code EJSONPARSE");
                for line in summary.lines().chain(detail.lines()) {
                    eprintln!("mod error JSON.parse {line}");
                }
                return;
            }
            if let Some(path) = error_message::existing_mkdir(&text) {
                let (summary, detail) = error_message::describe(&text);
                eprintln!("mod error code EEXIST");
                eprintln!("mod error syscall mkdir");
                eprintln!("mod error path {path}");
                eprintln!("mod error errno {}", exists_errno());
                eprintln!("mod error {summary}");
                eprintln!("mod error File exists: {path}");
                for line in detail.lines() {
                    eprintln!("mod error {line}");
                }
                return;
            }
            if let Some((path, summary)) = error_message::directory_error(&text) {
                eprintln!("mod error code EISDIR");
                if let Some(path) = path {
                    eprintln!("mod error syscall open");
                    eprintln!("mod error path {path}");
                } else {
                    eprintln!("mod error syscall read");
                }
                eprintln!("mod error errno {}", directory_errno());
                eprintln!("mod error {summary}");
                return;
            }
            if let Some((syscall, path, summary)) = error_message::non_directory_file(&text) {
                eprintln!("mod error code ENOTDIR");
                eprintln!("mod error syscall {syscall}");
                eprintln!("mod error path {path}");
                eprintln!("mod error errno {}", non_directory_errno());
                eprintln!("mod error {summary}");
                return;
            }
            if let Some(message) = text.strip_prefix("EBADDEVENGINES: ") {
                eprintln!("mod error code EBADDEVENGINES");
                for line in message.lines() {
                    eprintln!("mod error EBADDEVENGINES {line}");
                }
                return;
            }
            let coded = text.split_once(": ").filter(|(code, summary)| {
                error_message::separate_code(code)
                    || (*code == "EUSAGE" && summary.contains("\n\nUsage:\n"))
            });
            if coded.is_some()
                || deprecated
                || message.starts_with("As of npm@5, the npm cache self-heals ")
                || message.starts_with("No workspaces found:\n")
                || message.starts_with("Missing script: ")
                || message.starts_with("command failed\nsignal ")
            {
                let text = if let Some((code, summary)) = coded {
                    eprintln!("mod error code {code}");
                    if code == "EUSAGE" {
                        // BaseCommand.usageError starts with a newline.
                        eprintln!("mod error");
                    }
                    summary
                } else {
                    text.as_ref()
                };
                // npm prefixes each line, including empty separators.
                // JSON retains one multiline summary.
                for line in text.split('\n') {
                    if line.is_empty() {
                        eprintln!("mod error");
                    } else {
                        eprintln!("mod error {line}");
                    }
                }
            } else {
                eprintln!("mod error {text}");
            }
        }
    }
}

#[cfg(test)]
#[test]
fn versions_boundaries() {
    let scan = |raw: &[&str]| {
        let args: Vec<_> = raw.iter().map(|s| s.to_string()).collect();
        let mut exit = ExitHandler::default();
        exit.options(&args);
        exit.versions
    };
    let flags = [
        "--cache",
        "--install-strategy",
        "--allow-scripts",
        "--registry",
        "--workspace",
        "--otp",
        "--message",
        "-c",
    ];
    for flag in flags {
        assert!(!scan(&["version", flag, "--versions"]));
    }
    assert!(!scan(&["run", "test", "--", "--versions"]));
    assert!(!scan(&["--versions", "--no-versions"]));
    assert!(scan(&["--versions=true", "--no-json"]));
}

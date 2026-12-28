//! Pure argument rewrite from npm/cli bin/npx-cli.js (ISC). Accept only the
//! arguments after the executable. Return an exec invocation, never run it.
//! Downstream validation and installation consent remain the caller's job.
pub use modpkg_config::typed_field::{
    npm_array, npm_boolean, npm_choices, npm_number, npm_string, nullable_number, nullable_string,
};
use std::collections::VecDeque;

/// npx adds these switches to npm's boolean definitions.
fn switch(key: &str) -> bool {
    matches!(key, "h" | "help" | "no-install" | "q" | "quiet" | "v") || npm_boolean(key)
}

/// Resolve the string-valued aliases without interpreting inline values.
pub fn string_flag(flag: &str) -> bool {
    let Some(key) = flag.strip_prefix('-') else {
        return false;
    };
    let key = key.strip_prefix('-').unwrap_or(key);
    match npm_shorthand(key) {
        [] => npm_string(key),
        [only] => npm_string(only.trim_start_matches('-')),
        _ => false,
    }
}

fn shorthand(name: &str) -> &'static [&'static str] {
    // npx reserves -p for package and removes -n with its value.
    match name {
        "?" | "H" | "h" | "help" => &["--usage"],
        "B" => &["--save-bundle"],
        "C" => &["--prefix"],
        "D" => &["--save-dev"],
        "E" => &["--save-exact"],
        "L" => &["--location"],
        "O" => &["--save-optional"],
        "P" => &["--save-prod"],
        "S" => &["--save"],
        "a" => &["--all"],
        "c" => &["--call"],
        "d" => &["--loglevel", "info"],
        "dd" | "verbose" => &["--loglevel", "verbose"],
        "ddd" => &["--loglevel", "silly"],
        "desc" => &["--description"],
        "enjoy-by" => &["--before"],
        "f" => &["--force"],
        "g" => &["--global"],
        "iwr" => &["--include-workspace-root"],
        "l" => &["--long"],
        "local" => &["--no-global"],
        "m" => &["--message"],
        "no" => &["--no-yes"],
        "porcelain" => &["--parseable"],
        "q" | "quiet" => &["--loglevel", "warn"],
        "readonly" => &["--read-only"],
        "reg" => &["--registry"],
        "s" | "silent" => &["--loglevel", "silent"],
        "v" => &["--version"],
        "w" => &["--workspace"],
        "ws" => &["--workspaces"],
        "y" => &["--yes"],
        _ => &[],
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Invocation {
    pub argv: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn normalize(args: &[String]) -> Invocation {
    let mut argv = vec!["exec".to_owned()];
    let mut warnings = Vec::new();
    let mut pending = VecDeque::from(args.to_vec());
    while let Some(arg) = pending.pop_front() {
        if arg == "--" || !arg.starts_with('-') {
            argv.push("--".into());
            if arg != "--" {
                argv.push(arg);
            }
            argv.extend(pending);
            break;
        }
        let raw = arg.trim_start_matches('-');
        let (key, suffix) = raw.split_at(raw.find('=').unwrap_or(raw.len()));
        let removed = matches!(key, "npm" | "node-arg" | "n");
        let removed_switch = matches!(
            key,
            "always-spawn" | "shell-auto-fallback" | "ignore-existing"
        );
        if removed || removed_switch {
            warnings.push(format!("npx: the --{key} argument has been removed."));
            if removed && suffix.is_empty() {
                pending.pop_front();
            }
            continue;
        }
        let expanded = shorthand(key);
        if !expanded.is_empty() {
            if let Some(value) = suffix.strip_prefix('=') {
                pending.push_front(value.to_owned());
            }
            for flag in expanded.iter().rev() {
                pending.push_front((*flag).to_owned());
            }
            continue;
        }
        let takes_value = matches!(
            key,
            "package" | "p" | "cache" | "userconfig" | "call" | "c" | "shell"
        );
        let consume = suffix.is_empty()
            && !switch(key)
            && (takes_value || pending.front().is_some_and(|v| !v.starts_with('-')));
        argv.push(match key {
            "p" => format!("--package{suffix}"),
            "shell" => format!("--script-shell{suffix}"),
            "no-install" => "--yes=false".into(),
            _ => arg,
        });
        if consume && let Some(next) = pending.pop_front() {
            argv.push(next);
        }
    }
    if !warnings.is_empty() {
        warnings.push("See `npm help exec` for more information".into());
    }
    Invocation { argv, warnings }
}

// npm and npx deliberately assign different meanings to -p and -n.
pub fn npm_shorthand(key: &str) -> &'static [&'static str] {
    match key {
        "p" => &["--parseable"],
        "n" => &["--no-yes"],
        _ => shorthand(key),
    }
}

/// Locate a command or subcommand without treating known flag operands
/// as commands. A separator ends option lookahead.
pub fn first_positional(args: &[String]) -> Option<&str> {
    let mut iter = args.iter().peekable();
    while let Some(flag) = iter.next() {
        if !flag.starts_with('-') || matches!(flag.as_str(), "--" | "-") {
            return Some(flag);
        }
        if !flag.contains('=') {
            let _ = iter.next_if(|value| {
                *value != "--"
                    && (boolean_operand(flag, value)
                        || (completion_takes_value(flag)
                            && (!string_flag(flag) || !value.starts_with('-') || *value == "-")))
            });
        }
    }
    None
}

/// Determine which words are option values without expanding or executing
/// the command line. Shell completion only needs the remaining positionals.
pub fn completion_takes_value(flag: &str) -> bool {
    let key = flag.trim_start_matches('-');
    if key.contains('=') || key.starts_with("no-") {
        return false;
    }
    let expanded = npm_shorthand(key);
    let key = match expanded {
        [] => key,
        [only] => only.trim_start_matches('-'),
        _ => return false,
    };
    !key.starts_with("no-")
        && !switch(key)
        && modpkg_config::Config::definition_names().any(|name| name == key)
}

/// nopt ignores case for the negation prefixes, preserving the key itself.
pub fn npm_negation(mut key: &str) -> (&str, bool) {
    let mut negated = false;
    while key.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("no-")) {
        key = &key[3..];
        negated = !negated;
    }
    (key, negated)
}

/// Non-boolean alternatives that nopt consumes after a boolean switch.
pub fn mixed_operand(key: &str, value: &str) -> bool {
    match key {
        "color" => value == "always",
        "browser" => {
            !value.is_empty()
                && !matches!(value, "true" | "false")
                && (!value.starts_with('-') || value.starts_with("--") || value == "-")
        }
        "expect-results" | "optional" | "production" | "workspaces" | "yes" => value == "null",
        _ => false,
    }
}

fn completion_key(flag: &str) -> Option<&str> {
    let key = flag.trim_start_matches('-');
    let key = match npm_shorthand(key) {
        [] => key,
        [only] => only.trim_start_matches('-'),
        _ => return None,
    };
    Some(npm_negation(key).0)
}

/// nopt also consumes a separate true/false after boolean definitions.
/// A shorthand expanding to a value pair already has its own operand.
pub fn completion_boolean(flag: &str) -> bool {
    completion_key(flag).is_some_and(switch)
}

pub fn boolean_operand(flag: &str, value: &str) -> bool {
    if matches!(value, "true" | "false") {
        completion_boolean(flag)
    } else {
        completion_key(flag).is_some_and(|key| mixed_operand(key, value))
    }
}

/// Render the npm flag table using the same expansions as the npx adapter.
/// In npm itself, -p and -n keep their normal config meanings.
pub fn shorthands() -> String {
    let mut rows = Vec::new();
    for key in [
        "a",
        "c",
        "f",
        "g",
        "L",
        "l",
        "m",
        "C",
        "S",
        "B",
        "D",
        "E",
        "O",
        "P",
        "?",
        "h",
        "H",
        "v",
        "w",
        "y",
        "enjoy-by",
        "d",
        "dd",
        "ddd",
        "q",
        "quiet",
        "s",
        "silent",
        "verbose",
        "desc",
        "help",
        "local",
        "n",
        "no",
        "p",
        "porcelain",
        "readonly",
        "reg",
        "iwr",
        "ws",
    ] {
        let expansion = npm_shorthand(key).join(" ");
        let dash = if key.len() == 1 { "-" } else { "--" };
        rows.push((expansion, format!("{dash}{key}")));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.into_iter()
        .map(|(value, key)| format!("* `{key}`: `{value}`"))
        .collect::<Vec<_>>()
        .join("\n")
}

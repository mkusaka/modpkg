//! Pure argument rewrite from npm/cli bin/npx-cli.js (ISC). Accept only the
//! arguments after the executable. Return an exec invocation, never run it.
//! Downstream validation and installation consent remain the caller's job.
use std::collections::VecDeque;

/// Boolean definitions in the pinned @npmcli/config plus npx switches.
const SWITCHES: &[&str] = &[
    "all",
    "allow-same-version",
    "allow-scripts-pending",
    "allow-scripts-pin",
    "allow-unused-patches",
    "audit",
    "bin-links",
    "browser",
    "bypass-2fa",
    "color",
    "commit-hooks",
    "dangerously-allow-all-scripts",
    "description",
    "dev",
    "diff-ignore-all-space",
    "diff-name-only",
    "diff-no-prefix",
    "diff-text",
    "dry-run",
    "engine-strict",
    "expect-results",
    "force",
    "foreground-scripts",
    "format-package-lock",
    "fund",
    "git-tag-version",
    "global",
    "global-style",
    "h",
    "help",
    "if-present",
    "ignore-existing",
    "ignore-extension",
    "ignore-patch-failures",
    "ignore-scripts",
    "include-attestations",
    "include-staged",
    "include-workspace-root",
    "init-private",
    "install-links",
    "json",
    "keep-edit-dir",
    "legacy-bundling",
    "legacy-peer-deps",
    "link",
    "long",
    "no-install",
    "offline",
    "omit-lockfile-registry-resolved",
    "optional",
    "package-lock",
    "package-lock-only",
    "packages-all",
    "parseable",
    "prefer-dedupe",
    "prefer-offline",
    "prefer-online",
    "production",
    "progress",
    "provenance",
    "q",
    "quiet",
    "read-only",
    "rebuild-bundle",
    "save",
    "save-bundle",
    "save-dev",
    "save-exact",
    "save-optional",
    "save-peer",
    "save-prod",
    "sign-git-commit",
    "sign-git-tag",
    "strict-allow-scripts",
    "strict-npmrc",
    "strict-peer-deps",
    "strict-ssl",
    "timing",
    "unicode",
    "update-notifier",
    "usage",
    "v",
    "version",
    "versions",
    "workspaces",
    "workspaces-update",
    "yes",
];

/// Repeated occurrences of Array definitions retain argument order.
pub fn npm_array(name: &str) -> bool {
    matches!(
        name,
        "allow-scripts"
            | "ca"
            | "cidr"
            | "diff"
            | "include"
            | "min-release-age-exclude"
            | "noproxy"
            | "omit"
            | "orgs"
            | "package"
            | "packages"
            | "scopes"
            | "workspace"
    )
}

/// Closed option sets from npm's definitions. The literal "null"
/// corresponds to the nullable choice accepted by nopt.
pub fn npm_choices(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "access" => &["null", "restricted", "public", "private"],
        "allow-directory" | "allow-file" | "allow-git" | "allow-remote" => &["all", "none", "root"],
        "also" => &["null", "dev", "development"],
        "audit-level" => &[
            "null", "info", "low", "moderate", "high", "critical", "none",
        ],
        "auth-type" => &["legacy", "web"],
        "install-strategy" => &["hoisted", "nested", "shallow", "linked"],
        "location" => &["global", "user", "project"],
        "loglevel" => &[
            "silent", "error", "warn", "notice", "http", "info", "verbose", "silly",
        ],
        "only" => &["null", "prod", "production"],
        "orgs-permission" => &["null", "read-only", "read-write", "no-access"],
        "packages-and-scopes-permission" => &[
            "null",
            "read-only",
            "read-write",
            "read-write-stage-only",
            "no-access",
        ],
        "sbom-format" => &["cyclonedx", "spdx"],
        "sbom-type" => &["library", "application", "framework"],
        _ => return None,
    })
}

/// Nullable string keys use the array-type lookahead, not the plain String rule.
pub fn nullable_string(name: &str) -> bool {
    matches!(
        name,
        "_auth"
            | "cert"
            | "cpu"
            | "key"
            | "libc"
            | "name"
            | "node-options"
            | "os"
            | "otp"
            | "password"
            | "script-shell"
            | "to"
            | "token-description"
    )
}

/// Number and [null, Number] definitions in the pinned npm CLI.
pub fn npm_number(name: &str) -> bool {
    nullable_number(name)
        || matches!(
            name,
            "cache-max"
                | "cache-min"
                | "diff-unified"
                | "fetch-retries"
                | "fetch-retry-factor"
                | "fetch-retry-maxtimeout"
                | "fetch-retry-mintimeout"
                | "fetch-timeout"
                | "logs-max"
                | "maxsockets"
                | "searchlimit"
                | "searchstaleness"
        )
}

pub fn nullable_number(name: &str) -> bool {
    matches!(
        name,
        "depth" | "expect-result-count" | "expires" | "min-release-age" | "which"
    )
}

/// Only a plain String definition releases a following option in nopt.
/// Union types that contain String have different lookahead rules.
pub fn npm_string(name: &str) -> bool {
    matches!(
        name,
        "call"
            | "diff-dst-prefix"
            | "diff-src-prefix"
            | "editor"
            | "git"
            | "heading"
            | "init-author-email"
            | "init-author-name"
            | "init-license"
            | "init-type"
            | "init.author.email"
            | "init.author.name"
            | "init.license"
            | "message"
            | "pack-destination"
            | "patches-dir"
            | "preid"
            | "save-prefix"
            | "scope"
            | "searchexclude"
            | "searchopts"
            | "shell"
            | "tag"
            | "tag-version-prefix"
            | "user-agent"
            | "viewer"
    )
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

/// npm definitions accepting Boolean, excluding adapter-only switches.
pub fn npm_boolean(name: &str) -> bool {
    !matches!(name, "h" | "help" | "no-install" | "q" | "quiet" | "v") && SWITCHES.contains(&name)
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
        let switch = matches!(
            key,
            "always-spawn" | "shell-auto-fallback" | "ignore-existing"
        );
        if removed || switch {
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
            && !SWITCHES.contains(&key)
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
        && !SWITCHES.contains(&key)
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
    completion_key(flag).is_some_and(|key| SWITCHES.contains(&key))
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

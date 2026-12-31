//! Modified port of npm/cli lib/utils/cmd-list.js.
//! Include unimplemented commands in ambiguity checks.
use std::{path::PathBuf, sync::OnceLock};

// A prefix changes where npm resolves the project. INIT_CWD still names
// the directory in which the user invoked the CLI.
static INVOCATION_DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

// Missing install prefixes must not be created during argument normalization.
// Install validates options and config first, including read-only modes.
static MISSING_INSTALL_PREFIX: OnceLock<PathBuf> = OnceLock::new();

// Report a missing project after log and usage options are applied.
// Never fall back to running scripts from the invocation directory.
static MISSING_PROJECT_PREFIX: OnceLock<PathBuf> = OnceLock::new();

pub fn missing_project_prefix() -> Option<&'static std::path::Path> {
    MISSING_PROJECT_PREFIX.get().map(PathBuf::as_path)
}

pub fn missing_install_prefix() -> Option<&'static std::path::Path> {
    MISSING_INSTALL_PREFIX.get().map(PathBuf::as_path)
}

pub fn invocation_directory() -> Option<&'static std::path::Path> {
    INVOCATION_DIRECTORY.get().map(PathBuf::as_path)
}

/// Preserve INIT_CWD through both --prefix and a later workspace-root change.
pub fn change_directory(path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
    if INVOCATION_DIRECTORY.get().is_none() {
        let _ = INVOCATION_DIRECTORY.set(std::env::current_dir()?);
    }
    std::env::set_current_dir(path)
}

pub(crate) const NAMES: &[(&str, &str)] = &[
    ("access", "access"),
    ("approve-scripts", "approve-scripts"),
    ("audit", "audit"),
    ("bugs", "bugs"),
    ("cache", "cache"),
    ("ci", "ci"),
    ("completion", "completion"),
    ("config", "config"),
    ("dedupe", "dedupe"),
    ("deny-scripts", "deny-scripts"),
    ("deprecate", "deprecate"),
    ("diff", "diff"),
    ("dist-tag", "dist-tag"),
    ("docs", "docs"),
    ("doctor", "doctor"),
    ("edit", "edit"),
    ("exec", "exec"),
    ("explain", "explain"),
    ("explore", "explore"),
    ("find-dupes", "find-dupes"),
    ("fund", "fund"),
    ("get", "get"),
    ("help", "help"),
    ("help-search", "help-search"),
    ("init", "init"),
    ("install", "install"),
    ("install-ci-test", "install-ci-test"),
    ("install-scripts", "install-scripts"),
    ("install-test", "install-test"),
    ("link", "link"),
    ("ll", "ll"),
    ("login", "login"),
    ("logout", "logout"),
    ("ls", "ls"),
    ("org", "org"),
    ("outdated", "outdated"),
    ("owner", "owner"),
    ("pack", "pack"),
    ("patch", "patch"),
    ("ping", "ping"),
    ("pkg", "pkg"),
    ("prefix", "prefix"),
    ("profile", "profile"),
    ("prune", "prune"),
    ("publish", "publish"),
    ("query", "query"),
    ("rebuild", "rebuild"),
    ("repo", "repo"),
    ("restart", "restart"),
    ("root", "root"),
    ("run", "run"),
    ("sbom", "sbom"),
    ("search", "search"),
    ("set", "set"),
    ("stage", "stage"),
    ("start", "start"),
    ("stop", "stop"),
    ("team", "team"),
    ("test", "test"),
    ("token", "token"),
    ("trust", "trust"),
    ("undeprecate", "undeprecate"),
    ("uninstall", "uninstall"),
    ("unpublish", "unpublish"),
    ("update", "update"),
    ("version", "version"),
    ("view", "view"),
    ("whoami", "whoami"),
    ("author", "owner"),
    ("home", "docs"),
    ("issues", "bugs"),
    ("info", "view"),
    ("show", "view"),
    ("find", "search"),
    ("add", "install"),
    ("unlink", "uninstall"),
    ("remove", "uninstall"),
    ("rm", "uninstall"),
    ("r", "uninstall"),
    ("un", "uninstall"),
    ("rb", "rebuild"),
    ("list", "ls"),
    ("ln", "link"),
    ("create", "init"),
    ("i", "install"),
    ("it", "install-test"),
    ("cit", "install-ci-test"),
    ("u", "update"),
    ("up", "update"),
    ("c", "config"),
    ("s", "search"),
    ("se", "search"),
    ("tst", "test"),
    ("t", "test"),
    ("ddp", "dedupe"),
    ("v", "view"),
    ("run-script", "run"),
    ("clean-install", "ci"),
    ("clean-install-test", "install-ci-test"),
    ("x", "exec"),
    ("why", "explain"),
    ("la", "ll"),
    ("verison", "version"),
    ("ic", "ci"),
    ("innit", "init"),
    ("in", "install"),
    ("ins", "install"),
    ("inst", "install"),
    ("insta", "install"),
    ("instal", "install"),
    ("isnt", "install"),
    ("isnta", "install"),
    ("isntal", "install"),
    ("isntall", "install"),
    ("install-clean", "ci"),
    ("isntall-clean", "ci"),
    ("hlep", "help"),
    ("dist-tags", "dist-tag"),
    ("upgrade", "update"),
    ("udpate", "update"),
    ("rum", "run"),
    ("sit", "install-ci-test"),
    ("urn", "run"),
    ("ogr", "org"),
];

// Help and completion fall back to a literal topic for unknown names.
pub fn deref(name: &str) -> Option<&'static str> {
    command(name).ok()
}

fn command(name: &str) -> Result<&'static str, &'static str> {
    const UNKNOWN: &str = "EUNKNOWNCOMMAND";
    if name.is_empty() {
        return Err(UNKNOWN);
    }
    // Almost all commands already use their lowercase npm spelling.
    let mut expanded = String::new();
    let normalized = if name.bytes().any(|c| c.is_ascii_uppercase()) {
        expanded.reserve(name.len());
        for ch in name.chars() {
            if ch.is_ascii_uppercase() {
                expanded.push('-');
            }
            expanded.push(ch.to_ascii_lowercase());
        }
        expanded.as_str()
    } else {
        name
    };
    let mut matches = NAMES.iter().filter(|(n, _)| n.starts_with(normalized));
    if let Some((_, command)) = NAMES.iter().find(|(n, _)| *n == normalized) {
        return Ok(command);
    }
    let (_, command) = matches.next().ok_or(UNKNOWN)?;
    if matches.next().is_some() {
        return Err(UNKNOWN);
    }
    Ok(command)
}

pub(crate) fn fetch_number_option(arg: &str) -> bool {
    matches!(arg, "--cache-min" | "--cache-max") || registry_fetch_number(arg)
}

fn registry_fetch_number(arg: &str) -> bool {
    arg.strip_prefix("--").is_some_and(registry_fetch_key)
}

pub(crate) fn registry_fetch_key(arg: &str) -> bool {
    matches!(
        arg,
        "fetch-retries"
            | "fetch-timeout"
            | "fetch-retry-factor"
            | "fetch-retry-mintimeout"
            | "fetch-retry-maxtimeout"
            | "maxsockets"
    )
}

pub(crate) fn exec_config_value(flag: &str) -> bool {
    release_operand(flag)
        || platform_operand(flag)
        || template_operand(flag)
        || matches!(
            flag,
            "--tag"
                | "--pack-destination"
                | "--preid"
                | "--tag-version-prefix"
                | "--message"
                | "--allow-directory"
                | "--allow-file"
                | "--allow-remote"
                | "--depth"
                | "--logs-max"
                | "--scope"
                | "--user-agent"
                | "--node-gyp"
                | "--access"
                | "--audit-level"
                | "--lockfile-version"
                | "--install-strategy"
        )
}

fn exec_takes_value(arg: &str) -> bool {
    if fetch_number_option(arg) || exec_config_value(arg) {
        return true;
    }
    matches!(
        arg,
        "--registry"
            | "--reg"
            | "--userconfig"
            | "--globalconfig"
            | "--cache"
            | "--logs-dir"
            | "--loglevel"
            | "--allow-git"
            | "--allow-scripts"
            | "--omit"
            | "--include"
            | "--only"
            | "--also"
            | "--workspace"
            | "-w"
            | "--package"
            | "--call"
            | "-c"
            | "--script-shell"
            | "--save-prefix"
    )
}

// After normalization, the executable and its arguments are contiguous.
pub fn exec_options_end(args: &[String]) -> usize {
    let mut index = 0;
    while let Some(width) = exec_option_width(&args[index..]) {
        index += width;
    }
    index
}

// Use the same parse for option scanning and execution. In particular,
// npm x -p is --parseable. Only the npx adapter rewrites it to --package.
pub(crate) fn exec_switch(args: &[String]) -> Option<(&str, bool, usize)> {
    let arg = args.first()?.as_str();
    let (key, inline) = arg
        .split_once('=')
        .map_or((arg, None), |(key, value)| (key, Some(value)));
    let (key, negated) = match key {
        "-f" => ("force", false),
        "-p" => ("parseable", false),
        "-y" => ("yes", false),
        "-n" | "--no" => ("yes", true),
        "-E" => ("save-exact", false),
        "-S" => ("save", false),
        "-D" => ("save-dev", false),
        "-P" => ("save-prod", false),
        "-O" => ("save-optional", false),
        "-B" => ("save-bundle", false),
        _ => {
            let key = key.strip_prefix("--")?;
            (
                key.strip_prefix("no-").unwrap_or(key),
                key.starts_with("no-"),
            )
        }
    };
    if !exec_config_switch(key)
        && !matches!(
            key,
            "yes" | "color" | "json" | "parseable" | "offline" | "prefer-offline"
        )
    {
        return None;
    }
    let value = inline.or_else(|| args.get(1).map(String::as_str));
    let (enabled, width) = match value {
        Some(value @ ("true" | "false")) => (value == "true", 1 + usize::from(inline.is_none())),
        _ if inline.is_some() => return None,
        _ => (true, 1),
    };
    Some((key, enabled != negated, width))
}

// npm exec parses these configuration flags on either side of the
// executable. Only the explicit separator protects child arguments.
fn exec_config_switch(key: &str) -> bool {
    matches!(
        key,
        "progress"
            | "timing"
            | "allow-same-version"
            | "commit-hooks"
            | "git-tag-version"
            | "sign-git-commit"
            | "sign-git-tag"
            | "foreground-scripts"
            | "if-present"
            | "init-private"
            | "global-style"
            | "legacy-bundling"
            | "workspaces-update"
            | "include-workspace-root"
            | "production"
            | "dev"
            | "optional"
            | "audit"
            | "fund"
            | "update-notifier"
            | "save"
            | "save-exact"
            | "package-lock-only"
            | "dry-run"
            | "ignore-scripts"
            | "force"
            | "unicode"
            | "prefer-online"
            | "legacy-peer-deps"
            | "strict-allow-scripts"
            | "strict-npmrc"
            | "strict-peer-deps"
            | "bin-links"
            | "package-lock"
            | "install-links"
            | "save-dev"
            | "save-optional"
            | "save-peer"
            | "save-prod"
            | "save-bundle"
            | "long"
            | "all"
            | "engine-strict"
            | "prefer-dedupe"
            | "rebuild-bundle"
            | "format-package-lock"
            | "omit-lockfile-registry-resolved"
    )
}

pub(crate) fn dependency_choice(arg: &str) -> bool {
    matches!(
        arg,
        "--omit" | "--include" | "--only" | "--also" | "--audit-level" | "--install-strategy"
    )
}

pub(crate) fn install_choice(arg: &str) -> bool {
    matches!(arg, "--access" | "--lockfile-version") || dependency_choice(arg)
}

pub(crate) fn reset_install_choice(arg: &str) -> bool {
    matches!(
        arg,
        "--no-only"
            | "--no-also"
            | "--no-access"
            | "--no-audit-level"
            | "--no-lockfile-version"
            | "--no-before"
            | "--no-depth"
            | "--no-min-release-age"
    )
}

// A missing choice is validated as true by nopt. Never consume -- as
// the value or interpret the following child arguments as npm switches.
pub(crate) fn exec_missing_choice(arg: &str, tail: &[String]) -> bool {
    install_choice(arg) && tail.first().is_none_or(|next| next == "--")
}

// Template values also reach lifecycle children via npm_config_*.
pub(crate) fn template_operand(arg: &str) -> bool {
    matches!(arg, "--init-license" | "--init-type" | "--init-version")
}

// nopt-lib.js parse() recognizes a following switch only when one or two
// dashes precede a non-dash. A longer run with text is a String operand.
pub(crate) fn string_operand(value: &str) -> bool {
    value == "-"
        || !value.starts_with('-')
        || value.starts_with("---") && !value.trim_start_matches('-').is_empty()
}

// nopt consumes a switch as a [String, Array] package value. A plain
// String call uses the narrower string lookahead. Neither consumes --.
pub(crate) fn run_exec_operand(flag: &str, value: &str) -> bool {
    if flag == "--package" {
        !is_separator(value)
    } else {
        string_operand(value)
    }
}

pub(crate) fn is_separator(value: &str) -> bool {
    value.starts_with("--") && value.bytes().all(|b| b == b'-')
}

pub(crate) fn pack_string(arg: &str) -> bool {
    matches!(
        arg,
        "--tag" | "--scope" | "--user-agent" | "--save-prefix" | "--pack-destination"
    )
}

// nopt leaves a switch or separator in argv. A separator supplies
// true for a String option, unlike the empty value before another flag.
fn bare_script_string(arg: &str, next: Option<&String>) -> Option<&'static str> {
    if !pack_string(arg) && !template_operand(arg) {
        return None;
    }
    match next.map(String::as_str) {
        Some("--") if arg != "--init-version" => Some("=true"),
        Some(value) if string_operand(value) => None,
        _ => Some("="),
    }
}

// A literal null resets a nullable dependency option even in negated form.
fn exec_null_dependency(args: &[String]) -> Option<(&str, usize)> {
    let arg = args.first()?.as_str();
    let (flag, width) = if let Some(flag) = arg.strip_suffix("=null") {
        (flag, 1)
    } else if args.get(1).is_some_and(|value| value == "null") {
        (arg, 2)
    } else {
        return None;
    };
    match flag {
        "--production" | "--no-production" => Some(("--production=null", width)),
        "--optional" | "--no-optional" => Some(("--optional=null", width)),
        _ => None,
    }
}

fn exec_option_width(args: &[String]) -> Option<usize> {
    if let Some((_, _, width)) = exec_switch(args) {
        return Some(width);
    }
    let arg = args.first()?.as_str();
    match arg {
        "--" => None,
        "--prefix" | "-C" => Some(2.min(args.len())),
        _ if exec_missing_choice(arg, &args[1..]) => Some(1),
        _ if exec_takes_value(arg) => Some(2.min(args.len())),
        _ if arg.starts_with('-') => Some(1),
        _ => None,
    }
}

// npm x parses display and offline settings up to --, even after the
// executable. The npx adapter already inserts -- before that executable.
// Workspace options before the delimiter select npm's execution targets.
fn collect_exec_options(args: &mut Vec<String>, start: usize) -> Result<usize, String> {
    if !args[start + 1..].iter().any(|arg| arg.starts_with('-')) {
        return Ok(start);
    }
    let mut tail = args.split_off(start).into_iter();
    let mut child = Vec::with_capacity(tail.len());
    while let Some(arg) = tail.as_slice().first() {
        if arg == "--" {
            child.extend(tail.skip(1));
            break;
        }
        if let Some((flag, width)) = exec_null_dependency(tail.as_slice()) {
            args.push(flag.into());
            let _ = tail.nth(width - 1);
            continue;
        }
        let option = version_assignment(tail.as_slice())
            .or_else(|| negated_script_string(tail.as_slice(), false));
        if let Some((flag, width)) = option {
            args.push(flag);
            let _ = tail.nth(width - 1);
            continue;
        }
        if let Some(suffix) = bare_script_string(arg, tail.as_slice().get(1)) {
            args.push(format!("{arg}{suffix}"));
            tail.next();
            continue;
        }
        if project_path_option(arg) {
            let width = exec_option_width(tail.as_slice()).unwrap_or(1);
            let index = args.len();
            args.extend(tail.by_ref().take(width));
            bind_exec_path(args, index)?;
            continue;
        }
        let level = match arg.as_str() {
            "-s" | "--silent" => Some("silent"),
            "-q" | "--quiet" => Some("warn"),
            _ => log_shorthand(arg),
        };
        if let Some(level) = level {
            args.push(format!("--loglevel={level}"));
            let _ = tail.next();
            continue;
        }
        if help_flag(arg) && tail.as_slice().get(1).is_none_or(|next| next != "false") {
            args.extend(tail.by_ref().take(1));
            continue;
        }
        if matches!(arg.as_str(), "--color=always" | "--no-color=always") {
            args.extend(tail.by_ref().take(1));
            continue;
        }
        if matches!(arg.as_str(), "--color" | "--no-color")
            && tail.as_slice().get(1).is_some_and(|v| v == "always")
        {
            args.push("--color=always".into());
            let _ = tail.nth(1);
            continue;
        }
        if let Some((key, enabled, width)) = exec_switch(tail.as_slice())
            && (exec_config_switch(key)
                || matches!(
                    key,
                    "json" | "parseable" | "offline" | "prefer-offline" | "color"
                ))
        {
            args.push(format!("--{key}={enabled}"));
            let _ = tail.nth(width - 1);
            continue;
        }
        // A trailing choice has no operand. Keep a separator when lifting
        // it ahead of the binary so the binary cannot become its value.
        if exec_missing_choice(arg, &tail.as_slice()[1..]) {
            args.push(arg.clone());
            args.push("--".into());
            child.extend(tail.skip(2));
            break;
        }
        let width = exec_option_width(tail.as_slice()).unwrap_or(1);
        if matches!(arg.as_str(), "--workspace" | "-w")
            && tail.as_slice().get(1).is_none_or(|v| v == "--")
        {
            args.push("--workspace=true".into());
            tail.next();
            continue;
        }
        if matches!(
            arg.split('=').next(),
            Some("--workspaces" | "--no-workspaces")
        ) {
            let index = args.len();
            let separate = !arg.contains('=')
                && tail
                    .as_slice()
                    .get(1)
                    .is_some_and(|v| matches!(v.as_str(), "true" | "false" | "null"));
            args.extend(tail.by_ref().take(1 + usize::from(separate)));
            bind_workspace_switch(args, index);
            continue;
        }
        if matches!(arg.as_str(), "--global=false" | "--no-global") {
            tail.next();
            continue;
        }
        let scope = matches!(arg.as_str(), "--workspace" | "-w" | "-ws")
            || arg.starts_with("--workspace=")
            || arg.starts_with("-w=")
            || matches!(arg.as_str(), "--global" | "-g" | "--location=global");
        let key = arg.split('=').next().unwrap();
        if scope
            || dependency_choice(key)
            || reset_install_choice(arg)
            || exec_config_value(key)
            || key == "--save-prefix"
            || (matches!(arg.as_str(), "--package" | "--call" | "-c" | "--loglevel")
                && width == 2
                && !tail.as_slice()[1].starts_with('-'))
            || arg.starts_with("--package=")
            || arg.starts_with("--call=")
            || arg.starts_with("-c=")
            || arg.starts_with("--loglevel=")
        {
            args.extend(tail.by_ref().take(width));
        } else {
            child.extend(tail.by_ref().take(width));
        }
    }
    let end = args.len();
    args.extend(child);
    Ok(end)
}

fn project_path_option(arg: &str) -> bool {
    matches!(
        arg.split('=').next(),
        Some("--userconfig" | "--globalconfig" | "--cache" | "--node-gyp")
    )
}

fn bind_exec_path(args: &mut Vec<String>, index: usize) -> Result<(), String> {
    if !args[index].contains('=')
        && args
            .get(index + 1)
            .is_some_and(|next| next.starts_with('-'))
    {
        return Err(format!("EUSAGE: Missing value for {}", args[index]));
    }
    bind_local_option(args, index, false)
}

fn bind_local_option(args: &mut Vec<String>, index: usize, run: bool) -> Result<(), String> {
    let (flag, inline) = args[index]
        .split_once('=')
        .map_or((args[index].as_str(), None), |(key, v)| (key, Some(v)));
    let path_option = matches!(
        flag,
        "--userconfig" | "--globalconfig" | "--cache" | "--node-gyp" | "--extension-file"
    );
    if !path_option && flag != "--registry" {
        return Ok(());
    }
    let value = inline
        .or_else(|| {
            args.get(index + 1)
                .map(String::as_str)
                .filter(|v| *v != "--")
        })
        .ok_or_else(|| format!("EUSAGE: Missing value for {flag}"))?;
    if flag == "--extension-file" && inline.is_none() && value.starts_with('-') {
        return Err("EUSAGE: Missing value for --extension-file".into());
    }
    if run && flag == "--registry" && inline.is_none() && value.starts_with('-') {
        return Err("EUSAGE: Missing value for --registry".into());
    }
    // Resolve relative file and directory options before --prefix can change cwd.
    // Home and environment expansion belong to the typed config parser.
    let value = value.trim_matches(modpkg_config::typed_field::js_space);
    let path = if flag == "--registry"
        || flag == "--extension-file" && matches!(value, "false" | "null")
        || value.starts_with("~/")
        || value.starts_with("~\\")
        || value.contains("${")
    {
        value.to_owned()
    } else {
        // nopt's validatePath resolves an explicit empty operand to cwd.
        std::path::absolute(if value.is_empty() { "." } else { value })
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned()
    };
    let separate = inline.is_none();
    args[index] = format!("{flag}={path}");
    if separate {
        args.remove(index + 1);
    }
    Ok(())
}

// Workspace selection precedes command-specific flag parsing. Normalize
// explicit booleans only where the scanner has identified an option.
fn bind_workspace_switch(args: &mut Vec<String>, index: usize) {
    let arg = args[index].as_str();
    let (key, inline) = arg
        .split_once('=')
        .map_or((arg, None), |(key, value)| (key, Some(value)));
    let name = match key {
        "--workspaces" | "--no-workspaces" => "workspaces",
        "--include-workspace-root" | "--no-include-workspace-root" => "include-workspace-root",
        _ => return,
    };
    let value = inline.or_else(|| args.get(index + 1).map(String::as_str));
    // Only workspaces has a nullable boolean definition. Bind null so
    // subsequent command parsers cannot treat it as a package or event.
    if name == "workspaces" && value == Some("null") && inline.is_none() {
        args[index] = "--workspaces=null".into();
        args.remove(index + 1);
        return;
    }
    let Some(value @ ("true" | "false")) = value else {
        return;
    };
    let enabled = (value == "true") != key.starts_with("--no-");
    let separate = inline.is_none();
    args[index] = format!("--{name}={enabled}");
    if separate {
        args.remove(index + 1);
    }
}

fn expand_group(args: &mut Vec<String>, index: usize) {
    // nopt removes the leading dashes before resolving an exact shorthand.
    // Keep the existing one-dash handling for each command and its operands.
    if let Some(name) = args[index].strip_prefix("--")
        && let Some(key) = name.split('=').next()
        && key.len() == 1
        && !modpkg_cli::npx::npm_shorthand(key).is_empty()
    {
        args[index].remove(0);
    }
    if args[index] == "-L" || args[index].starts_with("-L=") {
        args[index].replace_range(..2, "--location");
    } else if args[index] == "-a" || args[index].starts_with("-a=") {
        args[index].replace_range(..2, "--all");
    } else if let Some(flags) = modpkg_config::expand_cli_group(&args[index]) {
        args.splice(index..=index, flags);
    }
}

// In npm's definitions, -C is the shorthand for --prefix. Expand it
// only at option positions, never in script arguments or option values.
fn expand_prefix(args: &mut [String]) {
    let (arg, rest) = args.split_first_mut().unwrap();
    // nopt gives a bare String option the empty string and reprocesses
    // a following flag. Never swallow --dry-run as a saved version prefix.
    if arg == "--save-prefix" && rest.first().is_none_or(|next| !string_operand(next)) {
        arg.push('=');
    }
    if arg == "-C" || arg.starts_with("-C=") {
        arg.replace_range(..2, "--prefix");
    }
}

// nopt's [null, Boolean, String] browser definition consumes a following
// long fund option as a string. Keep --no-browser disabled and never
// treat that string as an executable. Global transport flags stay intact.
fn bind_fund_browser(args: &mut Vec<String>, index: usize) {
    let negated = match args[index].as_str() {
        "--browser" => false,
        "--no-browser" => true,
        _ => return,
    };
    let Some(value) = args.get(index + 1) else {
        return;
    };
    let option = value.split('=').next().unwrap_or_default();
    if matches!(value.as_str(), "true" | "false") {
        args[index] = format!("--browser={}", (value == "true") != negated);
    } else if !negated || !matches!(option, "--json" | "--which" | "--unicode") {
        return;
    }
    args.remove(index + 1);
}

fn init_operand(arg: &str) -> bool {
    matches!(
        arg,
        "--scope"
            | "--init.author.name"
            | "--init.author.email"
            | "--init.author.url"
            | "--init.license"
            | "--init.version"
            | "--init-version"
            | "--init-author-name"
            | "--init-author-email"
            | "--init-author-url"
            | "--init-license"
            | "--init-type"
    )
}

pub(crate) fn version_operand(arg: &str) -> bool {
    matches!(arg, "--message" | "-m" | "--preid" | "--tag-version-prefix")
}

// nopt String options leave another switch for the next iteration. A
// literal separator also stays in argv, but supplies true instead of "".
fn version_assignment(args: &[String]) -> Option<(String, usize)> {
    let raw = args.first()?.as_str();
    let (key, inline) = raw
        .split_once('=')
        .map_or((raw, None), |(key, value)| (key, Some(value)));
    let (key, value, width) = version_value(key, inline, args.get(1).map(String::as_str))?;
    Some((format!("{key}={value}"), width))
}

pub(crate) fn version_value<'a>(
    flag: &str,
    inline: Option<&'a str>,
    next: Option<&'a str>,
) -> Option<(&'static str, &'a str, usize)> {
    let key = match flag {
        "--message" | "-m" | "--no-message" => "--message",
        "--preid" | "--no-preid" => "--preid",
        "--tag-version-prefix" | "--no-tag-version-prefix" => "--tag-version-prefix",
        _ => return None,
    };
    let (value, width) = string_value(flag, inline, next)?;
    Some((key, value, width))
}

pub(crate) fn string_value<'a>(
    flag: &str,
    inline: Option<&'a str>,
    next: Option<&'a str>,
) -> Option<(&'a str, usize)> {
    if flag.starts_with("--no-") {
        return negated_value(inline, next);
    }
    Some(match (inline, next) {
        (Some(value), _) => (value, 1),
        (None, Some(value)) if is_separator(value) => ("true", 1),
        (None, Some(value)) if string_operand(value) => (value, 2),
        _ => ("", 1),
    })
}

pub(crate) fn release_operand(arg: &str) -> bool {
    matches!(
        arg,
        "--before" | "--min-release-age" | "--min-release-age-exclude"
    )
}

pub(crate) fn platform_operand(arg: &str) -> bool {
    matches!(arg, "--os" | "--cpu" | "--libc")
}

fn install_operand(arg: &str) -> bool {
    release_operand(arg)
        || platform_operand(arg)
        || matches!(arg, "--install-strategy" | "--depth" | "--extension-file")
}

fn diff_operand(arg: &str) -> bool {
    matches!(
        arg,
        "--diff" | "--diff-unified" | "--diff-src-prefix" | "--diff-dst-prefix"
    )
}

fn takes_value(arg: &str) -> bool {
    exec_takes_value(arg)
        || version_operand(arg)
        || init_operand(arg)
        || install_operand(arg)
        || diff_operand(arg)
        || matches!(
            arg,
            "--audit-level"
                | "--node-gyp"
                | "--userconfig"
                | "--globalconfig"
                | "--tag"
                | "--otp"
                | "--only"
                | "--also"
                | "--omit"
                | "--include"
                | "--lockfile-version"
                | "--viewer"
                | "--shell"
                | "--sbom-format"
                | "--sbom-type"
                | "--to"
                | "--edit-dir"
                | "--patches-dir"
                | "--searchlimit"
                | "--searchopts"
                | "--searchexclude"
                | "--expect-result-count"
                | "--location"
                | "--global-ignore-file"
        )
}

// The subcommand is the first positional argument, including when a
// global option precedes it. Never consume the value as a command name.
pub fn stage_action(args: &[String]) -> Option<&str> {
    let mut it = args.iter().map(String::as_str).peekable();
    while let Some(arg) = it.next() {
        if arg == "--" {
            return it.next();
        }
        if !arg.starts_with('-') {
            return Some(arg);
        }
        if help_flag(arg) && !arg.contains('=') {
            it.next_if_eq(&"true");
        } else if takes_value(arg) || arg == "--prefix" {
            it.next();
        }
    }
    None
}

pub fn checks_cli_options(command: &str) -> bool {
    matches!(
        command,
        "ls" | "ll"
            | "get"
            | "set"
            | "help-search"
            | "explore"
            | "sbom"
            | "patch"
            | "diff"
            | "query"
            | "explain"
            | "pkg"
            | "exec"
            | "run"
            | "test"
            | "start"
            | "stop"
            | "restart"
            | "prefix"
            | "root"
            | "init"
    )
}

pub(crate) fn unknown_option(arg: &str) -> Option<&str> {
    let flag = arg.strip_prefix("--")?.split('=').next()?;
    let key = flag.trim_start_matches("no-");
    // nopt expands exact loglevel aliases before stripping no-. A
    // negated alias instead sets an unknown boolean of the same name.
    if key != flag && matches!(modpkg_cli::npx::npm_shorthand(key), ["--loglevel", _]) {
        return Some(key);
    }
    if key.is_empty()
        || modpkg_config::valid_option(key)
        || !modpkg_cli::npx::npm_shorthand(key).is_empty()
    {
        return None;
    }
    Some(key)
}

// nopt reports names only, including repeated unknown options. Do not
// inspect literal arguments, known option values or assignment payloads.
pub fn cli_unknowns<'a>(command: &str, args: &'a [String]) -> Vec<&'a str> {
    let args = if command == "exec" {
        &args[..exec_options_end(args)]
    } else {
        args
    };
    let mut unknown = Vec::new();
    let mut iter = args.iter().map(String::as_str);
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        if takes_value(arg) || matches!(arg, "--prefix" | "-C") {
            if iter.next() == Some("--") {
                break;
            }
        } else if matches!(
            (command, arg),
            ("exec", "--no" | "--no-install")
                | (
                    "init" | "run" | "test" | "start" | "stop" | "restart",
                    "--no"
                )
        ) {
            continue;
        } else if let Some(key) = unknown_option(arg) {
            unknown.push(key);
        }
    }
    unknown
}

pub(crate) fn help_flag(flag: &str) -> bool {
    matches!(
        flag.strip_suffix("=true").unwrap_or(flag),
        "--help" | "--usage" | "-?" | "-H" | "-h"
    )
}

// The caller supplies the option portion only, stopping before -- and
// before an executable in exec. Trust owns its subcommand-specific usage.
pub fn usage_requested(args: &[String]) -> bool {
    let Some((cmd, options)) = args.split_first() else {
        return false;
    };
    if cmd == "trust" || deref(cmd).is_none() {
        return false;
    }
    let mut requested = false;
    let mut it = options.iter().peekable();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            flag if help_flag(flag) => {
                requested =
                    flag.ends_with("=true") || it.next_if(|s| s.as_str() == "false").is_none();
            }
            "--no-usage" | "--usage=false" | "--help=false" => requested = false,
            flag if flag == "--prefix" || takes_value(flag) => {
                it.next();
            }
            _ => {}
        }
    }
    requested
}

// npm's color definition accepts the literal "always" as well as booleans.
fn color_operand(value: &str) -> bool {
    matches!(value, "true" | "false" | "always")
}

// nopt also binds a literal null for nullable booleans. During command
// discovery the operand must never become the command itself.
fn nullable_boolean(flag: &str) -> bool {
    matches!(
        flag,
        "--production"
            | "--no-production"
            | "--optional"
            | "--no-optional"
            | "--expect-results"
            | "--no-expect-results"
    )
}

fn project_boolean(flag: &str) -> bool {
    matches!(flag, "-S" | "-E" | "-B" | "-O" | "-P" | "-D" | "-p" | "-f")
        || matches!(
            flag.strip_prefix("--no-")
                .or_else(|| flag.strip_prefix("--")),
            Some(
                "save"
                    | "diff-name-only"
                    | "diff-no-prefix"
                    | "diff-ignore-all-space"
                    | "diff-text"
                    | "description"
                    | "link"
                    | "desc"
                    | "allow-same-version"
                    | "commit-hooks"
                    | "git-tag-version"
                    | "sign-git-commit"
                    | "sign-git-tag"
                    | "save-exact"
                    | "save-bundle"
                    | "save-optional"
                    | "save-dev"
                    | "save-peer"
                    | "save-prod"
                    | "package-lock-only"
                    | "workspaces"
                    | "include-workspace-root"
                    | "if-present"
                    | "init-private"
                    | "ignore-scripts"
                    | "foreground-scripts"
                    | "workspaces-update"
                    | "update-notifier"
                    | "force"
                    | "offline"
                    | "audit"
                    | "fund"
                    | "bin-links"
                    | "package-lock"
                    | "strict-peer-deps"
                    | "legacy-peer-deps"
                    | "legacy-bundling"
                    | "global-style"
                    | "prefer-offline"
                    | "prefer-online"
                    | "engine-strict"
                    | "install-links"
                    | "dry-run"
                    | "prefer-dedupe"
                    | "strict-npmrc"
                    | "rebuild-bundle"
                    | "strict-allow-scripts"
                    | "dangerously-allow-all-scripts"
                    | "allow-unused-patches"
                    | "ignore-patch-failures"
                    | "format-package-lock"
                    | "omit-lockfile-registry-resolved"
                    | "dev"
                    | "production"
                    | "optional"
                    | "long"
                    | "parseable"
                    | "json"
            )
        )
}

fn install_preference(flag: &str, local_config: bool) -> bool {
    let key = flag
        .strip_prefix("--no-")
        .or_else(|| flag.strip_prefix("--"));
    let shared = matches!(
        key,
        Some("offline" | "prefer-offline" | "prefer-online" | "ignore-scripts" | "audit" | "fund")
    );
    // Keep graph and lock preferences available to tree inspection.
    shared
        || (local_config
            && matches!(
                key,
                Some(
                    "foreground-scripts"
                        | "bin-links"
                        | "package-lock"
                        | "strict-peer-deps"
                        | "legacy-peer-deps"
                )
            ))
}

// npm accepts these shared preferences even when the command has no
// fetch, script or install report to configure. Leave operands untouched.
fn consume_install_preferences(args: &mut Vec<String>, command: &str) {
    let irrelevant = |flag: &str| {
        if matches!(flag, "--dry-run" | "--no-dry-run") {
            // pkg may edit package.json. Never discard a write guard there.
            return command != "pkg";
        }
        command != "query" && install_preference(flag, matches!(command, "prefix" | "root" | "pkg"))
    };
    let mut literal = false;
    let mut operand = false;
    let mut boolean = false;
    args.retain(|arg| {
        literal |= arg == "--";
        if literal || std::mem::take(&mut operand) {
            return true;
        }
        if std::mem::take(&mut boolean) && matches!(arg.as_str(), "true" | "false") {
            return false;
        }
        operand = takes_value(arg) || matches!(arg.as_str(), "--prefix" | "-C");
        if let Some((flag, value)) = arg.split_once('=') {
            return !irrelevant(flag) || !matches!(value, "true" | "false");
        }
        boolean = irrelevant(arg);
        !boolean
    });
}

// Read-only commands still parse npm's save flags and enforce conflicts.
// Keep these out of positional filters, including leading shorthand values.
pub(crate) fn inspection_save(flag: &str) -> Option<(&str, bool)> {
    let key = if let Some(name) = flag.strip_prefix("--") {
        name
    } else {
        let [long] = modpkg_cli::npx::npm_shorthand(flag.strip_prefix('-')?) else {
            return None;
        };
        long.strip_prefix("--")?
    };
    let (name, negated) = modpkg_cli::npx::npm_negation(key);
    matches!(
        name,
        "save"
            | "save-exact"
            | "save-bundle"
            | "save-dev"
            | "save-optional"
            | "save-peer"
            | "save-prod"
    )
    .then_some((name, negated))
}

fn inspection_boolean(flag: &str) -> bool {
    inspection_save(flag).is_some()
        || matches!(
            flag.strip_prefix("--no-")
                .or_else(|| flag.strip_prefix("--")),
            Some(
                "json"
                    | "all"
                    | "long"
                    | "parseable"
                    | "unicode"
                    | "link"
                    | "install-links"
                    | "package-lock-only"
                    | "expect-results"
                    | "workspaces"
                    | "include-workspace-root"
            )
        )
}

fn registry_switch(key: &str) -> bool {
    matches!(
        key,
        "offline"
            | "prefer-online"
            | "prefer-offline"
            | "color"
            | "unicode"
            | "parseable"
            | "long"
            | "json"
    )
}

fn registry_flag(flag: &str) -> bool {
    flag.strip_prefix("--no-")
        .or_else(|| flag.strip_prefix("--"))
        .is_some_and(registry_switch)
}

// Bind boolean values once before diagnostics and command dispatch. A
// value-taking option and the child's argument tail are both opaque.
fn project_options(args: &mut Vec<String>, run: bool, inspect: bool, install: bool, command: &str) {
    let registry = matches!(command, "view" | "outdated" | "search" | "ping");
    let mut read = 0;
    let mut write = 0;
    let mut skip_value = false;
    while read < args.len() {
        // nopt supplies "true" for a missing workspace operand, without
        // consuming a literal separator or a forwarded command argument.
        if !skip_value
            && matches!(command, "ls" | "ll" | "query" | "explain")
            && matches!(args[read].as_str(), "-w" | "--workspace")
            && args.get(read + 1).is_none_or(|next| next == "--")
        {
            args[read].push_str("=true");
        }
        let flag = &mut args[read];
        if flag == "--" {
            break;
        }
        let opaque = skip_value;
        skip_value = !opaque && (flag == "--prefix" || takes_value(flag));
        if !opaque && run && (flag == "-p" || flag.starts_with("-p=")) {
            flag.replace_range(..2, "--parseable");
        }
        if !opaque && flag.starts_with("-f=") {
            flag.replace_range(..2, "--force");
        }
        let nullable = nullable_boolean(flag)
            || (install && matches!(flag.as_str(), "--yes" | "--no-yes" | "-y" | "-n" | "--no"));
        let color = (run || inspect || install || command == "pkg" || registry)
            && matches!(flag.as_str(), "--color" | "--no-color");
        let boolean = (install
            && matches!(
                flag.as_str(),
                "--yes"
                    | "--no-yes"
                    | "-y"
                    | "-n"
                    | "--no"
                    | "--all"
                    | "--no-all"
                    | "-l"
                    | "--progress"
                    | "--no-progress"
                    | "--unicode"
                    | "--no-unicode"
            ))
            || (registry && registry_flag(flag))
            || if inspect {
                inspection_boolean(flag)
                    || (command != "outdated"
                        && crate::commands::ls::listing_boolean(flag).is_some())
            } else {
                command != "ping" && project_boolean(flag)
            };
        let bind = !opaque
            && (color || boolean)
            && args.get(read + 1).is_some_and(|s| {
                if color {
                    color_operand(s)
                } else {
                    matches!(s.as_str(), "true" | "false") || nullable && s == "null"
                }
            });
        if write != read {
            args.swap(write, read);
        }
        read += 1;
        if bind {
            let value = std::mem::take(&mut args[read]);
            let flag = &mut args[write];
            if flag == "-f" {
                *flag = "--force".into();
            }
            flag.push('=');
            flag.push_str(&value);
            read += 1;
        }
        // Bind explicit negated Booleans. Registry reads also need bare
        // --no-* switches, because their loader takes positive assignments.
        if !opaque && let Some(option) = args[write].strip_prefix("--no-") {
            let pair = option.split_once('=');
            let (key, value) = pair.unwrap_or((option, "true"));
            let registry_flag = registry && registry_switch(key);
            if matches!(value, "true" | "false")
                && (registry_flag
                    || (pair.is_some()
                        && (matches!(key, "workspaces" | "include-workspace-root") || inspect)))
            {
                args[write] = format!("--{key}={}", value == "false");
            }
        }
        write += 1;
    }
    args.drain(write..read);
}

// When a command does not consume a leading option itself, it may still
// be the subject of a usage request. Check the same boundaries as dispatch
// before accepting any additional option forms.
fn requests_usage(args: &mut [String], index: usize, command: &str) -> bool {
    args[..=index].rotate_right(1);
    let end = if command == "exec" {
        1 + exec_options_end(&args[1..])
    } else {
        args.iter()
            .position(|arg| arg == "--")
            .unwrap_or(args.len())
    };
    let requested = usage_requested(&args[..end]);
    args[..=index].rotate_left(1);
    requested
}

// nopt's nullable String and list definitions consume a flag-shaped
// operand. Bind it before command-wide --version, --help or --json checks.
fn bind_config_values(args: &mut Vec<String>) {
    use modpkg_cli::npx::{completion_takes_value, npm_array, nullable_string, string_flag};

    let mut i = match args.as_slice() {
        [cmd, action, ..]
            if matches!(cmd.as_str(), "config" | "c")
                && matches!(action.as_str(), "get" | "list" | "ls") =>
        {
            2
        }
        [cmd, ..] if cmd == "get" => 1,
        _ => return,
    };
    while i + 1 < args.len() && args[i] != "--" {
        let flag = &args[i];
        let value = &args[i + 1];
        if value == "--" {
            break;
        }
        if value.starts_with('-')
            && flag
                .strip_prefix("--")
                .is_some_and(|key| nullable_string(key) || npm_array(key))
        {
            let value = args.remove(i + 1);
            args[i].push('=');
            args[i].push_str(&value);
        } else if flag.starts_with('-')
            && ((completion_takes_value(flag) && (!string_flag(flag) || !value.starts_with('-')))
                || modpkg_cli::npx::boolean_operand(flag, value))
        {
            i += 1;
        }
        i += 1;
    }
}

// lib/npm.js resolves the CLI-only version switch before executing a
// command. Remove disabled switches too, so they don't become operands.
pub fn take_version(args: &mut Vec<String>, versions: &mut bool) -> bool {
    // nopt treats a standalone run of two or more hyphens as the
    // separator. Canonicalize only the first, leaving child argv untouched.
    let mut has_version = false;
    for arg in args.iter_mut() {
        if is_separator(arg) {
            arg.truncate(2);
            break;
        }
        has_version |= arg.starts_with('-') && arg.contains('v');
    }
    bind_config_values(args);
    if !has_version {
        return false;
    }
    let mut enabled = false;
    let mut read = 0;
    let mut write = 0;
    while read < args.len() && args[read] != "--" {
        if args[read].starts_with('-')
            && args[read].contains('v')
            && let Some(flags) = modpkg_config::expand_cli_group(&args[read])
        {
            args.splice(read..=read, flags);
        }
        let arg = args[read].as_str();
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg, None), |(key, value)| (key, Some(value)));
        let switch = match flag {
            "-v" | "--v" => Some(("version", false)),
            _ => flag.strip_prefix("--").map(modpkg_cli::npx::npm_negation),
        };
        if let Some((key @ ("version" | "versions"), negated)) = switch {
            let operand = value.or_else(|| args.get(read + 1).map(String::as_str));
            let boolean = operand.filter(|v| matches!(*v, "true" | "false"));
            let selected = (boolean != Some("false")) != negated;
            if key == "versions" {
                *versions = selected;
            } else {
                enabled = selected;
            }
            read += 1 + usize::from(value.is_none() && boolean.is_some());
            continue;
        }
        let next = args.get(read + 1).filter(|s| *s != "--");
        let pair = next.is_some_and(|v| {
            if v.starts_with('-') && modpkg_cli::npx::string_flag(arg) {
                return false;
            }
            takes_value(arg)
                || (arg == "--no-script-shell" && shell_operand(v))
                || matches!(arg, "--prefix" | "-C" | "-L")
                || (matches!(arg, "--browser" | "--no-browser")
                    && modpkg_cli::npx::mixed_operand("browser", v))
        });
        for _ in 0..=usize::from(pair) {
            if read != write {
                args.swap(write, read);
            }
            write += 1;
            read += 1;
        }
    }
    if write != read {
        args.drain(write..read);
    }
    enabled
}

// Look through consecutive typed options before routing a config command.
// Stop at the first positional, even when "get" occurs in a child's argv.
fn config_after_flags(args: &[String]) -> bool {
    matches!(
        modpkg_cli::npx::first_positional(args).and_then(deref),
        Some("config" | "get")
    )
}

// nopt parses a negated [null, String] option as a boolean with an
// optional string operand. Short flags stay flags. A command name or
// long flag can itself be the shell, even before command discovery.
fn shell_operand(value: &str) -> bool {
    !value.is_empty() && (!value.starts_with('-') || value.starts_with("--") || value == "-")
}

// nopt accepts an explicit choice even after a negated nullable option.
fn normalize_lockfile_choice(args: &mut [String]) {
    let value = if args[0] == "--no-lockfile-version" {
        args.get(1).map(String::as_str)
    } else {
        args[0].strip_prefix("--no-lockfile-version=")
    };
    if matches!(value, Some("1" | "2" | "3" | "null")) {
        args[0].replace_range(2..5, "");
    }
}

// nopt parses --no-* as a boolean first, then validates these options
// as plain strings. Keep false distinct from an empty or nullable value.
fn negated_script_string(args: &[String], init: bool) -> Option<(String, usize)> {
    let raw = args.first()?.strip_prefix("--no-")?;
    let (key, inline) = raw
        .split_once('=')
        .map_or((raw, None), |(k, v)| (k, Some(v)));
    let template = init
        && matches!(
            key,
            "init-author-name"
                | "init-author-email"
                | "init.author.name"
                | "init.author.email"
                | "init.license"
        );
    let field = matches!(key, "init-license" | "init-type" | "pack-destination");
    if !template && !field && !matches!(key, "scope" | "tag" | "user-agent" | "save-prefix") {
        return None;
    }
    let (value, width) = negated_value(inline, args.get(1).map(String::as_str))?;
    Some((format!("--{key}={value}"), width))
}

fn negated_value(inline: Option<&str>, next: Option<&str>) -> Option<(&'static str, usize)> {
    match (inline, next) {
        (None, Some("false")) => Some(("true", 2)),
        (None, Some("true")) => Some(("false", 2)),
        (None | Some("true"), _) => Some(("false", 1)),
        (Some("false"), _) => Some(("true", 1)),
        _ => None,
    }
}

fn bind_negated_script_string(args: &mut Vec<String>, index: usize, init: bool) {
    if let Some((flag, width)) = negated_script_string(&args[index..], init) {
        args[index] = flag;
        if width == 2 {
            args.remove(index + 1);
        }
    }
}

fn bind_negated_shell(args: &mut Vec<String>, index: usize) {
    if args[index] != "--no-script-shell" {
        return;
    }
    let Some(value) = args.get(index + 1).filter(|s| shell_operand(s)) else {
        args[index] = "--script-shell=null".into();
        return;
    };
    let separator = value == "--";
    args[index] = if matches!(value.as_str(), "true" | "null") {
        "--script-shell=null".into()
    } else {
        format!("--script-shell={value}")
    };
    // Keep child options beyond a literal separator opaque.
    if !separator {
        args.remove(index + 1);
    }
}

pub(crate) fn log_shorthand(flag: &str) -> Option<&'static str> {
    match flag {
        "-d" | "--d" => Some("info"),
        "--dd" | "--verbose" => Some("verbose"),
        "--ddd" => Some("silly"),
        _ => None,
    }
}

/// Return the original config alias when it immediately followed an
/// unbound CLI option. nopt warns about that token after loading loglevel.
pub fn normalize(args: &mut Vec<String>) -> Result<Option<String>, String> {
    let mut ordinary_command = None;
    if matches!(args.as_slice(), [flag] if help_flag(flag))
        || matches!(args.as_slice(), [flag, value] if help_flag(flag) && value == "true")
    {
        args.truncate(1);
        args[0] = "--help".into();
        return Ok(None);
    }
    if matches!(args.as_slice(), [flag] if matches!(flag.as_str(), "-l" | "--long")) {
        args.insert(0, "help".into());
        return Ok(None);
    }
    if matches!(args.as_slice(), [flag] if matches!(flag.as_str(), "-v" | "--version")) {
        return Ok(None);
    }
    let mut i = 0;
    let mut prefixes = Vec::new();
    let mut first_value = None;
    let mut usage_only = None;
    let mut leading_install = None;
    let mut leading_source = None;
    let mut leading_exec = None;
    let mut leading_version = None;
    let mut leading_read = None;
    let mut leading_script_config = None;
    let mut leading_audit_level = None;
    let mut leading_access = None;
    let mut fetch_numbers_only = true;
    let mut tree_fetch_only = true;
    let mut leading_fetch = None;
    let mut valid_fetch = true;
    let mut leading_shell_reset = false;
    let mut config_ahead = None;
    let mut leading_yes = None;
    let mut leading_location = None;
    let mut leading_path = None;
    let mut leading_pack = None;
    let mut leading_search = None;
    let mut leading_diff = None;
    let mut leading_unknown = None;
    let mut last_unbound = None;
    let mut leading_color = None;
    let mut selectors_only = true;
    let mut tree_values_only = true;
    let mut json_only = true;
    let mut registry_only = true;
    while i < args.len() {
        expand_group(args, i);
        expand_prefix(&mut args[i..]);
        bind_negated_script_string(args, i, true);
        modpkg_config::normalize_cli_flag(&mut args[i])?;
        normalize_lockfile_choice(&mut args[i..]);
        if args[i] == "--no-script-shell" {
            leading_shell_reset = true;
            bind_negated_shell(args, i);
        }
        bind_workspace_switch(args, i);
        // Consume mixed values before looking up a config command. In
        // particular, a browser command can itself be an npm alias.
        if args[i].starts_with('-')
            && let Some(value) = args.get(i + 1)
            && value != "--"
            && (modpkg_cli::npx::boolean_operand(&args[i], value)
                || (modpkg_cli::npx::string_flag(&args[i]) && !value.starts_with('-'))
                || args[i].strip_prefix("--").is_some_and(|key| {
                    modpkg_cli::npx::npm_number(key)
                        || modpkg_cli::npx::nullable_string(key)
                        || modpkg_config::typed_field::npm_path(key)
                        || modpkg_config::typed_field::special_option(key)
                        || modpkg_cli::npx::npm_array(key)
                        || modpkg_cli::npx::npm_choices(key).is_some()
                }))
            && *config_ahead.get_or_insert_with(|| config_after_flags(&args[i + 2..]))
        {
            i += 2;
            continue;
        }
        // Resolve release strings before command lookup. A second option
        // starts a new value, while a negated string can consume a boolean.
        if matches!(
            args[i].as_str(),
            "--preid" | "--tag-version-prefix" | "--no-preid" | "--no-tag-version-prefix"
        ) && let Some((flag, width)) = version_assignment(&args[i..])
        {
            leading_version.get_or_insert(i);
            if width == 2 && !args[i].starts_with("--no-") {
                i += 2;
                continue;
            }
            args[i] = flag;
            if width == 2 {
                args.remove(i + 1);
            }
            i += 1;
            continue;
        }
        // Keep yes/no aliases and boolean operands together while
        // looking for the command. Retain the previous boundary elsewhere.
        if let Some(("yes", _, width)) = exec_switch(&args[i..]) {
            // Leave the original tokens for the selected command's parser.
            if width == 1
                && !args[i].contains('=')
                && args.get(i + 1).is_some_and(|value| value == "null")
            {
                i += 2;
                continue;
            }
            match args[i].as_str() {
                "--yes" | "-y" if width == 2 => {
                    leading_yes.get_or_insert(i + 1);
                }
                "--yes" | "-y" => (),
                flag if flag.starts_with("--") && flag.contains('=') => (),
                _ => {
                    leading_yes.get_or_insert(i);
                }
            }
            i += width;
            continue;
        }
        let a = &mut args[i];
        if project_boolean(a)
            || inspection_boolean(a)
            || matches!(a.as_str(), "-l" | "--progress" | "--no-progress")
        {
            let nullable = nullable_boolean(a);
            i += 1;
            if args
                .get(i)
                .is_some_and(|v| matches!(v.as_str(), "true" | "false") || nullable && v == "null")
            {
                first_value.get_or_insert(i);
                let flag = args[i - 1].as_str();
                registry_only &= registry_flag(flag);
                json_only &= matches!(flag, "--json" | "--no-json");
                let selector = flag
                    .strip_prefix("--no-")
                    .or_else(|| flag.strip_prefix("--"));
                let selector_value = inspection_boolean(flag)
                    || install_preference(flag, false)
                    || matches!(
                        selector,
                        Some("production" | "optional" | "dev" | "dry-run")
                    );
                selectors_only &= selector_value;
                tree_values_only &=
                    selector_value || crate::commands::ls::listing_boolean(flag).is_some();
                i += 1;
            }
            continue;
        }
        if let Some(level) = log_shorthand(a) {
            *a = format!("--loglevel={level}");
            i += 1;
            continue;
        }
        match a.as_str() {
            "-q" | "--quiet" => i += 1,
            "-g" | "--global" | "--no-global" | "--local" => {
                if matches!(a.as_str(), "--local" | "--no-global") {
                    leading_path.get_or_insert(i);
                }
                i += 1;
                if args
                    .get(i)
                    .is_some_and(|v| matches!(v.as_str(), "true" | "false"))
                {
                    leading_path.get_or_insert(i - 1);
                    i += 1;
                }
            }
            "-g=true" | "-g=false" => {
                leading_path.get_or_insert(i);
                i += 1;
            }
            "-s" | "--silent" | "--long" | "-l" | "--dry-run" => i += 1,
            "--timing" | "--no-timing" => {
                i += 1;
                if args
                    .get(i)
                    .is_some_and(|v| matches!(v.as_str(), "true" | "false"))
                {
                    i += 1;
                }
            }
            "--message" | "-m" => {
                leading_version.get_or_insert(i);
                i += 2;
            }
            s if s.starts_with("-m=") => {
                leading_version.get_or_insert(i);
                i += 1;
            }
            s if s.starts_with("-c=") => {
                leading_exec.get_or_insert(i);
                i += 1;
            }
            flag if help_flag(flag) => {
                i += 1;
                if args.get(i).is_some_and(|value| value == "true") {
                    usage_only.get_or_insert(i - 1);
                    args.remove(i);
                }
            }
            "--color" | "--no-color" => {
                leading_color.get_or_insert(i);
                i += 1;
                if args.get(i).is_some_and(|s| color_operand(s)) {
                    i += 1;
                }
            }
            // Values can themselves be commands (e.g. --package run x).
            // Consume the pair before looking up aliases or exec's child boundary.
            "--package" | "--call" | "-c" | "--expect-result-count" => i += 2,
            s if diff_operand(s) => {
                leading_diff.get_or_insert(i);
                i += 2;
            }
            "--searchlimit" | "--searchopts" | "--searchexclude" => {
                leading_search.get_or_insert(i);
                i += 2;
            }
            "--pack-destination" => {
                leading_pack.get_or_insert(i);
                let operand = args.get(i + 1).is_some_and(|s| string_operand(s));
                i += 1 + usize::from(operand);
            }
            "--global-ignore-file" => {
                leading_pack.get_or_insert(i);
                i += 2;
            }
            // Diagnostics accepts logs-max before every command.
            "--logs-max" => i += 2,
            "--cache-min" | "--cache-max" => {
                leading_fetch.get_or_insert(i);
                valid_fetch &= args.get(i + 1).is_some_and(|value| {
                    !value.trim().is_empty() && modpkg_config::typed_field::number(value).is_some()
                });
                i += 2;
            }
            "--access" => {
                leading_access.get_or_insert(i);
                let choices = modpkg_config::typed_field::npm_choices("access").unwrap();
                let value = args.get(i + 1).map(String::as_str);
                if value.is_none_or(|s| !choices.contains(&s)) {
                    usage_only.get_or_insert(i);
                }
                i += 2;
            }
            "--audit-level" => {
                leading_audit_level.get_or_insert(i);
                i += 2;
            }
            s if install_operand(s) => {
                leading_install.get_or_insert(i);
                i += 2;
            }
            s if s
                .strip_prefix("--")
                .is_some_and(modpkg_config::Config::script_number) =>
            {
                leading_script_config.get_or_insert(i);
                // The same transport options are accepted by registry reads.
                // A missing or nonnumeric operand must not unlock a command.
                tree_fetch_only &= registry_fetch_number(s);
                fetch_numbers_only &= registry_fetch_number(s)
                    && args.get(i + 1).is_some_and(|value| {
                        !value.trim().is_empty()
                            && modpkg_config::typed_field::number(value).is_some()
                    });
                i += 2;
            }
            arg if reset_install_choice(arg) => i += 1,
            "--location" => {
                leading_location.get_or_insert(i);
                i += 2;
            }
            "--no-init-version"
            | "--no-init.version"
            | "--no-init-author-url"
            | "--no-init.author.url" => {
                i += 1;
                if args
                    .get(i)
                    .is_some_and(|v| matches!(v.as_str(), "true" | "false"))
                {
                    i += 1;
                }
            }
            s if init_operand(s) => i += 2,
            "--allow-directory" | "--allow-file" | "--allow-git" | "--allow-remote"
            | "--allow-scripts" => {
                leading_source.get_or_insert(i);
                i += 2;
            }
            "--viewer" => {
                usage_only.get_or_insert(i);
                i += 2;
            }
            "--userconfig" | "--globalconfig" => i += 2,
            "--logs-dir" | "--lockfile-version" | "--save-prefix" | "--tag" | "--user-agent"
            | "--loglevel" | "--node-gyp" | "--script-shell" | "--registry" | "--cache" | "-w"
            | "--workspace" | "--omit" | "--include" | "--also" | "--only" => i += 2,
            "--prefix" => {
                let value = args
                    .get(i + 1)
                    .filter(|arg| *arg != "--")
                    .ok_or("Missing prefix")?;
                prefixes.push((i..i + 2, value.clone()));
                i += 2;
            }
            s if s.starts_with("--prefix=") => {
                prefixes.push((i..i + 1, s[9..].to_owned()));
                i += 1;
            }
            _ if a.starts_with("-w=") => i += 1,
            _ if a
                .split_once('=')
                .is_some_and(|(key, _)| project_boolean(key)) =>
            {
                i += 1
            }
            _ if a.starts_with("--") && a.contains('=') => i += 1,
            _ if a.strip_prefix("--").is_some_and(|key| {
                let (name, _) = modpkg_cli::npx::npm_negation(key);
                key == "readonly" || modpkg_cli::npx::npm_boolean(name)
            }) =>
            {
                let (key, _) = modpkg_cli::npx::npm_negation(&a[2..]);
                if modpkg_config::Config::script_boolean(key) {
                    leading_script_config.get_or_insert(i);
                    fetch_numbers_only = false;
                    tree_fetch_only = false;
                } else {
                    leading_read.get_or_insert(i);
                }
                i += 1;
                if args
                    .get(i)
                    .is_some_and(|v| matches!(v.as_str(), "true" | "false"))
                {
                    i += 1;
                }
            }
            _ if unknown_option(a).is_some() => {
                leading_unknown.get_or_insert(i);
                if !a.contains('=') {
                    last_unbound = Some(i);
                }
                i += 1;
                if args
                    .get(i)
                    .is_some_and(|s| matches!(s.as_str(), "true" | "false"))
                {
                    i += 1;
                }
            }
            _ => break,
        }
    }
    if leading_shell_reset && i == args.len() {
        args.clear();
        return Ok(None);
    }
    // nopt returns the first word after a leading -- as the command.
    // Keep the boundary in the argument list so forwarded flags are never
    // reinterpreted while normalizing the command or its leading options.
    if args.get(i).is_some_and(|arg| arg == "--")
        && args.get(i + 1).and_then(|name| deref(name)).is_some()
    {
        if args.len() == i + 2 {
            args.remove(i);
        } else {
            args.swap(i, i + 1);
        }
    }
    // Only these command families have matching boolean consumers.
    // Keep unrelated dispatch (including exec's child boundary) unchanged.
    let mut family = args.get(i).and_then(|s| deref(s));
    // Preserve unknown options for commands with their own configuration
    // validation, including help and completion which skip it by design.
    if let Some(index) = leading_unknown
        && !family.is_some_and(checks_cli_options)
        && !matches!(
            family,
            Some(
                "install"
                    | "config"
                    | "ci"
                    | "update"
                    | "uninstall"
                    | "install-test"
                    | "install-ci-test"
                    | "docs"
                    | "repo"
                    | "bugs"
                    | "fund"
                    | "search"
                    | "view"
                    | "cache"
                    | "help"
                    | "completion"
                    | "outdated"
                    | "pack"
                    | "prune"
                    | "dedupe"
                    | "find-dupes"
                    | "audit"
                    | "ping"
                    | "rebuild"
                    | "owner"
                    | "org"
                    | "team"
                    | "access"
                    | "dist-tag"
            )
        )
    {
        family = None;
        i = index;
        prefixes.retain(|(range, _)| range.end <= i);
    }
    let run = matches!(family, Some("run" | "test" | "start" | "stop" | "restart"));
    let read = matches!(family, Some("config" | "get"));
    let install = matches!(
        family,
        Some("install" | "update" | "uninstall" | "ci" | "install-test" | "install-ci-test")
    );
    let inspect_tree = matches!(family, Some("ls" | "ll" | "query" | "explain"));
    if let Some(index) = leading_access
        && !run
        && !install
        && !read
        && family != Some("exec")
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_audit_level
        && !inspect_tree
        && !read
        && !run
        && !install
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    // Local inspection can report invalid numeric settings without
    // changing the stricter dispatch boundary for executing commands.
    if let Some(index) = leading_script_config
        && !(inspect_tree && tree_fetch_only)
        && !read
        && !run
        && !(fetch_numbers_only
            && (install
                || matches!(
                    family,
                    Some("exec" | "ping" | "view" | "search" | "outdated")
                )))
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_version
        && !read
        && !install
        && !run
        && !matches!(family, Some("version" | "exec" | "init"))
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_read
        && !read
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_yes
        && !inspect_tree
        && !install
        && !read
        && !matches!(
            family,
            Some("exec" | "init" | "run" | "start" | "stop" | "test" | "restart")
        )
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_exec
        && !read
        && !run
        && !install
        && family != Some("exec")
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_diff
        && family != Some("diff")
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_search
        && family != Some("search")
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    let lifecycle = run || install || matches!(family, Some("exec" | "init"));
    if let Some(index) = leading_pack
        && family != Some("pack")
        && !(lifecycle && args[index] == "--pack-destination")
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_fetch
        && !read
        && !run
        && !(valid_fetch && (install || family == Some("exec")))
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    let local_only = matches!(
        family,
        Some("dedupe" | "find-dupes" | "prune" | "fund" | "link")
    );
    let path_command = install
        || run
        || family == Some("init")
        || local_only
        || matches!(
            family,
            Some("root" | "prefix" | "outdated" | "query" | "diff" | "rebuild")
        );
    let registry_scope = matches!(family, Some("view" | "ping" | "search"));
    if let Some(index) = leading_path
        && !registry_scope
        && !path_command
        && family != Some("explain")
        && !matches!(family, Some("config" | "get" | "set" | "pkg" | "ls" | "ll"))
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_location
        && !registry_scope
        && !path_command
        && family != Some("explain")
        && !matches!(family, Some("config" | "get" | "set" | "pkg" | "ls" | "ll"))
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_source
        && !install
        && !matches!(family, Some("init" | "exec"))
        && !(family == Some("link")
            && matches!(
                args[index].as_str(),
                "--allow-directory" | "--allow-file" | "--allow-git" | "--allow-remote"
            ))
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    if let Some(index) = leading_install
        && !(family == Some("link") && args[index] == "--install-strategy")
        && !run
        && !matches!(family, Some("exec" | "init"))
        && (!read || args[index] != "--before")
        && family != Some("outdated")
        && !install
        && !matches!(
            family,
            Some("ls" | "ll" | "explain" | "query" | "dedupe" | "find-dupes" | "prune")
        )
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    let usage = (usage_only.is_some() || first_value.is_some())
        && family.is_some_and(|cmd| requests_usage(args, i, cmd));
    let inspect = inspect_tree || family == Some("outdated");
    if let Some(index) = leading_color
        && !matches!(family, Some("exec" | "init" | "link" | "pack" | "version"))
        && !install
        && !read
        && !inspect
        && !matches!(
            family,
            Some("search" | "view" | "ping" | "pkg" | "root" | "prefix" | "help" | "help-search")
        )
        && !matches!(family, Some("run" | "test" | "start" | "stop" | "restart"))
    {
        usage_only = Some(usage_only.map_or(index, |first| first.min(index)));
    }
    // The help command itself also accepts an explicit viewer before its name.
    let leading_viewer =
        family == Some("help") && usage_only.is_some_and(|index| args[index] == "--viewer");
    if let Some(index) = usage_only.filter(|_| !usage && !leading_viewer) {
        family = None;
        i = index;
        prefixes.retain(|(range, _)| range.end <= i);
    }
    let search = family == Some("search");
    let pkg = family == Some("pkg");
    let package = matches!(
        family,
        Some("pack" | "view" | "cache" | "dedupe" | "find-dupes" | "prune" | "rebuild")
    );
    // ls and explain consume selector operands directly. Leave the pair
    // intact and keep unrelated boolean flags on their prior path.
    let selectors = (selectors_only && inspect)
        || (tree_values_only && inspect_tree)
        || (registry_only && matches!(family, Some("ping" | "outdated")));
    let help = matches!(family, Some("help" | "help-search"));
    let config = matches!(family, Some("config" | "get")) || (json_only && family == Some("set"));
    if !usage
        && !help
        && !config
        && !run
        && !search
        && !install
        && !pkg
        && !package
        && !selectors
        && !matches!(family, Some("exec" | "version"))
        && !path_command
        && let Some(value) = first_value.filter(|&value| value < i)
    {
        family = None;
        i = value;
        prefixes.retain(|(range, _)| range.end <= i);
    }
    if i < args.len() {
        let mut command = args.remove(i);
        if family == Some("config")
            && let Some(index) = last_unbound.filter(|index| index + 1 == i)
        {
            // Removing the command would otherwise bind this option to
            // "get" or to a boolean supplied after the command.
            args[index].push_str("=true");
            ordinary_command = Some(command.clone());
        }
        if let Some(canonical) = family
            && canonical != command
        {
            command.clear();
            command.push_str(canonical);
        }
        // Resolve grouped options before locating exec's first positional.
        // Never expand a group after that positional or a literal separator.
        let local_config = matches!(command.as_str(), "root" | "prefix" | "pkg" | "pack");
        if command == "exec" || local_config || run || install {
            // Bind leading JSON or configuration operands as well. Recompute
            // prefix ranges after folding any separate values.
            i = 0;
            prefixes.clear();
        }
        let reify = matches!(
            command.as_str(),
            "link" | "prune" | "dedupe" | "find-dupes" | "rebuild"
        );
        let mut end = i;
        while end < args.len() && args[end] != "--" {
            if command == "fund" {
                bind_fund_browser(args, end);
            }
            expand_group(args, end);
            // A bare String option releases the next flag before scanning
            // operands. In particular, never take --ignore-scripts as a tag.
            if (lifecycle || command == "pack" && pack_string(&args[end]))
                && let Some(suffix) = bare_script_string(&args[end], args.get(end + 1))
            {
                args[end].push_str(suffix);
            }
            if args[end] == "--save-prefix" {
                expand_prefix(&mut args[end..]);
            }
            modpkg_config::normalize_cli_flag(&mut args[end])?;
            if run || install || matches!(command.as_str(), "exec" | "init") {
                normalize_lockfile_choice(&mut args[end..]);
            }
            if (run || install || reify || matches!(family, Some("ls" | "ll" | "exec" | "init")))
                && let Some(level) = log_shorthand(&args[end])
            {
                args[end] = format!("--loglevel={level}");
            }
            if lifecycle || command == "pack" {
                bind_negated_script_string(args, end, command == "init");
            }
            if run || install || matches!(command.as_str(), "exec" | "init" | "version" | "pack") {
                bind_negated_shell(args, end);
            }
            if run || install || command == "exec" {
                // For Number options nopt converts a missing operand to
                // Number(true), but an explicit empty string to Number("").
                // Never consume a child separator or an option-shaped value.
                if (registry_fetch_number(&args[end]) || args[end] == "--depth")
                    && args.get(end + 1).is_none_or(|next| next == "--")
                {
                    args[end].push_str("=1");
                } else if args[end]
                    .strip_suffix('=')
                    .is_some_and(|arg| registry_fetch_number(arg) || arg == "--depth")
                {
                    args[end].push('0');
                }
            }
            if command == "exec" && project_path_option(&args[end]) {
                bind_exec_path(args, end)?;
            } else if local_config
                || run
                || install
                    && (project_path_option(&args[end])
                        || args[end].split('=').next() == Some("--extension-file"))
            {
                bind_local_option(args, end, run)?;
            }
            // Keep exec and version configuration out of dependency
            // requests and the arguments passed to lifecycle scripts.
            let exec_value = matches!(args[end].as_str(), "--package" | "--call" | "-c");
            if (install || run || command == "exec")
                && let Some((flag, width)) = version_assignment(&args[end..])
            {
                args[end] = flag;
                if width == 2 {
                    args.remove(end + 1);
                }
            }
            if (install || run) && exec_value {
                let consume = args.get(end + 1).is_some_and(|arg| {
                    if run {
                        run_exec_operand(&args[end], arg)
                    } else {
                        !arg.starts_with('-')
                    }
                });
                let value = if consume {
                    args.remove(end + 1)
                } else if args[end] == "--package" {
                    "true".into()
                } else {
                    String::new()
                };
                args[end].push('=');
                args[end].push_str(&value);
            }
            // A package spec named "set" or "delete" must not become
            // the pkg action. Bind it before normalize_pkg and selection.
            if pkg && args[end] == "--package" && args.get(end + 1).is_some_and(|arg| arg != "--") {
                let value = args.remove(end + 1);
                args[end] = format!("--package={value}");
            }
            if run
                && (release_operand(&args[end])
                    || platform_operand(&args[end])
                    || args[end]
                        .strip_prefix("--")
                        .is_some_and(modpkg_config::Config::script_number))
            {
                // Bind values before workspace selection. An option-shaped
                // operand must never silently change which scripts execute.
                let value = args
                    .get(end + 1)
                    .filter(|v| {
                        !v.starts_with('-') || modpkg_config::typed_field::number(v).is_some()
                    })
                    .ok_or_else(|| format!("EUSAGE: Missing value for {}", args[end]))?;
                args[end] = format!("{}={value}", args[end]);
                args.remove(end + 1);
            }
            bind_workspace_switch(args, end);
            if command == "exec" {
                if matches!(
                    args[end].as_str(),
                    "--yes" | "--no-yes" | "-y" | "--no" | "-n"
                ) && args.get(end + 1).is_some_and(|value| value == "null")
                {
                    args[end] = "--yes=null".into();
                    args.remove(end + 1);
                }
                if let Some((flag, width)) = exec_null_dependency(&args[end..]) {
                    args[end] = flag.into();
                    if width == 2 {
                        args.remove(end + 1);
                    }
                }
                if matches!(args[end].as_str(), "--color" | "--no-color")
                    && args.get(end + 1).is_some_and(|value| value == "always")
                {
                    args[end] = "--color=always".into();
                    args.remove(end + 1);
                }
                if let Some(("json", enabled, 2)) = exec_switch(&args[end..]) {
                    args[end] = format!("--json={enabled}");
                    args.remove(end + 1);
                }
                let Some(width) = exec_option_width(&args[end..]) else {
                    end = collect_exec_options(args, end)?;
                    break;
                };
                end += width;
            } else if (takes_value(&args[end]) || matches!(args[end].as_str(), "--prefix" | "-C"))
                && args.get(end + 1).is_some_and(|arg| arg != "--")
            {
                end += 2;
            } else {
                end += 1;
            }
        }
        if install
            || local_only
            || run
            || pkg
            || matches!(
                command.as_str(),
                "ls" | "ll" | "outdated" | "query" | "explain" | "diff" | "rebuild"
            )
        {
            // Re-read both sides after collapsing the scope flags. A local
            // prefix changes cwd, while a global prefix names the store.
            let composite = command == "install-test";
            if composite || matches!(command.as_str(), "ls" | "ll" | "query" | "explain") {
                end += inherit_global_scope(args);
            }
            let keep_local =
                local_only || inspect || matches!(command.as_str(), "ci" | "install-ci-test");
            end = normalize_global_scope(args, end, pkg, run || composite, keep_local)?;
            prefixes.clear();
            i = 0;
        }
        if matches!(
            command.as_str(),
            "install"
                | "ci"
                | "uninstall"
                | "update"
                | "run"
                | "test"
                | "start"
                | "stop"
                | "restart"
                | "pkg"
                | "ls"
                | "ll"
                | "outdated"
                | "diff"
                | "query"
                | "explain"
                | "install-test"
                | "install-ci-test"
                | "prefix"
                | "root"
                | "link"
                | "audit"
                | "exec"
                | "pack"
                | "prune"
                | "rebuild"
                | "dedupe"
                | "find-dupes"
        ) {
            while i < end {
                expand_prefix(&mut args[i..end]);
                if takes_value(&args[i]) {
                    i += 2;
                } else if args[i] == "--prefix" {
                    let path = args
                        .get(i + 1)
                        .filter(|p| *p != "--")
                        .ok_or("Missing prefix")?;
                    prefixes.push((i..i + 2, path.clone()));
                    i += 2;
                } else {
                    if let Some(path) = args[i].strip_prefix("--prefix=") {
                        prefixes.push((i..i + 1, path.to_owned()));
                    }
                    i += 1;
                }
            }
        }
        // RunScript resolves its manifest using localPrefix even in global mode.
        if (run || !global_requested(&args[..end]))
            && !matches!(
                command.as_str(),
                "root" | "prefix" | "link" | "config" | "get" | "set" | "init"
            )
        {
            if let Some((_, path)) = prefixes.last() {
                if run && global_requested(&args[..end]) {
                    validate_global_script_prefix(&args[..end])?;
                }
                let install_target = matches!(
                    command.as_str(),
                    "install" | "install-test" | "update" | "uninstall"
                );
                // Config parses prefix with path.resolve, before chdir or
                // mkdir. Canceled segments need not exist on disk.
                let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
                // nopt cleans each string before validatePath, including a
                // BOM that would otherwise become part of a directory name.
                let path = path.trim_matches(modpkg_config::typed_field::js_space);
                let home_path = path
                    .strip_prefix("~/")
                    .or_else(|| path.strip_prefix("~\\").filter(|_| cfg!(windows)));
                let prefix = if let Some(relative) = home_path {
                    let home = std::env::home_dir().unwrap_or(cwd);
                    crate::commands::workspaces::resolved_filter(&home, relative)
                } else {
                    crate::commands::workspaces::resolved_filter(&cwd, path)
                };
                match change_directory(&prefix) {
                    Err(e)
                        if (run
                            || install_target
                            || matches!(
                                command.as_str(),
                                "exec" | "pkg" | "ci" | "install-ci-test"
                            ))
                            && (e.kind() == std::io::ErrorKind::NotFound
                                || run && e.kind() == std::io::ErrorKind::NotADirectory) =>
                    {
                        if install_target {
                            let _ = MISSING_INSTALL_PREFIX.set(prefix);
                        } else {
                            let _ = MISSING_PROJECT_PREFIX.set(prefix);
                        }
                    }
                    Err(e) if command == "rebuild" => {
                        return Err(crate::commands::prefix::rebuild_prefix_error(&prefix, e));
                    }
                    result => result.map_err(|e| e.to_string())?,
                }
            }
            for (range, _) in prefixes.into_iter().rev() {
                args.drain(range);
            }
        }
        if matches!(
            command.as_str(),
            "root" | "prefix" | "pkg" | "ls" | "ll" | "explain" | "query"
        ) {
            consume_install_preferences(args, &command);
        }
        if matches!(command.as_str(), "view" | "ping" | "search") {
            // These commands resolve --location from layered configuration.
            // Fold global aliases independently and keep both CLI overrides.
            let options_end = args.iter().position(|s| s == "--").unwrap_or(args.len());
            normalize_global_scope(args, options_end, false, true, true)?;
        }
        if run || search || install || pkg || inspect || package || command == "ping" {
            project_options(args, run || search, inspect, install, &command);
        }
        if command == "pkg" {
            normalize_pkg(args);
        }
        args.insert(0, command);
    }
    Ok(ordinary_command)
}

// Apply workspace validation before resolving an explicit script prefix.
// Only pass selectors, so paths and option operands cannot select a member.
fn validate_global_script_prefix(args: &[String]) -> Result<(), String> {
    let mut selectors = Vec::new();
    let mut options = args.iter().take_while(|arg| arg.as_str() != "--");
    while let Some(option) = options.next() {
        match option.as_str() {
            "-w" | "--workspace" => {
                selectors.push(option.clone());
                selectors.extend(options.next().cloned());
            }
            flag if takes_value(flag) || flag == "--prefix" => {
                options.next();
            }
            flag if flag.starts_with("--workspace")
                || flag.starts_with("-w=")
                || matches!(flag, "--no-workspaces" | "-ws") =>
            {
                selectors.push(option.clone());
            }
            _ => {}
        }
    }
    crate::commands::workspaces::validate_global_scripts(&selectors)
}

// A literal --global passed as a value or after -- cannot select a
// different installation to mutate.
pub fn global_requested(args: &[String]) -> bool {
    let mut options = args.iter().map(String::as_str);
    while let Some(arg) = options.next() {
        match arg {
            "--" => break,
            "--global" | "-g" | "--location=global" => return true,
            _ if (takes_value(arg) || matches!(arg, "--prefix" | "-C"))
                && options.next() == Some("--") =>
            {
                break;
            }
            _ => {}
        }
    }
    false
}

// Decide whether --prefix selects cwd or the global store before changing
// directories. Only trusted process settings can request global writes.
// Insert defaults before CLI flags so each key can be overridden separately.
fn inherit_global_scope(args: &mut Vec<String>) -> usize {
    let mut scope = std::collections::BTreeMap::new();
    for (name, value) in std::env::vars_os() {
        let Some(name) = name.to_str() else { continue };
        if !value.is_empty()
            && (name.eq_ignore_ascii_case("npm_config_global")
                || name.eq_ignore_ascii_case("npm_config_location"))
        {
            scope.insert(name.to_owned(), value);
        }
    }
    // Use the same key ordering as Config when spellings differ by case.
    let mut global = false;
    let mut location = false;
    for (name, value) in scope {
        if name.eq_ignore_ascii_case("npm_config_global") {
            global = value == "true";
        } else {
            location = value == "global";
        }
    }
    if global {
        args.insert(0, "--global=true".into());
    }
    if location {
        args.insert(0, "--location=global".into());
    }
    usize::from(global) + usize::from(location)
}

// npm.global combines the last value of global with location=global.
// Keep the flag at its first option position so it cannot become the
// value of another option or cross a literal separator.
fn normalize_global_scope(
    args: &mut Vec<String>,
    mut end: usize,
    keep_location: bool,
    separate_location: bool,
    keep_local: bool,
) -> Result<usize, String> {
    let mut first = None;
    let mut global = None;
    let mut location = None;
    let mut i = 0;
    while i < end {
        let arg = args[i].as_str();
        let (key, inline) = match arg.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (arg, None),
        };
        let operand = inline.or_else(|| args[..end].get(i + 1).map(String::as_str));
        let take = match key {
            "--global" | "-g" | "--no-global" | "--local" => {
                let explicit = matches!(operand, Some("true" | "false"));
                if inline.is_some() && !explicit {
                    return Err("EUSAGE: invalid global switch".into());
                }
                global = Some(matches!(key, "--global" | "-g") != (operand == Some("false")));
                explicit && inline.is_none()
            }
            // A local location does not cancel an inherited global flag.
            "--location" if !keep_location => {
                location = match operand {
                    Some("global") => Some("global"),
                    Some("user") => Some("user"),
                    Some("project") => Some("project"),
                    _ => return Err("EUSAGE: invalid location".into()),
                };
                inline.is_none()
            }
            _ => {
                i += 1 + usize::from(takes_value(arg) || matches!(arg, "--prefix" | "-C"));
                continue;
            }
        };
        first.get_or_insert(i);
        let width = 1 + usize::from(take);
        args.drain(i..i + width);
        end -= width;
    }
    if let Some(index) = first {
        // Registry reads and lifecycle environments use both keys. Fold
        // repeated locations before workspace validation sees the final one.
        if separate_location && let Some(value) = location.take() {
            args.insert(index, format!("--location={value}"));
            end += 1;
        }
        if global == Some(true) || location == Some("global") {
            args.insert(index, "--global".into());
            end += 1;
        } else {
            // Local defaults and explicit local CLI values differ if a
            // configuration layer already selected global operation.
            if (keep_location || separate_location || keep_local) && global == Some(false) {
                args.insert(index, "--global=false".into());
                end += 1;
            }
            if keep_local && let Some(location) = location {
                args.insert(index, format!("--location={location}"));
                end += 1;
            }
        }
    }
    Ok(end)
}

// npm parses options on either side of the subcommand. Do not mistake
// a workspace named "set" for an instruction to modify the manifest.
fn normalize_pkg(args: &mut [String]) {
    let mut index = 0;
    let mut subcommand = None;
    while let Some(arg) = args.get_mut(index) {
        match arg.as_str() {
            "--" => {
                // Never promote a literal flag to an option before the separator.
                let next = args.get(index + 1).map(String::as_str);
                let action = matches!(next, Some("get" | "set" | "delete" | "fix"));
                if subcommand.is_none() && action {
                    subcommand = Some(index + 1);
                }
                break;
            }
            "--workspace" | "-w" | "--logs-dir" | "--logs-max" | "--loglevel" | "--location" => {
                index += 1;
            }
            "--json" => *arg = "--json=true".into(),
            _ if !arg.starts_with('-') && subcommand.is_none() => subcommand = Some(index),
            _ => {}
        }
        index += 1;
    }
    if let Some(index) = subcommand {
        args[..=index].rotate_right(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    // Snapshot of commands and aliases in pinned npm/cli lib/utils/cmd-list.js.
    #[test]
    fn documented_command_list() {
        let snapshot = include_str!("../../tests/fixtures/command-list.tsv");
        let rows = snapshot
            .lines()
            .map(|line| line.split_once('\t').unwrap())
            .collect::<Vec<_>>();
        assert_eq!(NAMES, rows.as_slice());
        for &(name, target) in &rows {
            assert_eq!(deref(name), Some(target));
            assert_eq!(deref(target), Some(target));
            for end in 1..name.len() {
                let prefix = &name[..end];
                let mut matches = rows.iter().filter(|(n, _)| n.starts_with(prefix));
                let exact = rows.iter().find(|(n, _)| *n == prefix);
                let first = matches.next().unwrap();
                let unique = matches.next().is_none().then_some(first);
                let expected = exact.or(unique).map(|(_, value)| *value);
                assert_eq!(deref(prefix), expected, "{prefix}");
            }
        }
        assert_eq!(deref("installTest"), Some("install-test"));
        assert_eq!(deref(""), None);
    }

    #[test]
    fn aliases_and_typos() {
        for name in ["thisisnotacommand", "", "birthday"] {
            assert_eq!(command(name), Err("EUNKNOWNCOMMAND"));
        }
        for (input, expected) in [
            ("it", "install-test"),
            ("installTe", "install-test"),
            ("access", "access"),
            ("auth", "owner"),
            ("run-script", "run"),
        ] {
            assert_eq!(command(input), Ok(expected));
            let mut args = vec![input.to_owned()];
            normalize(&mut args).unwrap();
            assert_eq!(args, [expected]);
        }
    }

    #[test]
    fn local_commands_bind_only_unconsumed_install_preferences() {
        for name in ["root", "prefix", "list", "ll", "why"] {
            let mut args = [
                "--offline",
                "false",
                name,
                "--no-ignore-scripts=false",
                "--no-audit",
                "--no-fund",
                "--workspace",
                "--offline",
                "--",
                "--prefer-online",
            ]
            .map(String::from)
            .to_vec();
            normalize(&mut args).unwrap();
            assert_eq!(
                args,
                [
                    deref(name).unwrap(),
                    "--workspace",
                    "--offline",
                    "--",
                    "--prefer-online",
                ]
            );
        }
        let mut args = ["pkg", "--ignore-scripts", "false", "get", "name"]
            .map(String::from)
            .to_vec();
        normalize(&mut args).unwrap();
        assert_eq!(args, ["pkg", "get", "name"]);
        let mut args = [
            "--strict-peer-deps",
            "false",
            "pkg",
            "--no-package-lock",
            "get",
            "--bin-links=true",
            "--",
            "--legacy-peer-deps",
        ]
        .map(String::from)
        .to_vec();
        normalize(&mut args).unwrap();
        assert_eq!(args, ["pkg", "get", "--", "--legacy-peer-deps"]);
        for name in ["query", "install", "run", "exec"] {
            let mut args = [name, "--offline", "--ignore-scripts", "demo"]
                .map(String::from)
                .to_vec();
            normalize(&mut args).unwrap();
            assert_eq!(args, [name, "--offline", "--ignore-scripts", "demo"]);
        }
    }

    #[test]
    fn direct_names_win_over_prefixes() {
        for &(a, b) in NAMES {
            assert_eq!(deref(a), Some(b));
        }
        assert_eq!(deref("installTest"), Some("install-test"));
        assert_eq!(deref("install-cl"), Some("ci"));
        assert_eq!(deref("ins"), Some("install"));
        assert_eq!(deref("instalL"), None);
        assert_eq!(deref("p"), None);
        assert_eq!(deref(""), None);
    }
    #[test]
    fn fetch_settings_preceding_owner_aliases_keep_their_operands() {
        for command in ["install", "ci", "exec"] {
            let mut args = ["--fetch-retry-factor", "test", command]
                .map(String::from)
                .to_vec();
            normalize(&mut args).unwrap();
            assert_eq!(args, ["--fetch-retry-factor", "test", command]);
        }
        for (alias, command) in [
            ("i", "install"),
            ("ci", "ci"),
            ("it", "install-test"),
            ("cit", "install-ci-test"),
            ("x", "exec"),
        ] {
            let mut args = ["--fetch-retries", "0", "--fetch-timeout", "12000", alias]
                .map(String::from)
                .to_vec();
            normalize(&mut args).unwrap();
            assert_eq!(
                args,
                [command, "--fetch-retries", "0", "--fetch-timeout", "12000"]
            );
        }
    }
    #[test]
    fn logs_directory_is_not_a_subcommand() {
        let mut args = ["--logs-dir", "set", "pkg", "get", "name"]
            .map(String::from)
            .to_vec();
        normalize(&mut args).unwrap();
        assert_eq!(args, ["pkg", "get", "--logs-dir", "set", "name"]);
        let exec = ["--logs-dir", "exec-logs", "tool", "--timing"].map(String::from);
        assert_eq!(exec_options_end(&exec), 2);
    }
    #[test]
    fn exec_switches_stop_before_the_command() {
        for flag in [
            "--maxsockets",
            "--fetch-retry-factor",
            "--fetch-retry-mintimeout",
            "--fetch-retry-maxtimeout",
        ] {
            let args = [flag, "7", "-c", "echo ok"].map(String::from);
            assert_eq!(exec_options_end(&args), args.len());
        }
        for flag in ["--omit", "--include"] {
            let args = [flag, "dev", "-c", "echo ok"].map(String::from);
            assert_eq!(exec_options_end(&args), args.len());
        }
        for (flag, key, value) in [
            ("-p", "parseable", false),
            ("--no-yes", "yes", true),
            ("-n", "yes", true),
            ("--no", "yes", true),
            ("--no-offline", "offline", true),
            ("--no-fund", "fund", true),
            ("--audit", "audit", false),
            ("--foreground-scripts", "foreground-scripts", false),
            ("--no-if-present", "if-present", true),
            ("--no-workspaces-update", "workspaces-update", true),
            ("--ignore-scripts", "ignore-scripts", false),
        ] {
            let args = [flag, "false", "tool", "--offline", "true"].map(String::from);
            assert_eq!(exec_switch(&args), Some((key, value, 2)));
            assert_eq!(exec_options_end(&args), 2);
        }
        let mut args = ["--json", "false", "x", "--", "tool", "--json", "false"]
            .map(String::from)
            .to_vec();
        normalize(&mut args).unwrap();
        assert_eq!(
            args,
            ["exec", "--json=false", "--", "tool", "--json", "false"]
        );
    }
    #[test]
    fn leading_separator_keeps_alias_operands_literal() {
        for (alias, command) in [("x", "exec"), ("rum", "run"), ("runScript", "run")] {
            let mut args = ["-s", "--", alias, "check", "--json", "false", "--help"]
                .map(String::from)
                .to_vec();
            normalize(&mut args).unwrap();
            assert_eq!(
                args,
                [command, "-s", "--", "check", "--json", "false", "--help"]
            );
        }
        let mut args = ["--", "list"].map(String::from).to_vec();
        normalize(&mut args).unwrap();
        assert_eq!(args, ["ls"]);
    }

    #[test]
    fn only_move_command() {
        let mut args = ["--offline", "--cache", "i", "rum", "t", "--", "--help"]
            .map(String::from)
            .to_vec();
        normalize(&mut args).unwrap();
        let cache = std::path::absolute("i").unwrap();
        let flag = format!("--cache={}", cache.display());
        assert_eq!(args, ["run", "--offline", &flag, "t", "--", "--help"]);
    }

    #[test]
    fn help_respects_options_and_child_boundaries() {
        let scan = |tokens: &[&str]| {
            let mut args = tokens.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            normalize(&mut args).unwrap();
            let end = if args[0] == "exec" {
                1 + exec_options_end(&args[1..])
            } else {
                args.iter().position(|s| s == "--").unwrap_or(args.len())
            };
            usage_requested(&args[..end])
        };
        assert!(scan(&["--usage", "installTest"]));
        assert!(scan(&["install-cl", "--offline", "-H"]));
        assert!(scan(&["i", "--workspace", "app", "-?"]));
        assert!(!scan(&["i", "--workspace", "--help"]));
        assert!(scan(&["x", "tool", "--help"]));
        assert!(scan(&["x", "tool", "-?"]));
        assert!(!scan(&["x", "--", "tool", "--help"]));
        assert!(!scan(&["x", "tool", "--", "-?"]));
        assert!(!scan(&["i", "-w", "-H"]));
        assert!(!scan(&["run", "build", "--", "-h"]));
        assert!(!scan(&["x", "--call", "--help"]));
        assert!(!scan(&["rum", "test", "--", "-C", "child", "-h"]));
        assert!(!scan(&["trust", "github", "--usage"]));
        assert!(!scan(&["i", "--usage=true", "--no-usage"]));
        assert!(!scan(&["--viewer", "--usage", "list"]));
        assert!(!scan(&[
            "--install-strategy",
            "nested",
            "i",
            "--",
            "--usage"
        ]));
        assert!(scan(&["--json", "false", "x", "tool", "--usage"]));
        assert!(!scan(&["--usage", "true", "list", "--no-usage"]));
    }
}

#[cfg(test)]
#[test]
fn project_flags_respect_values_aliases_and_child_boundaries() {
    let parse = |input: &[&str]| {
        let mut args = input.iter().map(|s| s.to_string()).collect();
        normalize(&mut args).unwrap();
        args
    };
    assert_eq!(
        parse(&["-D", "false", "-E", "true", "i", "demo", "--save", "false"]),
        ["install", "-D=false", "-E=true", "demo", "--save=false"]
    );
    assert_eq!(
        parse(&["--if-present", "true", "rum", "-p", "false", "check"]),
        ["run", "--if-present=true", "--parseable=false", "check"]
    );
    assert_eq!(
        parse(&[
            "run",
            "--script-shell",
            "-p",
            "--json",
            "false",
            "--",
            "-p",
            "true"
        ]),
        [
            "run",
            "--script-shell",
            "-p",
            "--json=false",
            "--",
            "-p",
            "true"
        ]
    );
    assert_eq!(
        parse(&["x", "tool", "--json", "false", "-p", "true"]),
        ["exec", "--json=false", "--parseable=true", "tool"]
    );
    assert_eq!(
        parse(&["x", "--", "tool", "--json", "false", "-p", "true"]),
        ["exec", "--", "tool", "--json", "false", "-p", "true"]
    );
}

#[cfg(test)]
#[test]
fn leading_boolean_operands_stay_with_their_command_family() {
    let parse = |tokens: &[&str]| {
        let mut args = tokens.iter().copied().map(String::from).collect();
        normalize(&mut args).unwrap();
        args
    };
    for key in [
        "B", "D", "E", "O", "P", "S", "L", "a", "c", "g", "l", "m", "p", "y",
    ] {
        let short = format!("-{key}");
        let long = format!("--{key}");
        let value = match key {
            "L" => "user",
            "c" | "m" => "run",
            _ => "true",
        };
        assert_eq!(
            parse(&[&long, value, "c", "get", "name"]),
            parse(&[&short, value, "c", "get", "name"])
        );
    }
    for flag in ["-a", "--a"] {
        assert_eq!(parse(&[flag, "list"]), ["ls", "--all"]);
        assert_eq!(parse(&["ls", flag, "false"]), ["ls", "--all=false"]);
        assert_eq!(
            parse(&["run", "test", "--", flag]),
            ["run", "test", "--", flag]
        );
    }
    for (alias, cmd) in [("i", "install"), ("ci", "ci"), ("rum", "run")] {
        assert_eq!(
            parse(&["--ws", "true", alias, "--iwr", "false"]),
            [cmd, "--workspaces=true", "--include-workspace-root=false"]
        );
        assert_eq!(
            parse(&[
                "--no-workspaces",
                "false",
                alias,
                "--no-include-workspace-root=true"
            ]),
            [cmd, "--workspaces=true", "--include-workspace-root=false"]
        );
    }
    assert_eq!(
        parse(&["rum", "test", "--", "--ws", "true", "--iwr", "false"]),
        ["run", "test", "--", "--ws", "true", "--iwr", "false"]
    );
    for (alias, command) in [
        ("it", "install-test"),
        ("cit", "install-ci-test"),
        ("sit", "install-ci-test"),
        ("clean-install-test", "install-ci-test"),
    ] {
        let flags = ["--dry-run", "true", alias, "--package-lock-only", "false"];
        assert_eq!(
            parse(&flags),
            [command, "--dry-run=true", "--package-lock-only=false"]
        );
    }
    for (alias, command) in [("list", "ls"), ("la", "ll"), ("why", "explain")] {
        assert_eq!(
            parse(&["--no-optional", "false", alias, "dep"]),
            [command, "--no-optional", "false", "dep"]
        );
        // Read-only inspection consumes dry-run and leaves dev for the selector parser.
        let mixed = ["--dev", "true", "--dry-run", "false", alias];
        assert_eq!(parse(&mixed), [command, "--dev", "true"]);
        let unrelated = ["--dev", "true", "--dry-run", "other", alias];
        assert!(deref(&parse(&unrelated)[0]).is_none());
    }
    assert_eq!(
        parse(&["--json", "false", "pkg", "get", "name"]),
        ["pkg", "get", "--json=false", "name"]
    );
    assert_eq!(
        parse(&["x", "tool", "--production", "false"]),
        ["exec", "--production=false", "tool"]
    );
    assert_eq!(
        parse(&["x", "--", "tool", "--production", "false"]),
        ["exec", "--", "tool", "--production", "false"]
    );
}

#[cfg(test)]
#[test]
fn leading_install_options_bind_before_alias_resolution() {
    for (alias, command) in [
        ("i", "install"),
        ("clean-install", "ci"),
        ("up", "update"),
        ("rm", "uninstall"),
        ("it", "install-test"),
        ("cit", "install-ci-test"),
    ] {
        for (flag, normalized, value) in [
            ("--install-strategy", "--install-strategy", "nested"),
            ("--os", "--os", "linux"),
            ("--allow-directory", "--allow-directory", "none"),
            ("--allow-file", "--allow-file", "none"),
            ("--allow-git", "--allow-git", "none"),
            ("--allow-scripts", "--allow-scripts", "run"),
            ("--allow-remote", "--allow-remote", "none"),
            ("--cpu", "--cpu", "arm64"),
            ("--libc", "--libc", "musl"),
            ("--enjoy-by", "--before", "2025-01-01"),
            ("--min-release-age", "--min-release-age", "30"),
            (
                "--min-release-age-exclude",
                "--min-release-age-exclude",
                "run",
            ),
        ] {
            let mut args = Vec::from([flag, value, alias, "--offline"].map(String::from));
            normalize(&mut args).unwrap();
            assert_eq!(args, [command, normalized, value, "--offline"]);
        }
    }
}

#[cfg(test)]
#[test]
fn leading_command_names_are_values_and_child_argv_is_opaque() {
    for (flag, operand, alias, command) in [
        ("--workspace", "exec", "rum", "run"),
        ("--script-shell", "run", "run-script", "run"),
        ("--package", "run", "x", "exec"),
        ("--call", "init", "x", "exec"),
        ("-c", "run", "exec", "exec"),
        ("--scope", "exec", "create", "init"),
        ("--init-author-name", "run", "innit", "init"),
    ] {
        let child = ["--", "run", "--ws", "-C", "--usage", "--"];
        let mut args = Vec::from([flag, operand, alias].map(String::from));
        args.extend(child.map(String::from));
        normalize(&mut args).unwrap();
        assert_eq!(args[..3], [command, flag, operand]);
        assert_eq!(args[3..], child);
    }
}

#[cfg(test)]
#[test]
fn grouped_shorthands_respect_exact_names_operands_and_child_argv() {
    let parse = |args: &[&str]| {
        let mut args = args.iter().map(|s| s.to_string()).collect();
        normalize(&mut args).unwrap();
        args
    };
    assert_eq!(
        parse(&["-sw", "exec", "rum", "check", "--", "-glp"]),
        [
            "run",
            "--loglevel=silent",
            "--workspace",
            "exec",
            "check",
            "--",
            "-glp"
        ]
    );
    assert_eq!(
        parse(&["list", "-glp", "--all", "--ws"]),
        [
            "ls",
            "--global",
            "--long",
            "--parseable",
            "--all",
            "--workspaces"
        ]
    );
    assert_eq!(
        parse(&["x", "-sw=exec", "tool", "-DE", "--ws"]),
        [
            "exec",
            "--loglevel=silent",
            "--workspace=exec",
            "tool",
            "-DE",
            "--ws"
        ]
    );
    assert_eq!(
        parse(&["i", "-DE", "-w", "-glp"]),
        ["install", "--save-dev", "--save-exact", "-w", "-glp"]
    );
    assert_eq!(
        parse(&["i", "--save-prefix", "--ws", "true"]),
        ["install", "--save-prefix=", "--workspaces=true"]
    );
    let mut invalid = Vec::from(["run", "-ws", "check"].map(String::from));
    assert_eq!(
        normalize(&mut invalid).unwrap_err(),
        "EUNKNOWNCONFIG: -ws is not a valid single-hyphen cli flag. Did you mean --ws?"
    );
}

#[cfg(test)]
#[test]
fn a_negated_shell_operand_can_be_the_name_of_a_command() {
    let mut args = ["--no-script-shell", "test", "--silent"]
        .map(String::from)
        .to_vec();
    normalize(&mut args).unwrap();
    assert!(args.is_empty());

    let mut args = ["--no-script-shell", "run", "test", "--silent"]
        .map(String::from)
        .to_vec();
    normalize(&mut args).unwrap();
    assert_eq!(args, ["test", "--script-shell=run", "--silent"]);

    let mut args = ["--no-script-shell", "test", "--version"]
        .map(String::from)
        .to_vec();
    let mut versions = false;
    assert!(take_version(&mut args, &mut versions));
}

#[cfg(test)]
#[test]
fn config_routing_preserves_leading_option_pairs() {
    let mut args = Vec::from(
        [
            "--scope", "run", "--tag", "install", "--force", "false", "c", "get", "scope",
        ]
        .map(String::from),
    );
    normalize(&mut args).unwrap();
    assert_eq!(
        args,
        [
            "config", "--scope", "run", "--tag", "install", "--force", "false", "get", "scope",
        ]
    );
    for argv in [["--silent", "run", "get"], ["--silent", "--", "get"]] {
        assert!(!config_after_flags(&argv.map(String::from)));
    }
}

#[cfg(test)]
#[test]
fn leading_log_levels_do_not_become_command_names() {
    for (arg, level) in [
        ("-d", "info"),
        ("--d", "info"),
        ("--dd", "verbose"),
        ("--ddd", "silly"),
        ("--verbose", "verbose"),
    ] {
        let mut args = Vec::from([arg, "c", "get", "loglevel"].map(String::from));
        normalize(&mut args).unwrap();
        let option = format!("--loglevel={level}");
        assert_eq!(args, ["config", &option, "get", "loglevel"]);
    }
    let mut invalid = Vec::from(["-dd", "c", "get", "loglevel"].map(String::from));
    let error = normalize(&mut invalid).unwrap_err();
    assert!(error.contains("EUNKNOWNCONFIG"));
}

#[cfg(test)]
#[test]
fn init_and_install_commands_expand_log_levels_before_the_separator() {
    // npm/cli 7acc3775 workspaces/config/lib/{definitions/index,index}.js.
    let install = ["install", "ci", "update", "init"];
    let reify = ["link", "prune", "dedupe", "find-dupes", "rebuild"];
    for command in install.into_iter().chain(reify) {
        for (arg, level) in [
            ("-d", "info"),
            ("--d", "info"),
            ("--dd", "verbose"),
            ("--ddd", "silly"),
            ("--verbose", "verbose"),
        ] {
            let mut args = Vec::from([command, arg, "--", arg].map(String::from));
            normalize(&mut args).unwrap();
            let option = format!("--loglevel={level}");
            assert_eq!(args, [command, &option, "--", arg]);
        }
    }
    for command in ["install", "ci", "update"] {
        let mut invalid = Vec::from([command, "-dd"].map(String::from));
        let error = normalize(&mut invalid).unwrap_err();
        assert!(error.contains("EUNKNOWNCONFIG"));
    }
}

#[cfg(test)]
#[test]
fn install_scope_obeys_last_switch_and_literal_boundaries() {
    for alias in ["i", "ci", "rm", "up", "it", "cit", "sit"] {
        for (args, global) in [
            (vec!["--global", "true", alias], true),
            (vec![alias, "--no-global=false"], true),
            (vec!["--global", "false", alias], false),
            (vec![alias, "--global", "--local"], false),
            (vec![alias, "--workspace", "--global"], false),
            (vec![alias, "--", "--global"], false),
        ] {
            let mut args = args.into_iter().map(String::from).collect();
            normalize(&mut args).unwrap();
            assert_eq!(global_requested(&args[1..]), global, "{args:?}");
        }
    }
}

#[cfg(test)]
#[test]
fn missing_workspace_operand_binding_respects_delimiters_and_values() {
    for args in [
        ["exec", "--", "--workspace"],
        ["run", "--", "-w"],
        ["ls", "--package", "--workspace"],
        ["ls", "--", "--workspace"],
        ["why", "-w", "--all"],
    ] {
        let mut actual = Vec::from(args.map(String::from));
        normalize(&mut actual).unwrap();
        let expected = if args[0] == "why" {
            ["explain", "-w", "--all"]
        } else {
            args
        };
        assert_eq!(actual, expected);
    }
}

#[cfg(test)]
#[test]
fn nullable_workspace_switches_consume_their_operand() {
    for cmd in ["prefix", "root", "install", "run"] {
        for flag in ["--workspaces", "--no-workspaces"] {
            let mut actual = Vec::from([flag, "null", cmd].map(String::from));
            normalize(&mut actual).unwrap();
            assert_eq!(actual, [cmd, "--workspaces=null"]);
        }
    }
}

#[cfg(test)]
#[test]
fn workspace_switches_do_not_bind_child_arguments_or_option_values() {
    for (value, expected) in [
        ("false", "--workspaces=false"),
        ("null", "--workspaces=null"),
    ] {
        let mut actual = Vec::from(["exec", "tool", "--workspaces", value].map(String::from));
        normalize(&mut actual).unwrap();
        assert_eq!(actual, ["exec", expected, "tool"]);
    }
    for args in [
        ["exec", "--", "--workspaces", "false"],
        ["exec", "--", "--workspaces", "null"],
        ["run", "--", "--workspaces", "null"],
        ["run", "--", "--workspaces", "false"],
        ["docs", "--registry", "--workspaces", "false"],
    ] {
        let mut actual = Vec::from(args.map(String::from));
        normalize(&mut actual).unwrap();
        assert_eq!(actual, args);
    }
}

#[cfg(test)]
#[test]
fn unknown_flags_exclude_values_and_forwarded_operands() {
    for (command, args) in [
        ("exec", ["--package", "--literal", "tool", "--forwarded"]),
        ("exec", ["--call", "--literal", "--", "--forwarded"]),
        ("run", ["--script-shell", "--literal", "--", "--forwarded"]),
        ("explore", ["--shell", "--literal", "--", "--forwarded"]),
        ("sbom", ["--sbom-format", "--literal", "--", "--forwarded"]),
        ("patch", ["--edit-dir", "--literal", "--", "--forwarded"]),
        ("diff", ["--diff", "--literal", "--", "--forwarded"]),
        ("help-search", ["--long", "false", "--", "--forwarded"]),
        ("pkg", ["get", "name", "--", "--forwarded"]),
        (
            "init",
            ["--init-author-name", "--literal", "--", "--forwarded"],
        ),
        ("init", ["--no", "app", "--", "--forwarded"]),
        ("test", ["--no", "false", "--", "--forwarded"]),
    ] {
        let mut args = Vec::from(args.map(String::from));
        args.insert(0, "--unknown=private".into());
        assert_eq!(cli_unknowns(command, &args), ["unknown"], "{args:?}");
    }
}

#[cfg(test)]
#[test]
fn bare_unknown_flags_leave_command_specific_validation_in_control() {
    for (alias, command) in [
        ("add", "install"),
        ("ci", "ci"),
        ("home", "docs"),
        ("help", "help"),
        ("completion", "completion"),
        ("rb", "rebuild"),
        ("rm", "uninstall"),
        ("up", "update"),
        ("ddp", "dedupe"),
        ("issues", "bugs"),
        ("author", "owner"),
        ("fund", "fund"),
        ("search", "search"),
        ("view", "view"),
        ("cache", "cache"),
        ("create", "init"),
        ("tst", "test"),
        ("restart", "restart"),
    ] {
        let mut args = Vec::from(["--unknown-option", alias, "operand"].map(String::from));
        normalize(&mut args).unwrap();
        assert_eq!(args, [command, "--unknown-option", "operand"]);
    }
}

#[cfg(test)]
#[test]
fn version_lookahead_leaves_opaque_values_and_child_options_intact() {
    let mut versions = false;
    for flag in [
        "--registry",
        "--prefix",
        "--package",
        "--browser",
        "--workspace",
    ] {
        let mut args = Vec::from(["run", flag, "--version", "test"].map(String::from));
        assert!(!take_version(&mut args, &mut versions));
        assert_eq!(args, ["run", flag, "--version", "test"]);
    }
    let mut args = Vec::from(["x", "-v", "--no-version", "--", "tool", "-v"].map(String::from));
    assert!(!take_version(&mut args, &mut versions));
    assert_eq!(args, ["x", "--", "tool", "-v"]);
    assert!(!versions);
    for boundary in ["--", "---", "----"] {
        let mut args = Vec::from(["run", "mark", boundary, "---", "-v"].map(String::from));
        assert!(!take_version(&mut args, &mut versions));
        assert_eq!(args, ["run", "mark", "--", "---", "-v"]);
    }
    let mut args = Vec::from(["run", "--no-versions", "false", "mark"].map(String::from));
    assert!(!take_version(&mut args, &mut versions));
    assert!(versions);
    assert_eq!(args, ["run", "mark"]);
}

#[cfg(test)]
#[test]
fn registry_reads_normalize_only_recognized_booleans() {
    let parse = |args: &[&str]| {
        let mut args = args.iter().map(|s| s.to_string()).collect();
        normalize(&mut args).unwrap();
        args
    };
    for command in ["ping", "view", "outdated", "search"] {
        assert_eq!(
            parse(&[
                "--color",
                "always",
                command,
                "--offline",
                "--no-offline",
                "--no-prefer-online=false",
                "term"
            ]),
            [
                command,
                "--color=always",
                "--offline",
                "--offline=false",
                "--prefer-online=true",
                "term"
            ]
        );
        assert_eq!(
            parse(&[
                command,
                "--color",
                "",
                "--no-offline=unexpected",
                "--prefer-offline=",
                "--",
                "--no-color",
                "false"
            ]),
            [
                command,
                "--color",
                "",
                "--no-offline=unexpected",
                "--prefer-offline=",
                "--",
                "--no-color",
                "false"
            ]
        );
        assert_eq!(
            parse(&[
                command,
                "--tag",
                "--no-color",
                "--no-offline",
                "false",
                "term"
            ]),
            [command, "--tag", "--no-color", "--offline=true", "term"]
        );
    }
}

#[cfg(test)]
#[test]
fn registry_fetch_numbers_before_commands_keep_non_reads_and_invalid_values_out() {
    let parse = |args: &[&str]| {
        let mut args = args.iter().map(|s| s.to_string()).collect();
        normalize(&mut args).unwrap();
        args
    };
    for (alias, cmd) in [
        ("ping", "ping"),
        ("info", "view"),
        ("find", "search"),
        ("outdated", "outdated"),
        ("list", "ls"),
        ("ll", "ll"),
        ("why", "explain"),
        ("query", "query"),
    ] {
        for option in [
            "--maxsockets",
            "--fetch-retry-factor",
            "--fetch-retry-mintimeout",
            "--fetch-retry-maxtimeout",
        ] {
            assert_eq!(
                parse(&[option, "5", alias, "demo"]),
                [cmd, option, "5", "demo"]
            );
        }
        assert_eq!(
            parse(&[
                "--fetch-retries",
                "0",
                "--fetch-timeout",
                "3000",
                alias,
                "demo"
            ]),
            [
                cmd,
                "--fetch-retries",
                "0",
                "--fetch-timeout",
                "3000",
                "demo"
            ]
        );
    }
    for args in [
        ["--fetch-retries", "", "view"],
        ["--maxsockets", "test", "search"],
        ["--fetch-retry-factor", "5", "publish"],
        ["--fetch-timeout", "oops", "search"],
        ["--fetch-retries", "0", "publish"],
        ["--audit-level", "high", "ping"],
    ] {
        assert_eq!(parse(&args), args);
    }
}

#[cfg(test)]
#[test]
fn dry_run_is_inert_for_read_commands_and_preserved_for_writes_and_literals() {
    for command in ["prefix", "root", "ls", "ll", "explain", "query"] {
        let mut args = [
            "--dry-run",
            "false",
            command,
            "--no-dry-run",
            "--",
            "--dry-run=true",
        ]
        .map(String::from)
        .to_vec();
        normalize(&mut args).unwrap();
        assert_eq!(args, [command, "--", "--dry-run=true"]);
    }
    let mut edit = ["pkg", "set", "name=edited", "--dry-run"]
        .map(String::from)
        .to_vec();
    normalize(&mut edit).unwrap();
    assert!(edit.iter().any(|s| s.starts_with("--dry-run")));
}

#[cfg(test)]
#[test]
fn exec_color_stops_at_the_explicit_separator() {
    for (value, expected) in [("false", "--color=false"), ("always", "--color=always")] {
        if value == "always" {
            let mut before =
                Vec::from(["exec", "--workspace=app", "--color", value].map(String::from));
            normalize(&mut before).unwrap();
            assert_eq!(before, ["exec", "--workspace=app", expected]);
        }
        let mut args = Vec::from(["exec", "tool", "--color", value].map(String::from));
        normalize(&mut args).unwrap();
        assert_eq!(args, ["exec", expected, "tool"]);
        let mut args = Vec::from(["exec", "--", "tool", "--color", value].map(String::from));
        normalize(&mut args).unwrap();
        assert_eq!(args, ["exec", "--", "tool", "--color", value]);
    }
}

#[cfg(test)]
#[test]
fn terminal_fetch_numbers_distinguish_missing_from_empty_values() {
    for action in ["install", "ci", "test", "exec"] {
        let mut args = Vec::from([action, "--fetch-retries"].map(String::from));
        normalize(&mut args).unwrap();
        assert_eq!(args, [action, "--fetch-retries=1"]);
        let mut args =
            Vec::from([action, "--fetch-retries=", "--", "--fetch-retries"].map(String::from));
        normalize(&mut args).unwrap();
        assert_eq!(args, [action, "--fetch-retries=0", "--", "--fetch-retries"]);
    }
}

#[cfg(test)]
#[test]
fn exec_strict_flags_stop_at_the_separator() {
    for flag in ["--strict-allow-scripts", "--strict-npmrc"] {
        let mut args = Vec::from(["exec", "tool", flag, "true"].map(String::from));
        normalize(&mut args).unwrap();
        let expected = format!("{flag}=true");
        assert_eq!(args, ["exec", expected.as_str(), "tool"]);
        let mut args = Vec::from(["exec", "--", "tool", flag, "true"].map(String::from));
        normalize(&mut args).unwrap();
        assert_eq!(args, ["exec", "--", "tool", flag, "true"]);
    }
}

#[cfg(test)]
#[test]
fn install_exec_config_stops_at_literal_operands() {
    let input = ["uninstall", "--package", "a", "--", "--call", "b"];
    let mut args = Vec::from(input.map(String::from));
    normalize(&mut args).unwrap();
    assert_eq!(args, ["uninstall", "--package=a", "--", "--call", "b"]);
}

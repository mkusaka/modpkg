//! Port of npm/cli lib/commands/config.js.
pub(super) use modpkg_config::typed_field::infinite_number;
use modpkg_config::{
    Config, Source,
    typed_field::{js_space, number, timestamp},
    valid_option,
};
mod deprecated;
mod editor;
mod fix;
use serde_json::Value;
use std::{collections::BTreeMap, io::IsTerminal, path::Path};

/// Only display the public part of a simple password-bearing proxy URL.
/// Query strings, paths and other private settings stay fully protected.
fn masked_proxy(key: &str, value: &str) -> Option<String> {
    if !matches!(key, "proxy" | "https-proxy") || value.chars().any(char::is_control) {
        return None;
    }
    let mut url = url::Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.password().is_none()
        || url.username().is_empty()
        || url.username().len() > 64
        || !url.username().bytes().all(|c| c.is_ascii_alphanumeric())
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    url.set_password(Some("***")).ok()?;
    Some(url.to_string())
}

fn is_private(key: &str, value: &str) -> bool {
    let name = key.rsplit(':').next().unwrap_or(key).to_ascii_lowercase();
    if key.starts_with('_')
        || key.contains(":_")
        || name.starts_with('_')
        || matches!(
            name.as_str(),
            "auth"
                | "authtoken"
                | "certfile"
                | "email"
                | "keyfile"
                | "password"
                | "username"
                | "key"
                | "cert"
                | "otp"
        )
        || ["token", "secret", "password", "api-key"]
            .iter()
            .any(|s| name.contains(s))
    {
        return true;
    }
    value.chars().any(char::is_control)
        || value.contains("PRIVATE KEY")
        || value.contains("BEGIN CERTIFICATE")
        || value.contains("npm_")
        || value.contains("Bearer ")
        || value.contains("Basic ")
        || value.split_whitespace().any(|s| {
            let Ok(url) = url::Url::parse(s) else {
                return s.contains("://") && s.contains('@');
            };
            !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
        })
}

pub(super) fn parse_options(args: &[String]) -> Result<(Config, Vec<String>), String> {
    parse(args, true, &mut Vec::new(), None)
}

// npm accepts both numeric and string literals for lockfile-version.
// CLI operands are strings and diagnostics list each version just once.
fn config_choices(key: &str) -> Option<&'static [&'static str]> {
    match key {
        "lockfile-version" => Some(&["null", "1", "2", "3"]),
        _ => modpkg_config::typed_field::npm_choices(key),
    }
}

fn url_option(key: &str) -> bool {
    matches!(
        key,
        "https-proxy" | "proxy" | "registry" | "init-author-url" | "init.author.url"
    )
}

// These definitions use nopt scalar validators. Preserve invalid
// operands for final validation after all overrides are known.
fn validated_scalar(key: &str) -> bool {
    url_option(key) || matches!(key, "before" | "init-version" | "init.version" | "umask")
}

// A no- prefix selects boolean parsing even when the definition itself
// is not boolean. nopt then validates that result against the original type.
fn negated_scalar(
    key: &str,
    negated: bool,
    inline: Option<&str>,
    iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
) -> Result<Option<String>, String> {
    use modpkg_cli::npx::{npm_number, npm_string, nullable_number, nullable_string};

    let choices = config_choices(key).unwrap_or_default();
    let nullable = nullable_number(key) || nullable_string(key) || choices.contains(&"null");
    if !(nullable || npm_number(key) || npm_string(key)) || is_private(key, "") {
        return Ok(None);
    }
    let operand = inline.or_else(|| iter.peek().map(|value| value.as_str()));
    if let Some(raw) = operand.filter(|s| !matches!(*s, "true" | "false" | "--")) {
        let alternative = if choices.contains(&raw)
            || (nullable && raw == "null")
            || (nullable_string(key) && !raw.starts_with('-'))
        {
            Some(raw.to_owned())
        } else if nullable_number(key) {
            modpkg_config::typed_field::number(raw)
                .and_then(|n| n.as_f64())
                .map(|n| n.to_string())
        } else {
            None
        };
        if alternative.is_some() {
            if inline.is_none() {
                iter.next();
            }
            return Ok(alternative);
        }
    }
    let value = boolean_operand(inline, iter)? != negated;
    if nullable && !value {
        return Ok(Some("null".into()));
    }
    if npm_number(key) {
        return Ok(Some(u8::from(value).to_string()));
    }
    if npm_string(key) || nullable_string(key) {
        return Ok(Some(value.to_string()));
    }
    Err("EUSAGE: expected a config choice".into())
}

// Apply npm's shorthands and nopt boolean lookahead before an action
// or during a read-only query.
fn read_flag_ordered(
    arg: &str,
    iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
    cli: &mut BTreeMap<String, String>,
    order: &mut Vec<String>,
) -> Result<bool, String> {
    let Some(flag) = arg.strip_prefix('-') else {
        return Ok(false);
    };
    let flag = flag.strip_prefix('-').unwrap_or(flag);
    let (name, inline) = flag
        .split_once('=')
        .map_or((flag, None), |(k, v)| (k, Some(v)));
    let flag = match modpkg_cli::npx::npm_shorthand(name) {
        [only] => only.trim_start_matches('-'),
        ["--loglevel", level] if inline.is_none() => {
            order.push("loglevel".into());
            cli.insert("loglevel".into(), (*level).into());
            return Ok(true);
        }
        [] if arg.starts_with("--") => name,
        _ => return Ok(false),
    };
    let (key, negated) = modpkg_cli::npx::npm_negation(flag);
    if !cli.contains_key(key) {
        order.push(key.to_owned());
    }
    if let Some(other) = Config::conflicting_cli_option(key, cli) {
        return Err(format!(
            "Exit prior to config file resolving\ncause\n--{key} cannot be provided when using --{other}"
        ));
    }
    // This union ends in String. nopt consumes even option-shaped values,
    // negates only booleans, and validates the final value as text.
    if key == "replace-registry-host" {
        let raw = inline.or_else(|| iter.next_if(|arg| *arg != "--").map(String::as_str));
        let value = match (raw, negated) {
            (None | Some("true"), true) => "false",
            (None, false) | (Some("false"), true) => "true",
            (Some(value), _) => value,
        };
        cli.insert(key.into(), value.into());
        return Ok(true);
    }
    if key != flag
        && let Some(value) = negated_scalar(key, negated, inline, iter)?
    {
        cli.insert(key.into(), value);
        return Ok(true);
    }
    if modpkg_cli::npx::npm_array(flag) {
        let value = inline
            .or_else(|| iter.next_if(|s| *s != "--").map(String::as_str))
            .ok_or("EUSAGE: missing option value")?;
        // The config loader separates CLI list entries at blank lines.
        // Commas are valid data, for example inside a noproxy entry.
        cli.entry(flag.into())
            .and_modify(|list| list.push_str("\n\n"))
            .or_default()
            .push_str(value);
        return Ok(true);
    }
    if let Some(choices) = config_choices(flag)
        && let Some(raw) = inline.or_else(|| iter.peek().map(|s| s.as_str()))
    {
        let value = if raw == "false" && choices.contains(&"null") {
            "null"
        } else {
            raw
        };
        if raw != "--" {
            cli.insert(flag.into(), value.into());
            if inline.is_none() {
                iter.next();
            }
            return Ok(true);
        }
    }
    if modpkg_cli::npx::nullable_string(flag) && !is_private(flag, "") {
        let value = inline
            .or_else(|| iter.next_if(|s| *s != "--").map(String::as_str))
            .unwrap_or("true");
        let value = if value == "false" { "null" } else { value };
        cli.insert(flag.into(), value.into());
        return Ok(true);
    }
    if modpkg_cli::npx::npm_number(flag) {
        let value = inline
            .or_else(|| iter.next_if(|s| *s != "--").map(String::as_str))
            .unwrap_or("1");
        let value = if modpkg_cli::npx::nullable_number(flag) && matches!(value, "null" | "false") {
            "null".to_owned()
        } else {
            modpkg_config::typed_field::number(value)
                .and_then(|n| n.as_f64())
                .map_or_else(|| value.to_owned(), |n| n.to_string())
        };
        cli.insert(flag.into(), value);
        return Ok(true);
    }
    if modpkg_cli::npx::npm_string(flag) {
        let value = inline
            .or_else(|| {
                iter.next_if(|s| !s.starts_with('-') || *s == "-")
                    .map(String::as_str)
            })
            .unwrap_or_default();
        cli.insert(flag.into(), value.into());
        return Ok(true);
    }
    if validated_scalar(flag) {
        let raw = inline
            .or_else(|| iter.next_if(|arg| *arg != "--").map(String::as_str))
            .unwrap_or("true");
        let value = match flag {
            "https-proxy" | "before" if raw == "false" => "null".to_owned(),
            _ if url_option(flag) => {
                url::Url::parse(raw).map_or_else(|_| raw.to_owned(), String::from)
            }
            _ => raw.to_owned(),
        };
        cli.insert(flag.into(), value);
        return Ok(true);
    }
    if flag == "logs-dir" && inline == Some("") {
        cli.insert(flag.into(), ".".into());
        return Ok(true);
    }
    if modpkg_config::typed_field::npm_path(flag)
        || modpkg_config::typed_field::special_option(flag)
        || flag == "location"
    {
        let value = inline
            .or_else(|| iter.next().map(String::as_str))
            .filter(|s| !s.is_empty() && !s.starts_with('-'))
            .ok_or("EUSAGE: missing option value")?;
        cli.insert(flag.into(), value.to_owned());
        return Ok(true);
    }
    // nopt checks the literal, nullable and string alternatives after
    // looking for a boolean operand, even for a negated option.
    if !modpkg_cli::npx::npm_boolean(key) {
        return Ok(false);
    }
    let operand = inline.or_else(|| iter.peek().map(|s| s.as_str()));
    if let Some(value) = operand
        && modpkg_cli::npx::mixed_operand(key, value)
    {
        // Browser is [null, Boolean, String]. nopt consumes a string
        // operand, then the first matching validator coerces it.
        let value = if key == "browser" {
            match value.trim_matches(js_space) {
                "null" => "null",
                "" | "false" => "false",
                s if number(s).and_then(|n| n.as_f64()) == Some(0.0) => "false",
                _ => "true",
            }
        } else {
            value
        };
        cli.insert(key.into(), value.into());
        if inline.is_none() {
            iter.next();
        }
        return Ok(true);
    }
    let enabled = boolean_operand(inline, iter)?;
    cli.insert(key.into(), (enabled != negated).to_string());
    Ok(true)
}

// nopt consumes only a literal true or false following a Boolean flag.
pub(super) fn boolean_operand(
    inline: Option<&str>,
    iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
) -> Result<bool, String> {
    match inline {
        None => Ok(iter
            .next_if(|s| matches!(s.as_str(), "true" | "false"))
            .is_none_or(|s| s == "true")),
        Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err("EUSAGE: expected a boolean config value".into()),
    }
}

fn parse(
    args: &[String],
    validate: bool,
    order: &mut Vec<String>,
    ordinary_command: Option<&str>,
) -> Result<(Config, Vec<String>), String> {
    parse_with_loader(args, validate, order, ordinary_command, |cli, _| {
        Config::load_with_cli(Path::new("."), &cli)
    })
}

/// Report workspace discovery once, after configuration precedence is known.
pub(super) fn log_discovery(config: &Config) {
    let suppress_warnings = matches!(config.get("loglevel"), Some("silent" | "error"));
    let verbose = matches!(config.get("loglevel"), Some("verbose" | "silly"));
    let color = config.color_for_tty(std::io::stderr().is_terminal());
    for message in config.discovery_messages() {
        let level = if message.starts_with("ignoring workspace config") && !suppress_warnings {
            "warn"
        } else if verbose || config.get("loglevel") == Some("info") {
            "info"
        } else {
            continue;
        };
        eprintln!(
            "{} {}",
            modpkg_cli::display::log_prefix("mod", level, "config", color),
            modpkg_cli::error_message::terminal(message)
        );
    }
}

/// Registry reads report the canonical npm command even for aliases.
pub(super) fn parse_registry_read(
    options: &[String],
    args: &[String],
    command: &'static str,
) -> Result<(Config, Vec<String>), String> {
    let (mut cfg, operands) = parse_project_with_options(
        options,
        super::workspaces::explicit_switch(args),
        None,
        None,
        |_| true,
        [("npm-command".into(), command.into())].into(),
    )?;
    if let Some(version) = cfg.launcher_node().map(str::to_owned) {
        let mut env = BTreeMap::new();
        let runtime = super::script_env::runtime_context(&version, &mut env);
        let workspace = cfg.get("workspaces") == Some("true")
            || cfg.get_all("workspace").iter().any(|s| !s.is_empty());
        cfg.set_registry_runtime(runtime, &env, workspace);
    }
    Ok((cfg, operands))
}

/// Resolve project configuration before expanding workspace package specs.
/// A caller-provided prefix disables implicit parent workspace discovery.
pub(super) fn parse_project_options(
    args: &[String],
    workspaces: Option<bool>,
    foreground: Option<bool>,
    shell: Option<&str>,
) -> Result<(Config, Vec<String>), String> {
    parse_project_if(args, workspaces, foreground, shell, |_| true)
}

/// Dispatch mixed read/write commands after option binding. Do not change the
/// configuration source for a mutation based on a flag value named "ls".
pub(super) fn parse_project_if(
    args: &[String],
    workspaces: Option<bool>,
    foreground: Option<bool>,
    shell: Option<&str>,
    discover: impl FnOnce(Option<&str>) -> bool,
) -> Result<(Config, Vec<String>), String> {
    parse_project_with_options(
        args,
        workspaces,
        foreground,
        shell,
        discover,
        BTreeMap::new(),
    )
}

/// Merge already parsed command options into the CLI layer before discovery.
/// This allows repeated dependency selectors to retain npm's precedence over
/// project settings while reusing the same project and prefix resolution.
pub(super) fn parse_project_with_options(
    args: &[String],
    workspaces: Option<bool>,
    foreground: Option<bool>,
    shell: Option<&str>,
    discover: impl FnOnce(Option<&str>) -> bool,
    bound: BTreeMap<String, String>,
) -> Result<(Config, Vec<String>), String> {
    let mut parts = args.splitn(2, |arg| arg == "--");
    let options = parts.next().unwrap_or_default();
    let tail = parts.next().unwrap_or_default();
    let (cfg, mut fields) =
        parse_with_loader(options, true, &mut Vec::new(), None, |mut cli, action| {
            cli.extend(bound);
            if !discover(action.or_else(|| tail.first().map(String::as_str))) {
                return Config::load_with_cli(Path::new("."), &cli);
            }
            if let Some(enabled) = foreground {
                cli.insert("foreground-scripts".into(), enabled.to_string());
            }
            if let Some(shell) = shell {
                cli.insert("script-shell".into(), shell.to_owned());
            }
            if let Some(enabled) = workspaces {
                cli.insert("workspaces".into(), enabled.to_string());
            }
            if crate::utils::cmd_list::invocation_directory().is_some() {
                Config::load_with_cli(Path::new("."), &cli)
            } else {
                Config::discover_with_cli(Path::new("."), &cli)
            }
        })?;
    fields.extend_from_slice(tail);
    Ok((cfg, fields))
}

fn parse_with_loader(
    args: &[String],
    validate: bool,
    order: &mut Vec<String>,
    ordinary_command: Option<&str>,
    load: impl FnOnce(BTreeMap<String, String>, Option<&str>) -> std::io::Result<Config>,
) -> Result<(Config, Vec<String>), String> {
    let mut unknown = vec![];
    let mut cli = BTreeMap::new();
    let mut fields = Vec::new();
    let mut workspace = false;
    let mut ordinary_arguments: Vec<_> = ordinary_command.into_iter().collect();
    // Preserve nopt's boolean operands separately from the literal strings
    // "true" and "false" until we render option diagnostics.
    let mut choice_booleans = BTreeMap::new();
    let mut iter = args.iter().peekable();
    while let Some(a) = iter.next() {
        let action = fields.first().map(String::as_str);
        // Only inspect option positions. A value such as --package --workspace
        // is consumed by the preceding option, and a later --no-workspaces
        // can cancel --workspaces without cancelling an explicit filter.
        if !validate && a.starts_with('-') {
            let (flag, inline) = a
                .split_once('=')
                .map_or((a.as_str(), None), |(k, v)| (k, Some(v)));
            match flag {
                "-w" | "--workspace" => {
                    workspace = true;
                    if inline.is_none() {
                        iter.next_if(|s| *s != "--");
                    }
                    continue;
                }
                "-ws" | "--workspaces" | "--no-workspaces" => {
                    // nopt treats workspaces as [null, Boolean]. A null
                    // operand resets inherited selection, even after no-.
                    let value = if inline == Some("null")
                        || (inline.is_none() && iter.next_if(|s| *s == "null").is_some())
                    {
                        "null".to_owned()
                    } else {
                        let enabled = if matches!(action, Some("get" | "list" | "ls"))
                            && let Some(extra) = inline
                            && !matches!(extra, "true" | "false")
                            && !extra.starts_with('-')
                        {
                            // An attached non-boolean is a separate literal
                            // key; do not consume a following option value.
                            fields.push(extra.to_owned());
                            true
                        } else {
                            boolean_operand(inline, &mut iter)?
                        };
                        (enabled != (flag == "--no-workspaces")).to_string()
                    };
                    if !cli.contains_key("workspaces") {
                        order.push("workspaces".into());
                    }
                    cli.insert("workspaces".into(), value);
                    continue;
                }
                _ => {}
            }
        }
        // Expand shorthands at option positions only. In particular, the
        // operand of --package may literally be -g or -l. Keep other edit
        // operands on their existing literal parser.
        if !validate
            && (matches!(action, None | Some("get" | "list" | "ls"))
                || matches!(a.as_str(), "-g" | "-g=false" | "-g=true" | "-l")
                || matches!(
                    modpkg_cli::npx::npm_shorthand(a.trim_start_matches('-')),
                    ["--loglevel", _]
                ))
        {
            if action.is_some() && a == "--" {
                fields.extend(iter.cloned());
                break;
            }
            // nopt splits --flag=value before boolean lookahead. A value
            // other than true/false or an allowed mixed operand remains
            // another requested key. Keep edits on their literal parser.
            if action == Some("get")
                && let Some((flag, value)) = a.split_once('=')
                && !value.starts_with('-')
                && (matches!(
                    modpkg_cli::npx::npm_shorthand(flag.trim_start_matches('-')),
                    ["--loglevel", _]
                ) || (modpkg_cli::npx::completion_boolean(flag)
                    && !modpkg_cli::npx::boolean_operand(flag, value)))
            {
                let mut empty = args[..0].iter().peekable();
                if read_flag_ordered(flag, &mut empty, &mut cli, order)? {
                    fields.push(value.to_owned());
                    continue;
                }
            }
            if matches!(action, Some("get" | "list" | "ls"))
                && let Some(option) = a.strip_prefix("--")
            {
                let (flag, inline) = option
                    .split_once('=')
                    .map_or((option, None), |(k, v)| (k, Some(v)));
                let (key, negated) = modpkg_cli::npx::npm_negation(flag);
                let list = matches!(key, "omit" | "include");
                let choices = config_choices(key);
                if !list {
                    choice_booleans.remove(&(key, 0));
                }
                let path = modpkg_config::typed_field::npm_path(key);
                if (list || choices.is_some() || validated_scalar(key) || path)
                    && (flag != key
                        || (inline.is_none() && iter.peek().is_none_or(|arg| *arg == "--")))
                {
                    let repeated = cli.contains_key(key);
                    if !repeated {
                        order.push(key.to_owned());
                    }
                    let next = inline.or_else(|| iter.peek().copied().map(String::as_str));
                    let literal = next.filter(|v| {
                        !path && !validated_scalar(key) && invalid_requirement(key, v).is_none()
                    });
                    let boolean = next.filter(|v| matches!(*v, "true" | "false"));
                    if literal.is_some() || boolean.is_some() {
                        if inline.is_none() {
                            iter.next();
                        }
                    } else if let Some(extra) = inline {
                        fields.push(extra.to_owned());
                    }
                    let value = cli.entry(key.to_owned()).or_default();
                    let index = if list {
                        let index = value.matches("\n\n").count() + usize::from(repeated);
                        if index > 0 {
                            value.push_str("\n\n");
                        }
                        index
                    } else {
                        value.clear();
                        0
                    };
                    let enabled = (boolean != Some("false")) != negated;
                    if let Some(raw) = literal {
                        value.push_str(raw);
                    } else if !enabled
                        && (matches!(key, "https-proxy" | "before")
                            || choices.is_some_and(|c| c.contains(&"null")))
                    {
                        value.push_str("null");
                    } else {
                        choice_booleans.insert((key, index), enabled);
                        value.push_str(if enabled { "true" } else { "false" });
                    }
                    continue;
                }
            }
            if read_flag_ordered(a, &mut iter, &mut cli, order)? {
                continue;
            }
        }
        if validate && a == "-f" {
            let enabled = boolean_operand(None, &mut iter)?;
            cli.insert("force".into(), enabled.to_string());
            continue;
        }
        let Some(flag) = a.strip_prefix("--") else {
            fields.push(a.clone());
            continue;
        };
        let (key, value) = flag
            .split_once('=')
            .map_or((flag, None), |(k, v)| (k, Some(v)));
        let name = key.strip_prefix("no-").unwrap_or(key);
        if matches!(name, "update-notifier" | "fund" | "audit" | "force")
            || (validate && name == "legacy-peer-deps")
        {
            let enabled = boolean_operand(value, &mut iter)? == (key == name);
            cli.insert(name.into(), enabled.to_string());
            continue;
        }
        if matches!(key, "json" | "no-json")
            || (!validate && matches!(key, "global" | "no-global" | "local"))
        {
            let enabled = boolean_operand(value, &mut iter)?;
            let name = match key {
                "json" | "no-json" => "json",
                _ => "global",
            };
            cli.insert(name.into(), (enabled == (name == key)).to_string());
            continue;
        }
        if validate
            && matches!(
                key,
                "description" | "no-description" | "desc" | "no-parseable"
            )
        {
            let enabled = boolean_operand(value, &mut iter)?;
            let name = if key == "no-parseable" {
                "parseable"
            } else {
                "description"
            };
            cli.insert(name.into(), (enabled != key.starts_with("no-")).to_string());
            continue;
        }
        if validate && key == "silent" && value.is_none() {
            cli.insert("loglevel".into(), "silent".into());
            continue;
        }
        let value = match key {
            "strict-npmrc" | "dry-run" | "package-lock-only" | "ignore-scripts" | "no-browser"
            | "browser" | "long" | "offline" | "prefer-offline" | "global" | "parseable"
            | "color" | "unicode" | "prefer-online" => value.unwrap_or("true"),
            "include-attestations" => value.unwrap_or("true"),
            "no-strict-npmrc" | "no-color" | "no-unicode" | "no-include-attestations" => {
                cli.insert(key[3..].to_owned(), "false".into());
                continue;
            }
            "loglevel"
            | "cache"
            | "registry"
            | "user-agent"
            | "allow-remote"
            | "allow-git"
            | "allow-file"
            | "allow-directory"
            | "replace-registry-host"
            | "prefix"
            | "scope"
            | "otp"
            | "auth-type"
            | "audit-registry"
            | "audit-level"
            | "tag"
            | "editor"
            | "userconfig"
            | "globalconfig"
            | "location"
            | "searchopts"
            | "searchlimit"
            | "which"
            | "searchexclude"
            | "fetch-timeout"
            | "fetch-retries"
            | "fetch-retry-factor"
            | "fetch-retry-mintimeout"
            | "fetch-retry-maxtimeout"
            | "maxsockets"
            | "before"
            | "min-release-age"
            | "min-release-age-exclude"
            | "omit" => value
                .or_else(|| iter.next().map(String::as_str))
                .filter(|s| !s.is_empty())
                .ok_or("EUSAGE: missing option value")?,
            _ if validate => {
                unknown.push(key);
                continue;
            }
            // npm config get skips BaseCommand's unknown-option check.
            // Without '=', only a literal boolean belongs to this option.
            _ if matches!(action, None | Some("get"))
                && let Some(name) = crate::utils::cmd_list::unknown_option(a)
                && !is_private(name, value.unwrap_or_default())
                && !name.chars().any(char::is_control) =>
            {
                let resolved = if let Some(raw) = value.filter(|_| name == key) {
                    raw.to_owned()
                } else {
                    if value.is_none()
                        && let Some(next) = iter.peek().copied().map(String::as_str)
                        && !matches!(next, "" | "true" | "false")
                        && !next.starts_with('-')
                        && !is_private(next, next)
                        && !ordinary_arguments.contains(&next)
                    {
                        ordinary_arguments.push(next);
                    }
                    let (_, negated) = modpkg_cli::npx::npm_negation(key);
                    (boolean_operand(value, &mut iter)? != negated).to_string()
                };
                // nopt promotes repeated unknown names to arrays.
                unknown.push(name);
                cli.entry(name.to_owned())
                    .and_modify(|list| list.push_str("\n\n"))
                    .or_default()
                    .push_str(&resolved);
                continue;
            }
            _ => return Err("EUSAGE: unsupported option".into()),
        };
        cli.insert(key.to_owned(), value.to_owned());
    }
    // nopt validates the last occurrence of each scalar. Omitting an
    // invalid option reveals the value from the next config layer.
    let mut invalid = Vec::new();
    if !validate {
        // Leading flags are bound before the action is known. A mutation
        // must still reject unknown switches before loading any settings.
        if !unknown.is_empty() && fields.first().is_none_or(|action| action != "get") {
            return Err("EUSAGE: unsupported option".into());
        }
        for key in order.iter() {
            let Some(value) = cli.get(key) else { continue };
            if matches!(key.as_str(), "omit" | "include")
                && matches!(
                    fields.first().map(String::as_str),
                    Some("get" | "list" | "ls")
                )
            {
                // nopt checks each list member, retaining valid siblings and
                // reporting even duplicate invalid entries in key order.
                let mut valid = Vec::new();
                for (index, item) in value.split("\n\n").enumerate() {
                    let item = item.trim_matches(js_space);
                    if let Some(reason) = invalid_requirement(key, item) {
                        let display = choice_booleans
                            .get(&(key.as_str(), index))
                            .map_or_else(|| invalid_display(key, item), bool::to_string);
                        invalid.push((key, display, reason));
                    } else {
                        valid.push(item);
                    }
                }
                cli.insert(key.clone(), valid.join("\n\n"));
                continue;
            }
            // A bare path option produces a Boolean, unlike the literal
            // strings in --cache=true and --cache=false, which name paths.
            if modpkg_config::typed_field::npm_path(key)
                && let Some(boolean) = choice_booleans.get(&(key.as_str(), 0))
            {
                if !boolean && modpkg_config::typed_field::nullable_path(key) {
                    cli.insert(key.clone(), "null".into());
                } else {
                    invalid.push((key, boolean.to_string(), "valid filesystem path".into()));
                    cli.remove(key);
                }
                continue;
            }
            let value = value.trim_matches(js_space);
            if let Some(requirement) = invalid_requirement(key, value) {
                if !matches!(
                    fields.first().map(String::as_str),
                    Some("get" | "list" | "ls")
                ) {
                    return Err("EUSAGE: invalid config option".into());
                }
                let display = choice_booleans
                    .get(&(key.as_str(), 0))
                    .map_or_else(|| invalid_display(key, value), bool::to_string);
                invalid.push((key, display, requirement));
                cli.remove(key);
            }
        }
    }
    let cfg = load(cli, fields.first().map(String::as_str)).map_err(|e| e.to_string())?;
    if validate {
        crate::base_cmd::validate_cli(&cfg, &unknown, |message| eprintln!("mod warn {message}"))?;
    } else {
        if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
            for arg in ordinary_arguments {
                let arg = modpkg_cli::error_message::terminal(arg);
                eprintln!("mod warn \"{arg}\" is being parsed as a normal command line argument.");
            }
            for (key, display, requirement) in invalid {
                warn_invalid(&cfg, Source::Cli, key, &display, &requirement);
            }
        }
        crate::base_cmd::validate_extension_source(&cfg)?;
        // npm checks workspace dispatch after loading all config sources.
        // Global mode has already excluded the project npmrc at this point.
        let workspace = workspace || !cfg.get_all("workspace").is_empty();
        if workspace && cfg.get("workspaces") == Some("false") {
            return Err(super::workspaces::WORKSPACE_CONFLICT.into());
        }
        if workspace || cfg.get("workspaces") == Some("true") {
            if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
                return Err("Workspaces not supported for global packages".into());
            }
            return Err("ENOWORKSPACES: This command does not support workspaces.".into());
        }
    }
    Ok((cfg, fields))
}
fn protected(cfg: &Config, key: &str) -> bool {
    cfg.interpolated(key)
        || is_private(key, "")
        || cfg.get_all(key).iter().any(|v| is_private(key, v))
}
fn source_name(s: Source) -> &'static str {
    match s {
        Source::Default => "default",
        Source::Builtin => "builtin",
        Source::Global => "global",
        Source::User => "user",
        Source::Project => "project",
        Source::Environment => "env",
        Source::Cli => "cli",
    }
}
fn source_description(cfg: &Config, source: Source) -> String {
    match source {
        Source::Default => "default values".into(),
        Source::Environment => "environment".into(),
        Source::Cli => "command line options".into(),
        _ => cfg
            .path(source)
            .and_then(|p| p.to_str())
            .filter(|p| {
                !is_private("", p)
                    && !cfg.interpolated("globalconfig")
                    && !cfg.interpolated("userconfig")
                    && !cfg.interpolated("prefix")
            })
            .unwrap_or("configuration file")
            .into(),
    }
}
fn private_value(key: &str, value: &Value) -> bool {
    match value {
        Value::String(v) => is_private(key, v),
        Value::Array(a) => a.iter().any(|v| private_value(key, v)),
        _ => is_private(key, ""),
    }
}
fn environment() {
    let mut seen = std::collections::HashSet::new();
    for (key, value) in std::env::vars_os() {
        let (Some(key), Some(value)) = (key.to_str(), value.to_str()) else {
            continue;
        };
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "http_proxy" | "https_proxy" | "proxy" | "no_proxy"
        ) && seen.insert(lower)
        {
            if seen.len() == 1 {
                println!("; environment-related config\n");
            }
            let display = if is_private(key, value) || value.contains('@') {
                "(protected)".to_owned()
            } else {
                Value::from(value).to_string()
            };
            println!("; {key} = {display}");
        }
    }
    if !seen.is_empty() {
        println!();
    }
}
fn publish_config(cfg: &Config) {
    let Ok(prefix) = super::prefix::local_prefix() else {
        return;
    };
    let Ok(pkg) = modpkg_package_json::PackageJson::load(&prefix) else {
        return;
    };
    let Some(config) = pkg.content["publishConfig"].as_object() else {
        return;
    };
    let mut diagnostics = modpkg_config::Diagnostics::default();
    println!(
        "\n; \"publishConfig\" from {}\n; This set of config values will be used at publish-time.",
        prefix.join("package.json").display()
    );
    // npm checks keys in manifest order before sorting the listing.
    let warn = !matches!(cfg.get("loglevel"), Some("silent" | "error"));
    let mut entries = BTreeMap::new();
    for (key, value) in config {
        if key.chars().any(char::is_control) || key.contains(['@', '?', '#']) && !valid_option(key)
        {
            continue;
        }
        if warn {
            diagnostics.check_unknown(modpkg_config::Origin::PublishConfig, key);
        }
        entries.insert(key, value);
    }
    let mut first = true;
    for (key, value) in entries {
        let display = if private_value(key, value)
            || value.is_object()
            || value.is_array()
            || value.as_str().is_some_and(|v| v.contains("${"))
        {
            "(protected)".into()
        } else {
            value.to_string()
        };
        if first {
            println!();
            first = false;
        }
        println!("{key} = {display}");
    }
    for warning in diagnostics.take_warnings() {
        eprintln!("mod warn {warning}");
    }
}
fn footer(cfg: &Config) {
    let path = |value: Option<std::path::PathBuf>| {
        value
            .and_then(|p| p.into_os_string().into_string().ok())
            .filter(|s| !is_private("", s))
            .unwrap_or_else(|| "unknown".to_string())
    };
    let cwd = std::env::current_dir().ok();
    let binary = if cfg!(windows) { "node.exe" } else { "node" };
    let node = std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(binary))
            .find(|p| p.is_file())
    });
    // process.execPath resolves symlinks on Unix. Keep the normal Windows
    // spelling instead of introducing a verbatim path prefix.
    #[cfg(unix)]
    let node = node.map(|path| path.canonicalize().unwrap_or(path));
    let version = cfg
        .launcher_node()
        .map(str::to_owned)
        .or_else(|| {
            node.as_deref()
                .and_then(super::run_script::engines::node_runtime_at)
                .map(|v| format!("v{v}"))
        })
        .unwrap_or_else(|| "unknown".to_string());
    println!("; node bin location = {}", path(node));
    println!("; node version = {version}");
    println!(
        "; npm local prefix = {}",
        path(super::prefix::local_prefix().ok())
    );
    println!("; npm version = {}", super::script_env::NPM_VERSION);
    println!("; cwd = {}", path(cwd));
    println!("; HOME = {}", path(std::env::home_dir()));
    println!("; Run `mod config ls -l` to show all defaults.");
}

// Legacy npmrc entries may lack the trailing slash before the auth field.
// Report a bare host only, never userinfo, paths, substitutions or values.
fn legacy_auth(key: &str) -> bool {
    key.strip_prefix("//")
        .and_then(|v| v.strip_suffix(":_auth"))
        .is_some_and(|host| {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        })
}

// lib/npm.js normalizes only the active scope, preserving the source and
// any lower-priority values shown as overridden in the long listing.
fn display_layers(cfg: &Config, order: &[String]) -> BTreeMap<Source, BTreeMap<String, Value>> {
    let mut layers = cfg.display_layers();
    // buildOmitList and the legacy strategy flatteners also materialize
    // public settings on the calling layer. Never flatten registry settings
    // or authentication data into a printable object.
    let mut inputs = serde_json::Map::new();
    for (&source, layer) in &mut layers {
        let mut update_lists = false;
        for key in [
            "also",
            "dev",
            "include",
            "omit",
            "only",
            "optional",
            "production",
        ] {
            if let Some(value) = layer.get(key) {
                // An explicitly empty CLI list overrides inherited entries.
                let value = if source == Source::Cli
                    && matches!(key, "omit" | "include")
                    && value
                        .as_array()
                        .is_some_and(|items| items.len() == 1 && items[0] == "")
                {
                    Value::Array(Vec::new())
                } else {
                    value.clone()
                };
                inputs.insert(key.to_owned(), value);
                update_lists = true;
            }
        }
        if source == Source::Default {
            continue;
        }
        if update_lists {
            modpkg_config::flatten(&mut inputs, &mut serde_json::Map::new());
            for key in ["omit", "include"] {
                if let Some(value) = inputs.get(key) {
                    layer.insert(key.to_owned(), value.clone());
                }
            }
        }
        if layer.contains_key("legacy-bundling") || layer.contains_key("global-style") {
            let mut flags = serde_json::Map::new();
            visit_loaded_keys(cfg, source, order, |key| {
                if matches!(key, "legacy-bundling" | "global-style")
                    && let Some(value) = layer.get(key)
                {
                    flags.insert(key.to_owned(), value.clone());
                }
            });
            let mut flat = serde_json::Map::new();
            modpkg_config::flatten(&mut flags, &mut flat);
            if let Some(value) = flat.remove("installStrategy") {
                layer.insert("install-strategy".into(), value);
            }
        }
    }
    // npm's save-exact flattener writes save-prefix back onto the current
    // layer. A derived key follows the explicitly loaded keys in that layer.
    let mut prefix = Value::Null;
    let mut exact = false;
    for layer in layers.values_mut() {
        if let Some(value) = layer.get("save-exact") {
            exact = value.as_bool().unwrap_or(false);
        } else if !layer.contains_key("save-prefix") {
            continue;
        }
        if exact {
            prefix = Value::String(String::new());
        } else if let Some(value) = layer.get("save-prefix") {
            prefix = value.clone();
        }
        layer.insert("save-prefix".into(), prefix.clone());
    }
    // @npmcli/config adds this read-only value during loadDefaults.
    layers
        .entry(Source::Default)
        .or_default()
        .insert("npm-version".into(), super::script_env::NPM_VERSION.into());
    if let Some(source) = cfg.source("scope")
        && let Some(Value::String(scope)) = layers
            .get_mut(&source)
            .and_then(|layer| layer.get_mut("scope"))
        && !scope.is_empty()
        && !scope.starts_with('@')
    {
        scope.insert(0, '@');
    }
    layers
}

pub(super) fn report_deprecated(cfg: &Config, order: &[String]) {
    deprecated::report(cfg, order);
}

// CLI and npmrc names were captured at parse time. npm reads environment
// declarations in process order before applying case and underscore rules.
fn visit_loaded_keys(cfg: &Config, source: Source, order: &[String], mut visit: impl FnMut(&str)) {
    match source {
        Source::Cli => order.iter().for_each(|key| visit(key)),
        Source::Environment => {
            let mut seen = std::collections::HashSet::new();
            for (name, _) in std::env::vars_os() {
                if let Some(key) = name.to_str().and_then(modpkg_config::environment_key)
                    && !seen.contains(&key)
                {
                    visit(&key);
                    seen.insert(key);
                }
            }
        }
        _ => cfg.file_keys(source).for_each(visit),
    }
}

// npm iterates the prototype chain from CLI down to defaults. Order
// only the entries that already passed the effective-source and privacy
// checks. Looking up raw values here could disclose overridden credentials.
fn list_json(
    cfg: &Config,
    order: &[String],
    layers: BTreeMap<Source, BTreeMap<String, Value>>,
) -> Result<(), String> {
    let mut public = serde_json::Map::new();
    for (source, mut layer) in layers.into_iter().rev() {
        let mut append = |key: &str| {
            if let Some((name, value)) = layer.remove_entry(key) {
                public.insert(name, value);
            }
        };
        if source == Source::Default {
            for (definition, _) in modpkg_config::definition::reference()? {
                append(&definition.key);
            }
            append("npm-version");
        } else {
            visit_loaded_keys(cfg, source, order, &mut append);
            append("omit");
            append("include");
        }
        public.extend(layer);
    }
    let json = modpkg_package_json::render_js_json(&public, "  ").map_err(|e| e.to_string())?;
    println!("{}", crate::utils::error_message::terminal_json(&json));
    Ok(())
}

fn list(cfg: &Config, json: bool, order: &[String]) -> Result<(), String> {
    let mut public = BTreeMap::new();
    let mut groups = BTreeMap::new();
    let layers = display_layers(cfg, order);
    let mut derived = BTreeMap::new();
    for (&source, layer) in &layers {
        for key in ["save-prefix", "install-strategy", "include", "omit"] {
            if layer.contains_key(key) {
                derived.insert(key, source);
            }
        }
    }
    for (source, mut layer) in layers {
        if !json && source == Source::Default && cfg.get("long") != Some("true") {
            continue;
        }
        if source == Source::Default {
            for key in ["allow-scripts", "noproxy"] {
                if layer.get(key).is_some_and(|v| v == "") {
                    layer.insert(key.into(), serde_json::json!([""]));
                }
            }
        }
        // Both list modes pass Dates through JSON.stringify. Do not
        // rewrite the stored setting used for dependency resolution.
        if let Some(Value::String(before)) = layer.get_mut("before")
            && let Some(date) = timestamp(before).and_then(chrono::DateTime::from_timestamp_millis)
        {
            *before = date.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        }
        for (key, value) in layer {
            let version = source == Source::Default && key == "npm-version";
            if !(valid_option(&key) || version || legacy_auth(&key)) || cfg.interpolated(&key) {
                continue;
            }
            let effective = if version {
                Source::Default
            } else if let Some(&source) = derived.get(key.as_str()) {
                source
            } else {
                cfg.source(&key).unwrap_or(Source::Default)
            };
            let unset = source == Source::Default
                && value.is_null()
                && matches!(key.as_str(), "cert" | "key" | "otp" | "token-description");
            let private = !unset && private_value(&key, &value);
            let value = if modpkg_config::typed_field::npm_number(&key)
                && value.as_str().and_then(infinite_number).is_some()
            {
                Value::Null
            } else {
                value
            };
            if json {
                if effective == source && !private {
                    public
                        .entry(source)
                        .or_insert_with(BTreeMap::new)
                        .insert(key, value);
                }
            } else {
                let display = if private {
                    value
                        .as_str()
                        .filter(|_| effective == source && source == Source::User)
                        .and_then(|s| masked_proxy(&key, s))
                        .map(|s| Value::String(s).to_string())
                        .unwrap_or_else(|| "(protected)".to_owned())
                } else {
                    modpkg_package_json::render_js_value(&value, "").map_err(|e| e.to_string())?
                };
                let line = if effective == source {
                    format!("{key} = {display}")
                } else {
                    format!(
                        "; {key} = {display} ; overridden by {}",
                        source_name(effective)
                    )
                };
                groups.entry(source).or_insert_with(Vec::new).push(line);
            }
        }
    }
    if json {
        return list_json(cfg, order, public);
    }
    let long = cfg.get("long") == Some("true");
    let mut groups = groups.into_iter().peekable();
    while let Some((source, mut lines)) = groups.next() {
        lines.sort_by_key(|line| !line.starts_with('_'));
        println!(
            "; \"{}\" config from {}\n\n{}",
            source_name(source),
            source_description(cfg, source),
            crate::utils::error_message::terminal_lines(&lines.join("\n"))
        );
        if !long || groups.peek().is_some() {
            println!();
        }
    }
    if !long {
        environment();
        footer(cfg);
    }
    if cfg.get("global") != Some("true") && cfg.get("location") != Some("global") {
        publish_config(cfg);
    }
    Ok(())
}
fn get_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(_) => modpkg_package_json::field_label(value)
            .unwrap_or_default()
            .into_owned(),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    get_text(item)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        value => value.to_string(),
    }
}
fn location(cfg: &Config) -> Result<Source, String> {
    if cfg.get("global") == Some("true") {
        return Ok(Source::Global);
    }
    match cfg.get("location").unwrap_or("user") {
        "global" => Ok(Source::Global),
        "user" => Ok(Source::User),
        "project" => Ok(Source::Project),
        _ => Err("EUSAGE: invalid config location".into()),
    }
}
// npm's buildOmitList treats false and null as empty arrays. A truthy
// scalar cannot be iterated or accept entries derived from legacy flags.
pub(super) fn validate_dependency_lists(cfg: &Config) -> Result<(), String> {
    for source in [Source::Global, Source::User, Source::Project] {
        for key in ["omit", "include"] {
            let Some(value) = cfg.dependency_list_literal(source, key) else {
                continue;
            };
            let kind = match value {
                Value::Bool(true) => "boolean true".to_owned(),
                Value::Number(n) if n.as_f64() != Some(0.0) => format!("number {n}"),
                _ => continue,
            };
            let last = |key| cfg.get_all_at(source, key).last().map(String::as_str);
            let adds_entry = if key == "omit" {
                matches!(last("only"), Some("prod" | "production"))
                    || last("production") == Some("true")
                    || last("optional") == Some("false")
            } else {
                matches!(last("also"), Some("dev" | "development"))
                    || last("dev") == Some("true")
                    || last("production") == Some("false")
                    || last("optional") == Some("true")
            };
            if adds_entry {
                return Err(format!("{key}.push is not a function"));
            }
            if key == "include"
                && !cfg.get_all_at(source, "omit").is_empty()
                && !matches!(
                    cfg.dependency_list_literal(source, "omit"),
                    Some(Value::Bool(false) | Value::Null)
                )
            {
                return Err("include.includes is not a function".into());
            }
            return Err(format!(
                "{kind} is not iterable (cannot read property Symbol(Symbol.iterator))"
            ));
        }
    }
    Ok(())
}

// Reading an invalid dependency option from a loaded layer warns without
// changing its value. CLI entries were validated separately by nopt.
pub(super) fn report_dependency_sources(cfg: &Config) {
    for source in [
        Source::Environment,
        Source::Project,
        Source::User,
        Source::Global,
    ] {
        if ["include", "omit", "lockfile-version"]
            .iter()
            .all(|key| cfg.get_all_at(source, key).is_empty())
        {
            continue;
        }
        visit_loaded_keys(cfg, source, &[], |key| {
            if !matches!(key, "omit" | "include" | "lockfile-version") {
                return;
            }
            let literal = if key == "lockfile-version" {
                None
            } else {
                cfg.dependency_list_literal(source, key)
            };
            if literal.as_ref().is_some_and(|v| !v.is_array()) {
                return;
            }
            for (index, value) in cfg.get_all_at(source, key).iter().enumerate() {
                if key == "lockfile-version" && value == "false" {
                    continue;
                }
                let Some(requirement) = invalid_requirement(key, value) else {
                    continue;
                };
                let display = if cfg.interpolated(key) || is_private(key, value) {
                    "(protected)".into()
                } else if let Some(item) = literal
                    .as_ref()
                    .and_then(|v| v.get(index))
                    .filter(|v| !v.is_string())
                {
                    item.to_string()
                } else {
                    invalid_display(key, value)
                };
                warn_invalid(cfg, source, key, &display, &requirement);
            }
        });
    }
}

pub(super) fn dependency_requirement(key: &str) -> &'static str {
    if key == "omit" {
        "one or more of: dev, optional, peer"
    } else {
        "one or more of: prod, dev, optional, peer"
    }
}

pub(super) fn invalid_requirement(key: &str, value: &str) -> Option<String> {
    // Date.parse also accepts legacy dates outside the ISO/RFC forms used
    // for rendering. Only reject operands that cannot contain a date here.
    if key == "before" && value != "null" && !value.bytes().any(|b| b.is_ascii_digit()) {
        return Some("one of: null, valid Date string".into());
    }
    if matches!(key, "omit" | "include") {
        return (!(matches!(value, "dev" | "optional" | "peer")
            || (key == "include" && value == "prod")))
            .then(|| dependency_requirement(key).to_owned());
    }
    if url_option(key) {
        let literal = matches!(
            (key, value),
            ("proxy" | "https-proxy", "null")
                | ("proxy", "false")
                | ("init-author-url" | "init.author.url", "")
        );
        return (!literal && url::Url::parse(value).is_err())
            .then(|| "full url with \"http://\"".into());
    }
    if matches!(key, "init-version" | "init.version") {
        return modpkg_node_semver::valid(value)
            .is_none()
            .then(|| "full valid SemVer string".into());
    }
    if key == "umask" {
        return (!modpkg_config::typed_field::valid_umask_string(value))
            .then(|| "octal number in range 0o000..0o777 (0..511)".into());
    }
    if let Some(choices) = config_choices(key) {
        if choices.contains(&value) {
            return None;
        }
        Some(format!("one of: {}", choices.join(", ")))
    } else if modpkg_config::typed_field::npm_number(key) {
        let nullable = modpkg_config::typed_field::nullable_number(key);
        if (nullable && value == "null")
            || infinite_number(value).is_some()
            || modpkg_config::typed_field::number(value).is_some()
        {
            return None;
        }
        if nullable {
            Some("one of: null, numeric value".to_owned())
        } else {
            Some("numeric value".to_owned())
        }
    } else {
        None
    }
}

pub(super) fn warn_invalid(cfg: &Config, source: Source, key: &str, value: &str, reason: &str) {
    let color = cfg.color_for_tty(std::io::stderr().is_terminal());
    let prefix = modpkg_cli::display::log_prefix("mod", "warn", "invalid config", color);
    let where_set = source_description(cfg, source);
    eprintln!("{prefix} {key}={value} set in {where_set}");
    eprintln!("{prefix} Must be {reason}");
}

pub(super) fn invalid_display(key: &str, value: &str) -> String {
    // Display public version numbers, short plain words or dependency types.
    if value.len() <= 24
        && ((matches!(
            key,
            "lockfile-version" | "umask" | "init-version" | "init.version"
        ) && value.parse::<f64>().is_ok())
            || value.bytes().all(|b| b.is_ascii_alphabetic())
            || (matches!(key, "include" | "omit")
                && value
                    .split(',')
                    .all(|s| matches!(s, "dev" | "optional" | "prod" | "peer"))))
    {
        format!("{value:?}")
    } else {
        "(protected)".to_owned()
    }
}

fn update(cfg: &Config, args: &[String], delete: bool) -> Result<(), String> {
    let source = location(cfg)?;
    let mut changes = BTreeMap::new();
    let mut order = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (key, value) = if delete {
            (arg.as_str(), "")
        } else if let Some((key, value)) = arg.split_once('=') {
            (key, value)
        } else {
            (arg.as_str(), iter.next().map_or("", String::as_str))
        };
        // config.js keyValues trims assignments, but del passes the exact
        // argument to config.delete. A padded key must not delete its
        // unpadded counterpart in the npmrc.
        let trimmed = key.trim_matches(js_space);
        if delete && key != trimmed {
            continue;
        }
        let key = trimmed;
        let value = value.trim_matches(js_space);
        if !delete {
            if !valid_option(key) {
                // Echo ordinary option names, never a registry credential,
                // an interpolated name, or any part of the attempted value.
                let plain =
                    |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase());
                if !is_private(key, "") && key.len() <= 64 && key.split('-').all(plain) {
                    return Err(format!("`{key}` is not a valid npm option"));
                }
                return Err("not a valid npm option".into());
            }
            deprecated::check_set(key)?;
        }
        if !value.is_empty()
            && !key.starts_with("//")
            && is_private(key, value)
            && !(source == Source::User && masked_proxy(key, value).is_some())
        {
            return Err("protected options require registry-scoped credentials".into());
        }
        if changes.insert(key.to_owned(), value.to_owned()).is_none() {
            order.push(key);
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    cfg.save_ordered(source, &changes, &order)
        .map_err(|e| e.to_string())?;
    if matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        return Ok(());
    }
    for key in order {
        let value = &changes[key];
        if value.is_empty() {
            continue;
        }
        let Some(requirement) = invalid_requirement(key, value) else {
            continue;
        };
        let display = invalid_display(key, value);
        warn_invalid(cfg, source, key, &display, &requirement);
        let color = cfg.color_for_tty(std::io::stderr().is_terminal());
        let prefix = modpkg_cli::display::log_prefix("mod", "warn", "config", color);
        eprintln!("{prefix} omitting invalid config values");
    }
    Ok(())
}
pub fn config(caller: &str, args: &[String], ordinary_command: Option<&str>) -> Result<(), String> {
    let mut order = Vec::new();
    let (cfg, fields) = parse(args, false, &mut order, ordinary_command)?;
    if matches!(
        fields.first().map(String::as_str),
        Some("get" | "list" | "ls")
    ) {
        validate_dependency_lists(&cfg)?;
    }
    report_deprecated(&cfg, &order);
    if cfg.get("force") == Some("true") && !matches!(cfg.get("loglevel"), Some("silent" | "error"))
    {
        eprintln!("mod warn using --force Recommended protections disabled.");
    }
    if cfg
        .get("location")
        .is_some_and(|v| !matches!(v, "user" | "global" | "project"))
    {
        return Err("EUSAGE: invalid config location".into());
    }
    super::run_script::engines::check_project_developer(&cfg)?;
    // npm set checks its own required arguments before delegating to config.
    let usage = || super::help::usage_error(if caller == "set" { "set" } else { "config" }, "");
    let [command, keys @ ..] = fields.as_slice() else {
        return Err(usage());
    };
    match command.as_str() {
        "edit" if keys.is_empty() => return editor::edit(&cfg, location(&cfg)?),
        "fix" if keys.is_empty() => return fix::repair(&cfg),
        // npm get([]) calls list() directly. Only the explicit listing
        // actions select listJson(), and neither filters by positional keys.
        "get" if keys.is_empty() => return list(&cfg, false, &order),
        "list" | "ls" => return list(&cfg, cfg.get("json") == Some("true"), &order),
        "set" if !keys.is_empty() => return update(&cfg, keys, false),
        "delete" | "del" | "rm" if !keys.is_empty() => return update(&cfg, keys, true),
        "get" => {}
        _ => return Err(usage()),
    }
    let mut lines = Vec::new();
    let layers = display_layers(&cfg, &order);
    for key in keys {
        let found = layers.values().rev().find_map(|layer| layer.get(key));
        if key.chars().any(char::is_control)
            || protected(&cfg, key)
            || found.is_some_and(|v| private_value(key, v))
        {
            let field = key
                .rsplit(':')
                .next()
                .filter(|s| {
                    matches!(
                        *s,
                        "_authToken"
                            | "authToken"
                            | "_auth"
                            | "_password"
                            | "password"
                            | "proxy"
                            | "https-proxy"
                            | "email"
                            | "otp"
                            | "username"
                            | "keyfile"
                            | "certfile"
                    )
                })
                .unwrap_or("requested");
            return Err(format!(
                "The {field} option is protected, and cannot be retrieved in this way"
            ));
        }
        let value = match found {
            Some(Value::Null) if key == "cache-max" && cfg.source(key).is_none() => {
                "Infinity".into()
            }
            Some(Value::String(raw)) if modpkg_config::typed_field::npm_number(key) => {
                infinite_number(raw).unwrap_or(raw).to_owned()
            }
            Some(v) => get_text(v),
            None => "undefined".into(),
        };
        lines.push(if keys.len() > 1 {
            format!("{key}={value}")
        } else {
            value
        })
    }
    let output = lines.join("\n");
    println!("{}", crate::utils::error_message::terminal_lines(&output));
    Ok(())
}

#[cfg(test)]
mod option_tests {
    use super::*;

    fn read_flag(
        arg: &str,
        iter: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
        cli: &mut BTreeMap<String, String>,
    ) -> Result<bool, String> {
        read_flag_ordered(arg, iter, cli, &mut Vec::new())
    }

    #[test]
    fn notifier_switches_preserve_registry_operands() {
        let root = tempfile::tempdir().unwrap();
        for (key, flags, expected) in [
            ("update-notifier", &["--no-update-notifier"][..], "false"),
            ("update-notifier", &["--update-notifier", "false"], "false"),
            ("update-notifier", &["--no-update-notifier=false"], "true"),
            (
                "update-notifier",
                &["--update-notifier", "--no-update-notifier", "true"],
                "false",
            ),
            ("audit", &["--no-audit"], "false"),
            ("audit", &["--audit", "false"], "false"),
            ("fund", &["--no-fund", "true"], "false"),
            ("fund", &["--no-fund=false"], "true"),
        ] {
            let args = flags
                .iter()
                .copied()
                .chain(["demo", "version"])
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let (cfg, fields) = parse_with_loader(&args, true, &mut Vec::new(), None, |cli, _| {
                Config::load_from(root.path(), &Default::default(), &cli, None)
            })
            .unwrap();
            assert_eq!(cfg.get(key), Some(expected));
            assert_eq!(fields, ["demo", "version"]);
        }
    }

    #[test]
    fn config_abbreviations_follow_nopt() {
        use std::collections::BTreeSet;

        let aliases: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/config-switches.json"))
                .unwrap();
        let expected: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/config-abbreviations.json"
        ))
        .unwrap();
        let names = aliases["shorthands"].as_object().unwrap();
        let mut prefixes = BTreeSet::new();
        let options = Config::definition_names().map(str::to_owned);
        for name in options.chain(names.keys().cloned()) {
            for len in 1..=name.len() {
                prefixes.insert(name[..len].to_owned());
            }
        }
        // Each entry lists the prefix lengths for which nopt unambiguously
        // recommends a full name. Exact aliases and grouped flags take priority.
        let mut errors = BTreeMap::new();
        for (name, lengths) in expected.as_object().unwrap() {
            for len in lengths.as_array().unwrap() {
                let short = &name[..len.as_u64().unwrap() as usize];
                let message = format!(
                    "EUNKNOWNCONFIG: Invalid abbreviated flag \"--{short}\". Did you mean \"--{name}\"?"
                );
                assert!(errors.insert(short, message).is_none());
            }
        }
        for prefix in prefixes {
            let mut arg = format!("--{prefix}");
            let error = modpkg_config::normalize_cli_flag(&mut arg).err();
            assert_eq!(error, errors.remove(prefix.as_str()), "{prefix}");
        }
        assert!(errors.is_empty());
    }

    #[test]
    fn config_read_flags_follow_nopt() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/config-switches.json"))
                .unwrap();
        for key in Config::definition_names() {
            let kinds = [
                modpkg_cli::npx::npm_boolean(key),
                modpkg_cli::npx::npm_string(key),
                modpkg_cli::npx::nullable_string(key),
                modpkg_cli::npx::npm_number(key),
                modpkg_cli::npx::npm_choices(key).is_some(),
                modpkg_cli::npx::npm_array(key),
                modpkg_config::typed_field::npm_path(key),
                modpkg_config::typed_field::special_option(key),
            ];
            assert_eq!(kinds.into_iter().filter(|v| *v).count(), 1, "{key}");
            assert_eq!(
                modpkg_config::typed_field::special_option(key),
                fixture["special"].get(key).is_some(),
                "{key}"
            );
        }
        let mut paths: Vec<_> = Config::definition_names()
            .filter(|key| modpkg_config::typed_field::npm_path(key))
            .collect();
        paths.sort_unstable();
        assert_eq!(serde_json::json!(paths), fixture["paths"]);
        for key in paths {
            let mut cli = BTreeMap::new();
            let args = ["./missing/../demo".to_owned(), "get".to_owned()];
            let mut iter = args.iter().peekable();
            assert!(read_flag(&format!("--{key}"), &mut iter, &mut cli).unwrap());
            assert_eq!(cli[key], "./missing/../demo");
            assert_eq!(iter.next().unwrap(), "get");
        }
        let mut arrays: Vec<_> = Config::definition_names()
            .filter(|key| modpkg_cli::npx::npm_array(key))
            .collect();
        arrays.sort_unstable();
        assert_eq!(serde_json::json!(arrays), fixture["arrays"]);
        for key in arrays {
            let mut cli = BTreeMap::new();
            let args = ["optional".to_owned(), "get".to_owned()];
            let mut iter = args.iter().peekable();
            for flag in [format!("--{key}=dev"), format!("--{key}")] {
                assert!(read_flag(&flag, &mut iter, &mut cli).unwrap());
            }
            assert_eq!(cli[key], "dev\n\noptional");
            assert_eq!(iter.next().unwrap(), "get");
        }
        let choices: BTreeMap<_, _> = Config::definition_names()
            .filter_map(|key| modpkg_cli::npx::npm_choices(key).map(|values| (key, values)))
            .collect();
        assert_eq!(serde_json::json!(choices), fixture["choices"]);
        for (key, values) in choices {
            for &value in values {
                let mut cli = BTreeMap::new();
                let args = [value.to_owned(), "get".to_owned()];
                let mut iter = args.iter().peekable();
                assert!(read_flag(&format!("--{key}"), &mut iter, &mut cli).unwrap());
                assert_eq!(cli[key], value, "{key}");
                assert_eq!(iter.next().unwrap(), "get");
            }
        }
        let mut nullable: Vec<_> = Config::definition_names()
            .filter(|key| modpkg_cli::npx::nullable_string(key))
            .collect();
        nullable.sort_unstable();
        assert_eq!(serde_json::json!(nullable), fixture["nullableStrings"]);
        for key in nullable {
            for (value, expected) in [("demo", "demo"), ("null", "null"), ("false", "null")] {
                let mut cli = BTreeMap::new();
                let args = [value.to_owned(), "get".to_owned()];
                let mut iter = args.iter().peekable();
                let accepted = read_flag(&format!("--{key}"), &mut iter, &mut cli).unwrap();
                if is_private(key, "") {
                    assert!(!accepted && cli.is_empty(), "{key}");
                    assert_eq!(iter.next().unwrap(), value);
                } else {
                    assert!(accepted, "{key}");
                    assert_eq!(cli[key], expected, "{key}");
                    assert_eq!(iter.next().unwrap(), "get");
                }
            }
        }
        let mut numbers: Vec<_> = Config::definition_names()
            .filter(|key| modpkg_cli::npx::npm_number(key))
            .collect();
        numbers.sort_unstable();
        assert_eq!(serde_json::json!(numbers), fixture["numbers"]);
        for key in numbers {
            for (value, expected) in [("0x11", "17"), ("1e2", "100"), ("-2", "-2")] {
                let mut cli = BTreeMap::new();
                let args = [value.to_owned(), "get".to_owned()];
                let mut iter = args.iter().peekable();
                assert!(read_flag(&format!("--{key}"), &mut iter, &mut cli).unwrap());
                assert_eq!(cli[key], expected, "{key}");
                assert_eq!(iter.next().unwrap(), "get");
            }
        }
        let mut strings: Vec<_> = Config::definition_names()
            .filter(|key| modpkg_cli::npx::npm_string(key))
            .collect();
        strings.sort_unstable();
        assert_eq!(serde_json::json!(strings), fixture["strings"]);
        for key in strings {
            let mut cli = BTreeMap::new();
            let args = ["--version".to_owned()];
            let mut iter = args.iter().peekable();
            assert!(read_flag(&format!("--{key}"), &mut iter, &mut cli).unwrap());
            assert_eq!(cli[key], "");
            assert_eq!(iter.next().unwrap(), "--version");
        }
        let names = fixture["booleans"].as_array().unwrap();
        let mut actual: Vec<_> = Config::definition_names()
            .filter(|key| modpkg_cli::npx::npm_boolean(key))
            .collect();
        actual.sort_unstable();
        assert_eq!(serde_json::json!(actual), fixture["booleans"]);
        for name in names {
            let key = name.as_str().unwrap();
            for prefix in ["", "no-", "No-", "no-no-", "NO-no-NO-"] {
                let flag = format!("--{prefix}{key}");
                let positive = matches!(prefix, "" | "no-no-");
                for (arg, operand, expected) in [
                    (flag.clone(), None, positive),
                    (flag.clone(), Some("true"), positive),
                    (flag.clone(), Some("false"), !positive),
                    (format!("{flag}=true"), None, positive),
                    (format!("{flag}=false"), None, !positive),
                ] {
                    let mut cli = BTreeMap::new();
                    let mut args: Vec<_> = operand.into_iter().map(String::from).collect();
                    args.push("-g".into());
                    let mut it = args.iter().peekable();
                    assert!(read_flag(&arg, &mut it, &mut cli).unwrap(), "{arg}");
                    assert_eq!(cli[key], expected.to_string(), "{arg}");
                    assert_eq!(it.next().unwrap(), "-g");
                }
            }
        }
        for (alias, expansion) in fixture["shorthands"].as_object().unwrap() {
            let options = modpkg_cli::npx::npm_shorthand(alias);
            assert_eq!(serde_json::json!(options), *expansion, "{alias}");
            let key = options[0].trim_start_matches('-');
            let mut cli = BTreeMap::new();
            let operands = ["sample".to_owned()];
            let mut iter = operands.iter().peekable();
            let dash = if alias.len() == 1 { "-" } else { "--" };
            let arg = format!("{dash}{alias}");
            assert!(read_flag(&arg, &mut iter, &mut cli).unwrap(), "{arg}");
            let value = match options {
                [_, level] => *level,
                _ if key.starts_with("no-") => "false",
                _ if modpkg_cli::npx::npm_boolean(key) => "true",
                _ => "sample",
            };
            assert_eq!(cli[key.trim_start_matches("no-")], value, "{alias}");
        }
    }
}

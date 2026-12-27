//! Port of npm/cli lib/commands/config.js.
use modpkg_config::{Config, Source, valid_option};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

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
    let mut cli = BTreeMap::new();
    let mut fields = Vec::new();
    let mut iter = args.iter();
    while let Some(a) = iter.next() {
        let Some(flag) = a.strip_prefix("--") else {
            fields.push(a.clone());
            continue;
        };
        let (key, value) = flag
            .split_once('=')
            .map_or((flag, None), |(k, v)| (k, Some(v)));
        let value = match key {
            "json" | "dry-run" | "package-lock-only" | "ignore-scripts" | "no-browser"
            | "browser" | "long" | "offline" | "prefer-offline" | "global" | "parseable"
            | "color" | "unicode" | "prefer-online" => value.unwrap_or("true"),
            "no-color" | "no-unicode" => {
                cli.insert(key[3..].to_owned(), "false".into());
                continue;
            }
            "cache"
            | "registry"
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
            | "userconfig"
            | "globalconfig"
            | "location"
            | "searchopts"
            | "searchlimit"
            | "which"
            | "searchexclude"
            | "fetch-timeout"
            | "fetch-retries"
            | "before"
            | "min-release-age"
            | "min-release-age-exclude"
            | "omit" => value
                .or_else(|| iter.next().map(String::as_str))
                .filter(|s| !s.is_empty())
                .ok_or("EUSAGE: missing option value")?,
            _ => return Err("EUSAGE: unsupported option".into()),
        };
        cli.insert(key.to_owned(), value.to_owned());
    }
    Ok((
        Config::load_with_cli(Path::new("."), &cli).map_err(|e| e.to_string())?,
        fields,
    ))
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
fn list(cfg: &Config, json: bool) -> Result<(), String> {
    let mut public = serde_json::Map::new();
    let mut groups = BTreeMap::new();
    for (source, layer) in cfg.display_layers() {
        if !json && source == Source::Default && cfg.get("long") != Some("true") {
            continue;
        }
        for (key, value) in layer {
            if !valid_option(&key) || cfg.interpolated(&key) {
                continue;
            }
            let effective = cfg.source(&key).unwrap_or(Source::Default);
            let private = private_value(&key, &value);
            if json {
                if effective == source && !private {
                    public.insert(key, value);
                }
            } else {
                let display = if private {
                    "(protected)".to_owned()
                } else {
                    value.to_string()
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
        println!(
            "{}",
            serde_json::to_string_pretty(&public).map_err(|e| e.to_string())?
        );
    } else {
        for (source, lines) in groups {
            println!(
                "; \"{}\" config from {}\n\n{}\n",
                source_name(source),
                source_description(cfg, source),
                lines.join("\n")
            );
        }
        if cfg.get("long") != Some("true") {
            println!("; Run `mod config ls -l` to show all defaults.");
        }
    }
    Ok(())
}
fn get_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(get_text).collect::<Vec<_>>().join(","),
        value => value.to_string(),
    }
}
fn update(cfg: &Config, args: &[String], delete: bool) -> Result<(), String> {
    let source = if cfg.get("global") == Some("true") {
        Source::Global
    } else {
        match cfg.get("location").unwrap_or("user") {
            "global" => Source::Global,
            "user" => Source::User,
            "project" => Source::Project,
            _ => return Err("EUSAGE: invalid config location".into()),
        }
    };
    let mut changes = BTreeMap::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (key, value) = if delete {
            (arg.as_str(), "")
        } else if let Some((key, value)) = arg.split_once('=') {
            (key, value)
        } else {
            (arg.as_str(), iter.next().map_or("", String::as_str))
        };
        let key = key.trim();
        let value = value.trim();
        if !delete && !valid_option(key) {
            return Err("not a valid npm option".into());
        }
        if !value.is_empty() && !key.starts_with("//") && is_private(key, value) {
            return Err("protected options require registry-scoped credentials".into());
        }
        changes.insert(key.to_owned(), value.to_owned());
    }
    cfg.save(source, &changes).map_err(|e| e.to_string())
}
pub fn config(args: &[String], json: bool) -> Result<(), String> {
    let mut args = args
        .iter()
        .map(|a| match a.as_str() {
            "-g" => "--global".into(),
            "-l" => "--long".into(),
            _ => a.clone(),
        })
        .collect::<Vec<_>>();
    if json {
        args.push("--json".into());
    }
    let (cfg, fields) = parse_options(&args)?;
    if cfg
        .get("location")
        .is_some_and(|v| !matches!(v, "user" | "global" | "project"))
    {
        return Err("EUSAGE: invalid config location".into());
    }
    let usage = "EUSAGE: Usage: mod config get | set | delete | list";
    let [command, keys @ ..] = fields.as_slice() else {
        return Err(usage.into());
    };
    match command.as_str() {
        "get" | "list" | "ls" if keys.is_empty() => return list(&cfg, json),
        "set" if !keys.is_empty() => return update(&cfg, keys, false),
        "delete" | "del" | "rm" if !keys.is_empty() => return update(&cfg, keys, true),
        "get" => {}
        _ => return Err(usage.into()),
    }
    let mut lines = Vec::new();
    let layers = cfg.display_layers();
    for key in keys {
        let found = layers.values().rev().find_map(|layer| layer.get(key));
        if key.chars().any(char::is_control)
            || protected(&cfg, key)
            || found.is_some_and(|v| private_value(key, v))
        {
            return Err(
                "The requested option is protected, and cannot be retrieved in this way".into(),
            );
        }
        let value = match found {
            Some(Value::Null) if key == "cache-max" && cfg.source(key).is_none() => {
                "Infinity".into()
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
    println!("{}", lines.join("\n"));
    Ok(())
}

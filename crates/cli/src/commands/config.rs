//! Port of npm/cli lib/commands/config.js.
use modpkg_config::{Config, Source, valid_option};
use serde_json::{Value, json};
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
            "dry-run" | "no-browser" | "browser" | "long" | "offline" | "prefer-offline"
            | "global" | "parseable" | "prefer-online" => value.unwrap_or("true"),
            "cache"
            | "registry"
            | "scope"
            | "auth-type"
            | "audit-registry"
            | "audit-level"
            | "tag"
            | "userconfig"
            | "globalconfig"
            | "location"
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
fn list(cfg: &Config, json: bool) -> Result<(), String> {
    let mut public = serde_json::Map::new();
    let mut groups = BTreeMap::new();
    for key in cfg.keys() {
        if !valid_option(key) || cfg.interpolated(key) {
            continue;
        }
        let source = cfg.source(key).unwrap();
        if !json && source == Source::Default && cfg.get("long") != Some("true") {
            continue;
        }
        let display = if protected(cfg, key) {
            if json {
                continue;
            }
            "(protected)".to_owned()
        } else {
            let value = match cfg.get_all(key) {
                [v] if v == "true" || v == "false" => Value::Bool(v == "true"),
                [v] if v == "null" => Value::Null,
                [v] if matches!(
                    key,
                    "fetch-retries"
                        | "fetch-timeout"
                        | "searchlimit"
                        | "which"
                        | "maxsockets"
                        | "min-release-age"
                ) =>
                {
                    v.parse::<u64>().map_or_else(|_| json!(v), |n| json!(n))
                }
                [v] => json!(v),
                values => json!(values),
            };
            let display = value.to_string();
            public.insert(key.into(), value);
            display
        };
        groups
            .entry(source)
            .or_insert_with(Vec::new)
            .push(format!("{key} = {display}"));
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&public).map_err(|e| e.to_string())?
        );
    } else {
        for (source, lines) in groups {
            println!(
                "; \"{}\" config\n\n{}\n",
                format!("{source:?}").to_lowercase(),
                lines.join("\n")
            );
        }
    }
    Ok(())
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
    let args = args
        .iter()
        .map(|a| match a.as_str() {
            "-g" => "--global".into(),
            "-l" => "--long".into(),
            _ => a.clone(),
        })
        .collect::<Vec<_>>();
    let (cfg, fields) = parse_options(&args)?;
    let usage = "EUSAGE: mod config get | set | delete | list";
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
    for key in keys {
        if key.chars().any(char::is_control) || protected(&cfg, key) {
            return Err(
                "The requested option is protected, and cannot be retrieved in this way".into(),
            );
        }
        let values = cfg.get_all(key);
        let value = if values.is_empty() {
            "undefined".into()
        } else {
            values.join(",")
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

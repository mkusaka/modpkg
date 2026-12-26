//! Read-only portion of npm/cli lib/commands/config.js.
use modpkg_config::Config;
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
    value.contains("PRIVATE KEY")
        || value.contains("npm_")
        || value.contains("Bearer ")
        || value.contains("Basic ")
        || value.split_whitespace().any(|s| {
            let Ok(url) = url::Url::parse(s) else {
                return s.contains("://") && s.contains('@');
            };
            !url.username().is_empty() || url.password().is_some() || url.query().is_some()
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
            "offline" | "prefer-offline" | "global" | "parseable" | "prefer-online" => {
                value.unwrap_or("true")
            }
            "cache"
            | "registry"
            | "audit-registry"
            | "audit-level"
            | "tag"
            | "userconfig"
            | "globalconfig"
            | "location"
            | "searchlimit"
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
pub fn config(args: &[String], _json: bool) -> Result<(), String> {
    let (cfg, fields) = parse_options(args)?;
    let [command, keys @ ..] = fields.as_slice() else {
        return Err("EUSAGE: mod config get <key>...".into());
    };
    if command != "get" || keys.is_empty() {
        return Err("EUSAGE: mod config get <key>...".into());
    }
    let mut lines = Vec::new();
    for key in keys {
        let values = cfg.get_all(key);
        let value = if values.is_empty() {
            "undefined".into()
        } else {
            values.join(",")
        };
        if is_private(key, &value) || values.iter().any(|v| is_private(key, v)) {
            return Err(
                "The requested option is protected, and cannot be retrieved in this way".into(),
            );
        }
        lines.push(if keys.len() > 1 {
            format!("{key}={value}")
        } else {
            value
        })
    }
    println!("{}", lines.join("\n"));
    Ok(())
}

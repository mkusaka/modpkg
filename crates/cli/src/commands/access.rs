//! Read-only access commands from lib/commands/access.js and libnpmaccess.
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use url::Url;

pub(super) fn entity(raw: &str) -> Result<(&str, Option<&str>), String> {
    let raw = raw.strip_prefix('@').unwrap_or(raw);
    let (scope, team) = raw
        .split_once(':')
        .map_or((raw, None), |(scope, team)| (scope, Some(team)));
    for field in [Some(scope), team].into_iter().flatten() {
        if field.is_empty()
            || matches!(field, "." | "..")
            || !field
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'~'))
        {
            return Err("EUSAGE: invalid user, organization or team name".into());
        }
    }
    Ok((scope, team))
}

pub(super) fn endpoint(cfg: &Config, path: &str) -> Result<Url, String> {
    let url = super::ping::endpoint(cfg.get("registry").ok_or("Invalid registry URL")?, path)?;
    modpkg_npm_registry_fetch::validate_remote_url(url.as_str()).map_err(|e| e.to_string())?;
    Ok(url)
}
pub(super) fn read(cfg: &Config, url: &Url) -> Result<Value, String> {
    let bytes =
        modpkg_npm_registry_fetch::get_with_config(url.as_str(), cfg).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid registry response".into())
}

fn get_packages(cfg: &Config, owner: &str) -> Result<Value, String> {
    let (scope, team) = entity(owner)?;
    let path = match team {
        Some(team) => format!("-/team/{scope}/{team}/package"),
        None => format!("-/org/{scope}/package"),
    };
    match read(cfg, &endpoint(cfg, &path)?) {
        Err(e) if e.starts_with("E404:") => {
            read(cfg, &endpoint(cfg, &format!("-/user/{scope}/package"))?)
        }
        result => result,
    }
}

fn package_info(cfg: &Config, arg: Option<&str>, status: bool) -> Result<Value, String> {
    let pkg = if let Some(name) = arg {
        name.to_string()
    } else {
        PackageJson::load(&super::prefix::local_prefix()?)?.content["name"]
            .as_str()
            .ok_or("no package name given")?
            .to_owned()
    };
    let spec = npa(&pkg, Path::new(".")).map_err(|e| e.to_string())?;
    if !matches!(spec.kind, Kind::Range | Kind::Version | Kind::Tag) {
        return Err("must use package name only".into());
    }
    let name = spec.name.as_deref().ok_or("missing package name")?;
    let escaped = spec.escaped_name.as_deref().ok_or("invalid package name")?;
    let operation = if status {
        "visibility"
    } else {
        "collaborators"
    };
    let url = super::ping::endpoint(
        cfg.registry_for(name),
        &format!("-/package/{escaped}/{operation}"),
    )?;
    modpkg_npm_registry_fetch::validate_remote_url(url.as_str()).map_err(|e| e.to_string())?;
    let value = read(cfg, &url)?;
    if status {
        let public = value["public"]
            .as_bool()
            .ok_or("Invalid visibility response")?;
        Ok(json!({(name):if public{"public"}else{"private"}}))
    } else {
        Ok(value)
    }
}

pub fn access(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    let usage = "EUSAGE: mod access list packages | list collaborators | get status";
    let [command, sub, args @ ..] = fields.as_slice() else {
        return Err(usage.into());
    };
    let first = args.first().map(String::as_str);
    let data = match (command.as_str(), sub.as_str()) {
        ("ls" | "list", "packages") if args.len() <= 2 => {
            let owner = match first {
                Some(value) => value.to_owned(),
                None => super::whoami::identity(&cfg)?,
            };
            get_packages(&cfg, &owner)?
        }
        ("ls" | "list", "collaborators") if args.len() <= 2 => package_info(&cfg, first, false)?,
        ("get", "status") if args.len() <= 1 => package_info(&cfg, first, true)?,
        _ => return Err(usage.into()),
    };
    let mut outputs = BTreeMap::new();
    for (item, val) in data.as_object().ok_or("invalid package access response")? {
        let permission = match val.as_str().ok_or("invalid package permission")? {
            "read" => "read-only",
            "write" => "read-write",
            v => v,
        };
        outputs.insert(item, permission);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&outputs).unwrap());
    } else {
        for (item, val) in outputs {
            if args.get(1).is_none_or(|limit| item == limit) {
                println!("{}: {}", item.escape_default(), val.escape_default());
            }
        }
    }
    Ok(())
}

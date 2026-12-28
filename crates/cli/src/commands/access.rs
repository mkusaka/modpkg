//! Access commands from lib/commands/access.js and libnpmaccess.
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use url::Url;

pub(super) fn membership_options(args: &[String]) -> Result<(Config, Vec<String>, bool), String> {
    let mut flags = args.to_owned();
    flags.retain(|a| {
        !matches!(
            a.as_str(),
            "-s" | "--silent" | "--silent=true" | "--loglevel=silent"
        )
    });
    let (cfg, fields) = super::config::parse_options(&flags)?;
    let silent = flags.len() != args.len() || cfg.get("loglevel") == Some("silent");
    if cfg
        .get("dry-run")
        .is_some_and(|s| !matches!(s, "true" | "false"))
    {
        return Err("EUSAGE: invalid dry-run setting".into());
    }
    Ok((cfg, fields, silent))
}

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
    decode(modpkg_npm_registry_fetch::get_with_config(
        url.as_str(),
        cfg,
    ))
}

fn decode(response: std::io::Result<Vec<u8>>) -> Result<Value, String> {
    let bytes = response.map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid registry response".into())
}

pub(super) fn get_packages(cfg: &Config, owner: &str) -> Result<Value, String> {
    list_packages(cfg, Some(owner), modpkg_npm_registry_fetch::get_with_config)
}

fn list_packages(
    cfg: &Config,
    owner: Option<&str>,
    mut fetch: impl FnMut(&str, &Config) -> std::io::Result<Vec<u8>>,
) -> Result<Value, String> {
    let owner = match owner {
        Some(name) => name.to_owned(),
        None => super::whoami::identity_with(cfg, &mut fetch)?,
    };
    let (scope, team) = entity(&owner)?;
    let path = match team {
        Some(team) => format!("-/team/{scope}/{team}/package"),
        None => format!("-/org/{scope}/package"),
    };
    let mut request = |path: &str| decode(fetch(endpoint(cfg, path)?.as_str(), cfg));
    match request(&path) {
        Err(e) if e.starts_with("E404:") => request(&format!("-/user/{scope}/package")),
        result => result,
    }
}

fn package(arg: Option<&str>) -> Result<modpkg_npm_package_arg::PackageSpec, String> {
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
    Ok(spec)
}
fn package_info(cfg: &Config, arg: Option<&str>, status: bool) -> Result<Value, String> {
    let spec = package(arg)?;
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
    if cfg
        .get("dry-run")
        .is_some_and(|s| !matches!(s, "true" | "false"))
    {
        return Err("EUSAGE: invalid dry-run setting".into());
    }
    let usage = |prefix| super::help::usage_error("access", prefix);
    // Unlike the top-level ls command, access only accepts list.
    if fields.first().is_some_and(|cmd| cmd == "ls") {
        return Err(usage("ls is not a valid access command"));
    }
    let [command, sub, args @ ..] = fields.as_slice() else {
        return Err(usage(""));
    };
    let first = args.first().map(String::as_str);
    let data = match (command.as_str(), sub.as_str()) {
        ("list", "packages") if args.len() <= 2 => {
            list_packages(&cfg, first, modpkg_npm_registry_fetch::get_with_config)?
        }
        ("list", "collaborators") if args.len() <= 2 => package_info(&cfg, first, false)?,
        ("get", "status") if args.len() <= 1 => package_info(&cfg, first, true)?,
        ("grant", "read-write" | "read-only") if first.is_none_or(str::is_empty) => {
            return Err(usage("`<scope:team>` argument is required"));
        }
        ("grant", value) if !matches!(value, "read-write" | "read-only") => {
            return Err(usage("grant must be either `read-only` or `read-write`"));
        }
        ("grant", "read-write" | "read-only") if matches!(args.len(), 1 | 2) => {
            return permissions(
                &cfg,
                &args[0],
                args.get(1).map(String::as_str),
                Some(sub),
                json,
            );
        }
        ("revoke", _) if args.len() <= 1 => return permissions(&cfg, sub, first, None, json),
        ("set", setting) if args.len() <= 1 => {
            let (body, visibility) = match setting {
                "status=public" => (json!({"access":"public"}), true),
                "status=private" => (json!({"access":"restricted"}), true),
                "mfa=none" | "2fa=none" => (json!({"publish_requires_tfa":false}), false),
                "mfa=publish" | "2fa=publish" => (
                    json!({"publish_requires_tfa":true,"automation_token_overrides_tfa":false}),
                    false,
                ),
                "mfa=automation" | "2fa=automation" => (
                    json!({"publish_requires_tfa":true,"automation_token_overrides_tfa":true}),
                    false,
                ),
                _ => return Err(usage("")),
            };
            let spec = package(first)?;
            let name = spec.name.as_deref().ok_or("missing package name")?;
            if visibility && spec.scope.is_none() {
                return Err(usage("This command is only available for scoped packages."));
            }
            let escaped = spec.escaped_name.as_deref().ok_or("invalid package name")?;
            let url = super::ping::endpoint(
                cfg.registry_for(name),
                &format!("-/package/{escaped}/access"),
            )?;
            if cfg.get("dry-run") == Some("true") {
                return preview(name, "set", &body, json);
            }
            super::deprecate::check_registry(&cfg, &url)?;
            modpkg_npm_registry_fetch::post_json(url.as_str(), &cfg, body.to_string().as_bytes())
                .map_err(|e| e.to_string())?;
            if !visibility {
                return Ok(());
            }
            package_info(&cfg, Some(name), true)
                .map_err(|e| format!("Access updated. Could not refresh status: {e}"))?
        }
        _ => return Err(usage("")),
    };
    output(&data, args.get(1).map(String::as_str), json, |line| {
        println!("{line}")
    })
}

fn output(
    data: &Value,
    filter: Option<&str>,
    json: bool,
    mut emit: impl FnMut(String),
) -> Result<(), String> {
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
        emit(serde_json::to_string_pretty(&outputs).unwrap());
    } else {
        for (item, val) in outputs {
            if filter.is_none_or(|limit| item == limit) {
                emit(format!(
                    "{}: {}",
                    item.escape_default(),
                    val.escape_default()
                ));
            }
        }
    }
    Ok(())
}

fn preview(name: &str, action: &str, details: &Value, json: bool) -> Result<(), String> {
    if json {
        println!(
            "{}",
            json!({"dryRun":true,"package":name,"action":action,"details":details})
        );
    } else {
        println!("Dry run: {action} {name} {details}");
    }
    Ok(())
}

fn permissions(
    cfg: &Config,
    raw: &str,
    arg: Option<&str>,
    permission: Option<&str>,
    json: bool,
) -> Result<(), String> {
    let (org, team) = entity(raw)?;
    let team = team.ok_or("EUSAGE: team must be in format scope:team")?;
    let spec = package(arg)?;
    let name = spec.name.as_deref().ok_or("missing package name")?;
    let url = super::ping::endpoint(
        cfg.registry_for(name),
        &format!("-/team/{org}/{team}/package"),
    )?;
    let mut body = json!({"package":name});
    if let Some(role) = permission {
        body["permissions"] = role.into();
    }
    if cfg.get("dry-run") == Some("true") {
        body["team"] = format!("{org}:{team}").into();
        return preview(
            name,
            if permission.is_some() {
                "grant"
            } else {
                "revoke"
            },
            &body,
            json,
        );
    }
    super::deprecate::check_registry(cfg, &url)?;
    let submit = if permission.is_some() {
        modpkg_npm_registry_fetch::put_json
    } else {
        modpkg_npm_registry_fetch::delete_json
    };
    submit(url.as_str(), cfg, body.to_string().as_bytes()).map_err(|e| e.to_string())?;
    Ok(())
}

// npm/cli test/lib/commands/access.js. Supply both HTTPS responses locally
// so that identity resolution uses the normal scoped-token checks without
// transmitting a token or weakening authentication for loopback HTTP.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_infer_user() {
        let root = tempfile::tempdir().unwrap();
        let cfg = Config::load_from(
            root.path(),
            &Default::default(),
            &[
                ("registry".into(), "https://registry.invalid/".into()),
                ("//registry.invalid/:_authToken".into(), "test-only".into()),
                (
                    "userconfig".into(),
                    root.path().join("user.npmrc").display().to_string(),
                ),
            ]
            .into(),
            None,
        )
        .unwrap();
        let mut requests = Vec::new();
        let packages = list_packages(&cfg, None, |url, config| {
            assert!(!modpkg_npm_registry_fetch::public_metadata(url, config).unwrap());
            requests.push(url.to_owned());
            let response = match url {
                "https://registry.invalid/-/whoami" => json!({"username":"npm"}),
                "https://registry.invalid/-/org/npm/package" => json!({
                    "@npmcli/test-package": "read",
                    "@npmcli/other-package": "write"
                }),
                _ => panic!("unexpected access request"),
            };
            Ok(response.to_string().into_bytes())
        })
        .unwrap();
        assert_eq!(
            requests,
            [
                "https://registry.invalid/-/whoami",
                "https://registry.invalid/-/org/npm/package"
            ]
        );
        let mut lines = Vec::new();
        output(&packages, None, false, |line| lines.push(line)).unwrap();
        assert_eq!(
            lines,
            [
                "@npmcli/other-package: read-write",
                "@npmcli/test-package: read-only"
            ]
        );
    }
}

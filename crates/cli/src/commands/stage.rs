//! Staged package subcommands from npm/cli lib/commands/stage.
use modpkg_npm_registry_fetch::get_with_config;
use serde_json::{Value, json};
use std::{io::Write, path::Path};

fn print_item(item: &Value) {
    let mut rest = item.clone();
    let Some(fields) = rest.as_object_mut() else {
        return;
    };
    let kind = fields.shift_remove("actorType");
    for (key, label) in [
        ("id", "id"),
        ("packageName", "package name"),
        ("version", "version"),
        ("status", "status"),
        ("tag", "tag"),
        ("createdAt", "date staged"),
        ("actor", "staged by"),
        ("shasum", "shasum"),
    ] {
        if let Some(v) = fields.shift_remove(key).filter(|v| !v.is_null()) {
            let mut val = v
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string());
            if key == "actor"
                && let Some(t) = kind.as_ref().and_then(Value::as_str)
            {
                val.push_str(&format!(" ({t})"));
            }
            println!("{label}: {}", val.replace(char::is_control, ""));
        }
    }
    for (k, v) in fields {
        if !v.is_null() {
            println!(
                "{}: {}",
                k.replace(char::is_control, ""),
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
                    .replace(char::is_control, "")
            )
        }
    }
}

pub(super) fn validate_uuid(id: &str) -> Result<(), String> {
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err("stage-id must be a valid UUID".into());
    }
    Ok(())
}

pub fn stage(args: &[String], json: bool) -> Result<(), String> {
    if let Some((command, tail)) = args.split_first()
        && command == "publish"
    {
        return super::publish::execute(tail, json, true);
    }
    let (cfg, args) = super::config::parse_options(args)?;
    if matches!(
        args.first().map(String::as_str),
        Some("approve" | "reject" | "view" | "download")
    ) {
        if args.len() == 1 {
            return Err(format!(
                "EUSAGE: Missing required <stage-id>\n\nUsage:\nnpm stage {} <stage-id>",
                args[0]
            ));
        }
        crate::base_cmd::flags::positionals(&args[1..], Some(1), &mut cfg.diagnostics())?;
    }
    let registry = cfg.get("registry").ok_or("Invalid registry")?;
    let get = |u: &url::Url| get_with_config(u.as_str(), &cfg).map_err(|e| e.to_string());
    let read = |u: &url::Url| -> Result<Value, String> {
        serde_json::from_slice(&get(u)?).map_err(|_| "EJSONPARSE: invalid staging response".into())
    };
    match args.first().map(String::as_str) {
        Some(action @ ("approve" | "reject")) if args.len() == 2 => {
            let id = &args[1];
            validate_uuid(id)?;
            let route = if action == "approve" {
                format!("-/stage/{id}/approve")
            } else {
                format!("-/stage/{id}")
            };
            let url = super::ping::endpoint(registry, &route)?;
            if cfg.get("dry-run") == Some("true") {
                println!("Would {action} staged package {id}.");
                return Ok(());
            }
            checked_write(&cfg, &url)?;
            if action == "approve" {
                modpkg_npm_registry_fetch::post_json(url.as_str(), &cfg, &[])
                    .map_err(|e| e.to_string())?;
                println!("Staged package {id} approved and published successfully.");
            } else {
                if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
                    eprintln!(
                        "mod warn Rejecting will permanently delete this staged publish record and tarball from the registry."
                    );
                }
                modpkg_npm_registry_fetch::delete(url.as_str(), &cfg).map_err(|e| e.to_string())?;
                println!("Staged package {id} has been rejected.");
            }
        }
        Some("list") if args.len() <= 2 => {
            let filter = if let Some(name) = args.get(1) {
                let spec =
                    modpkg_npm_package_arg::npa(name, Path::new(".")).map_err(|e| e.to_string())?;
                if spec.raw_spec != "*" {
                    return Err(
                        "EUSAGE: Version specifiers are not supported for listing staged packages"
                            .into(),
                    );
                }
                Some(spec.name.ok_or("EUSAGE: package name required")?)
            } else {
                None
            };
            let mut items = vec![];
            for page in 0..1000 {
                let mut url = super::ping::endpoint(registry, "-/stage")?;
                url.query_pairs_mut()
                    .append_pair("page", &page.to_string())
                    .append_pair("perPage", "100");
                if let Some(filter) = &filter {
                    url.query_pairs_mut().append_pair("package", filter);
                }
                let response = read(&url)?;
                let part = response["items"]
                    .as_array()
                    .ok_or("Invalid staged package list")?;
                let total = response["total"]
                    .as_u64()
                    .ok_or("Invalid staged package total")?;
                items.extend_from_slice(part);
                if items.len() as u64 >= total || part.len() < 100 {
                    break;
                }
                if page == 999 {
                    return Err("Stage list page limit exceeded".into());
                }
            }
            if json {
                println!("{:#}", Value::Array(items))
            } else if items.is_empty() {
                if let Some(name) = filter {
                    println!("No staged versions of package name \"{name}\".")
                } else {
                    println!("No staged packages found.")
                }
            } else {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        println!()
                    }
                    print_item(item)
                }
            }
        }
        Some(cmd @ ("view" | "download")) if args.len() == 2 => {
            let id = &args[1];
            validate_uuid(id)?;
            if cmd == "view" {
                let item = read(&super::ping::endpoint(registry, &format!("-/stage/{id}"))?)?;
                if json {
                    println!("{item:#}")
                } else {
                    print_item(&item)
                }
            } else {
                let data = get(&super::ping::endpoint(
                    registry,
                    &format!("-/stage/{id}/tarball"),
                )?)?;
                let contents = modpkg_libnpmpack::inspect(&data)
                    .map_err(|e| format!("ETAR: Could not read package.json from tarball: {e}"))?;
                let name = contents["name"].as_str().ok_or("Missing package name")?;
                let filename = format!(
                    "{}-{id}.tgz",
                    contents["filename"]
                        .as_str()
                        .ok_or("Missing filename")?
                        .trim_end_matches(".tgz")
                );
                let mut temp = tempfile::NamedTempFile::new_in(".").map_err(|e| e.to_string())?;
                temp.write_all(&data).map_err(|e| e.to_string())?;
                temp.persist_noclobber(&filename)
                    .map_err(|e| e.to_string())?;
                if json {
                    println!("{:#}", json!({(name):contents}))
                } else {
                    println!("{filename}")
                }
            }
        }
        _ => {
            return Err(
                "EUSAGE: mod stage list [package] | view <stage-id> | download <stage-id>".into(),
            );
        }
    }
    Ok(())
}

pub(super) fn checked_write(cfg: &modpkg_config::Config, url: &url::Url) -> Result<(), String> {
    if cfg.source("registry") != Some(modpkg_config::Source::Cli) {
        return Err("EREGISTRY: supply --registry for registry changes".into());
    }
    modpkg_npm_registry_fetch::validate_remote_url(url.as_str())
        .map_err(|_| "Invalid registry URL")?;
    if cfg.offline() {
        return Err("ENOTCACHED: offline registry changes are unavailable".into());
    }
    let public = modpkg_npm_registry_fetch::public_metadata(url.as_str(), cfg)
        .map_err(|_| "ENEEDAUTH: invalid registry credentials")?;
    if public && !matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")) {
        return Err("ENEEDAUTH: scoped credentials required for registry changes".into());
    }
    Ok(())
}

//! npm/cli lib/commands/trust and trust-cmd.js.
mod policy;
use serde_json::{Value, json};
use std::path::Path;

fn body_to_options(item: &Value) -> Value {
    let mut values = json!({});
    for key in ["type", "id"] {
        if !item[key].is_null() {
            values[key] = item[key].clone()
        }
    }
    let claims = &item["claims"];
    let fields: &[(&str, &str)] = match item["type"].as_str() {
        Some("github") => &[
            ("file", "/workflow_ref/file"),
            ("repository", "/repository"),
            ("environment", "/environment"),
        ],
        Some("gitlab") => &[
            ("file", "/ci_config_ref_uri/file"),
            ("project", "/project_path"),
            ("environment", "/environment"),
        ],
        Some("circleci") => &[
            ("orgId", "/oidc.circleci.com~1org-id"),
            ("projectId", "/oidc.circleci.com~1project-id"),
            (
                "pipelineDefinitionId",
                "/oidc.circleci.com~1pipeline-definition-id",
            ),
            ("vcsOrigin", "/oidc.circleci.com~1vcs-origin"),
            ("contextIds", "/oidc.circleci.com~1context-ids"),
        ],
        _ => &[],
    };
    for &(key, pointer) in fields {
        if let Some(v) = claims.pointer(pointer).filter(|v| !v.is_null()) {
            values[key] = v.clone()
        }
    }
    if let Some(perms) = item["permissions"].as_array() {
        values["permissions"] = json!(perms)
    }
    values
}

pub fn trust(args: &[String], json: bool) -> Result<(), String> {
    let (flags, rest) = policy::Flags::parse(args)?;
    let (cfg, args) = super::config::parse_options(&rest)?;
    let action = args
        .first()
        .map(String::as_str)
        .filter(|s| matches!(*s, "list" | "github" | "gitlab" | "circleci" | "revoke"))
        .ok_or("EUSAGE: mod trust <list|github|gitlab|circleci|revoke>")?;
    if args.len() > 2 {
        return Err("EUSAGE: expected at most one package".into());
    };
    let manifest = modpkg_package_json::PackageJson::load(&super::prefix::local_prefix()?)
        .ok()
        .map(|p| p.content)
        .unwrap_or_default();
    let pkg = args
        .get(1)
        .map(String::as_str)
        .or_else(|| manifest["name"].as_str())
        .ok_or(
            "Package name must be specified either as an argument or in the package.json file",
        )?;
    let spec =
        modpkg_npm_package_arg::npa(pkg, Path::new(".")).map_err(|_| "Invalid package name")?;
    let escaped = spec
        .escaped_name
        .filter(|_| spec.raw_spec == "*")
        .ok_or("Invalid package name")?;
    let mut url = super::ping::endpoint(
        cfg.get("registry").ok_or("Invalid registry")?,
        &format!("-/package/{escaped}/trust"),
    )?;
    let dry = cfg.get("dry-run") == Some("true");
    let data = match action {
        "list" => {
            if !flags.is_empty() {
                return Err("EUSAGE: mod trust list [package]".into());
            }
            modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
                .map_err(|e| e.to_string())?
        }
        "revoke" => {
            let id = flags.revocation()?;
            if dry {
                println!(
                    "Attempting to revoke trusted configuration for package {pkg} with id {id}"
                );
                return Ok(());
            }
            url.path_segments_mut()
                .map_err(|_| "Invalid registry endpoint")?
                .push(id);
            super::stage::checked_write(&cfg, &url)?;
            modpkg_npm_registry_fetch::delete(url.as_str(), &cfg).map_err(|e| e.to_string())?;
            if !json {
                println!("Revoked trusted configuration for package {pkg} with id {id}")
            }
            return Ok(());
        }
        _ => {
            let policy = flags.build(action, pkg, &manifest)?;
            if dry {
                let mut output = body_to_options(&policy);
                output.as_object_mut().unwrap().shift_remove("type");
                output["package"] = pkg.into();
                println!("{output:#}");
                return Ok(());
            }
            if !flags.yes {
                return Err("EUSAGE: use --yes to establish trust, or --dry-run to preview".into());
            }
            super::stage::checked_write(&cfg, &url)?;
            let payload =
                serde_json::to_vec(&[policy]).map_err(|_| "Invalid trust configuration")?;
            modpkg_npm_registry_fetch::post_json(url.as_str(), &cfg, &payload)
                .map_err(|e| e.to_string())?
        }
    };
    let items =
        match serde_json::from_slice(&data).map_err(|_| "EJSONPARSE: invalid trust response")? {
            Value::Null => vec![],
            Value::Array(a) => a,
            v @ Value::Object(_) => vec![v],
            _ => return Err("Invalid trust response".into()),
        };
    if items.is_empty() && !json {
        println!("No trust configurations found for package ({pkg})")
    }
    for item in items {
        let body = body_to_options(&item);
        if json {
            println!("{body:#}");
            continue;
        }
        println!();
        for (key, v) in body.as_object().unwrap() {
            let value = if let Some(list) = v.as_array() {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(|p| match p {
                        "createPackage" => "publish",
                        "createStagedPackage" => "stage publish",
                        _ => p,
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                v.as_str()
                    .map(String::from)
                    .unwrap_or_else(|| v.to_string())
            };
            if !value.is_empty() {
                println!("{key}: {}", value.replace(char::is_control, ""))
            }
        }
    }
    Ok(())
}

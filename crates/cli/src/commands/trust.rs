//! npm/cli lib/commands/trust and trust-cmd.js.
mod display;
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

const USAGE: &str = "Usage: mod trust <list|github|gitlab|circleci|revoke>";

fn usage(action: &str) -> Result<&'static str, String> {
    match action {
        "list" => Ok("[package] [--json]"),
        "github" => Ok(
            "[package] --file <workflow> [--repository <owner/repo>] [--environment <name>] [--allow-publish] [--allow-stage-publish] [--yes]",
        ),
        "gitlab" => Ok(
            "[package] --file <pipeline> [--project <group/project>] [--environment <name>] [--allow-publish] [--allow-stage-publish] [--yes]",
        ),
        "circleci" => Ok(
            "[package] --org-id <uuid> --project-id <uuid> --pipeline-definition-id <uuid> --vcs-origin <origin> [--context-id <uuid>...] [--allow-publish] [--allow-stage-publish] [--yes]",
        ),
        "revoke" => Ok("[package] --id <trust-id>"),
        _ => {
            let valid = |c: u8| c.is_ascii_alphanumeric() || c == b'-';
            let name = if action.bytes().all(valid) {
                action
            } else {
                "(invalid)"
            };
            Err(format!("EUSAGE: Unknown subcommand: {name}\n\n{USAGE}"))
        }
    }
}

// npm encodes the entire relationship ID with encodeURIComponent. URL
// path segments alone leave reserved characters such as ':' and '@' intact.
fn encode_id(id: &str) -> String {
    use std::fmt::Write;

    let mut encoded = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

pub fn trust(args: &[String], json: bool) -> Result<(), String> {
    let (flags, mut rest) = policy::Flags::parse(args)?;
    let mut help = None;
    rest.retain(|arg| {
        match arg.as_str() {
            "--usage" | "--usage=true" | "--help" | "--help=true" | "-h" | "-H" | "-?" => {
                help = Some(true)
            }
            "--no-usage" | "--usage=false" => help = Some(false),
            _ => return true,
        }
        false
    });
    let (cfg, args) = super::config::parse_options(&rest)?;
    let help = help.unwrap_or_else(|| cfg.get("usage") == Some("true"));
    let action = args.first().map(String::as_str).unwrap_or_default();
    if action.is_empty() {
        if help {
            return super::help::command_usage("trust");
        }
        return Err(format!("EUSAGE: {USAGE}"));
    };
    let options = usage(action)?;
    if help {
        super::help::subcommand_usage("trust", action)?;
        println!("\nUsage: mod trust {action} {options}");
        return Ok(());
    }
    crate::base_cmd::flags::positionals(&args[1..], Some(1), &mut cfg.diagnostics())?;
    let manifest = modpkg_package_json::PackageJson::load(&super::prefix::local_prefix()?)
        .ok()
        .map(|p| p.content)
        .unwrap_or_default();
    let pkg = args
        .get(1)
        .map(String::as_str)
        .or_else(|| manifest["name"].as_str())
        .filter(|name| !name.is_empty())
        .ok_or(match action {
            "circleci" => {
                "Package name must be specified either as an argument or in package.json file"
            }
            _ => "Package name must be specified either as an argument or in the package.json file",
        })?;
    let spec =
        modpkg_npm_package_arg::npa(pkg, Path::new(".")).map_err(|_| "Invalid package name")?;
    let escaped = spec
        .escaped_name
        .filter(|_| spec.raw_spec == "*")
        .ok_or("Invalid package name")?;
    let url = super::ping::endpoint(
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
            let url = super::ping::endpoint(url.as_str(), &encode_id(id))?;
            super::stage::checked_write(&cfg, &url)?;
            modpkg_npm_registry_fetch::delete(url.as_str(), &cfg).map_err(|e| e.to_string())?;
            if !json {
                println!("Revoked trusted configuration for package {pkg} with id {id}")
            }
            return Ok(());
        }
        _ => {
            let policy = flags.build(action, pkg, &manifest)?;
            let default_registry = cfg
                .get("registry")
                .is_some_and(|url| url.trim_end_matches('/') == "https://registry.npmjs.org");
            if !default_registry {
                eprintln!(
                    "mod warn trust Registry {} may not support trusted publishing",
                    url.origin().ascii_serialization()
                )
            }
            if dry || !json {
                display::preview(
                    &policy,
                    pkg,
                    args.len() == 1,
                    &flags,
                    default_registry,
                    json,
                )
            }
            if dry {
                return Ok(());
            }
            display::confirm(flags.yes)?;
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
        println!("\n{}", display::render(&body, &[], &Value::Null));
    }
    Ok(())
}

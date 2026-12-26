//! npm/cli lib/commands/unpublish.js. Registry changes require explicit CLI selection.
use modpkg_npm_package_arg::{Kind, npa, resolve};
use modpkg_package_json::PackageJson;
use serde_json::Value;

pub fn unpublish(args: &[String]) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    let mut force = false;
    let mut silent = false;
    let mut rest = vec![];
    for a in selection.args {
        match a.as_str() {
            "--force" | "-f" => force = true,
            "--silent" | "-s" => silent = true,
            _ => rest.push(a),
        }
    }
    let (cfg, args) = super::config::parse_options(&rest)?;
    let dry = match cfg.get("dry-run") {
        Some("true") => true,
        None | Some("false") => false,
        _ => return Err("EUSAGE: invalid dry-run setting".into()),
    };
    if !dry
        && rest
            .iter()
            .any(|a| matches!(a.as_str(), "--dry-run" | "--dry-run=true"))
    {
        return Err("EUSAGE: conflicting dry-run options".into());
    }
    if !dry
        && (cfg.source("registry") != Some(modpkg_config::Source::Cli)
            || selection.workspace_prefix.is_some())
    {
        return Err("ENOTSUP: use --dry-run or specify --registry for a single package".into());
    }
    if args.len() > 1 {
        return Err("EUSAGE: mod unpublish [package-spec] (--dry-run | --registry url)".into());
    }
    for (_, path) in selection.targets {
        let manifest = if path
            .join("package.json")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            PackageJson::load(&path)?.content
        } else {
            Value::Null
        };
        let spec = if let Some(raw) = args.first() {
            npa(raw, &path)
        } else {
            let name = manifest["name"]
                .as_str()
                .ok_or("EUSAGE: missing package name")?;
            resolve(
                Some(name),
                manifest["version"].as_str().unwrap_or("*"),
                &path,
            )
        }
        .map_err(|e| e.to_string())?;
        let name = spec.name.as_deref().ok_or("EUSAGE: missing package name")?;
        if spec.kind != Kind::Version && spec.raw_spec != "*" {
            return Err("EUSAGE: Can only unpublish a single version, or the entire project. Tags and ranges are not supported.".into());
        }
        if spec.raw_spec == "*" && !force {
            return Err(
                "EUSAGE: Refusing to delete entire project. Run with --force to do this.".into(),
            );
        }
        let registry = if manifest["name"] == name
            && cfg.source("registry") != Some(modpkg_config::Source::Cli)
        {
            manifest["publishConfig"]["registry"]
                .as_str()
                .unwrap_or_else(|| cfg.registry_for(name))
        } else {
            cfg.registry_for(name)
        };
        let registry = if dry {
            registry
        } else {
            let raw = cfg.get("registry").ok_or("Missing registry")?;
            if manifest["name"] == name
                && let Some(other) = manifest["publishConfig"].get("registry")
                && other.as_str().map(|s| s.trim_end_matches('/'))
                    != Some(raw.trim_end_matches('/'))
            {
                return Err(
                    "EREGISTRY: publishConfig registry does not match explicit registry".into(),
                );
            }
            raw
        };
        let count = modpkg_libnpmpublish::unpublish(&spec, registry, &cfg, force, dry)?;
        if !silent {
            if count == 1 || spec.kind != Kind::Version {
                println!("- {name}")
            } else {
                println!("- {name}@{}", spec.raw_spec)
            }
        }
    }
    Ok(())
}

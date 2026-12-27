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
    silent |= cfg.get("loglevel") == Some("silent");
    if args.len() > 1 {
        return Err("EUSAGE: mod unpublish [package-spec] (--dry-run | --registry url)".into());
    }
    let workspace = selection
        .workspace_prefix
        .as_ref()
        .map(|p| p.canonicalize())
        .transpose()
        .map_err(|e| e.to_string())?;
    let mut plans = Vec::new();
    for (member, path) in selection.targets {
        if path.join("package.json").is_symlink() {
            return Err("Refusing symlinked package.json".into());
        }
        if let Some(prefix) = &workspace
            && !path
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(prefix)
        {
            return Err("Refusing workspace outside project".into());
        }
        let manifest = if path
            .join("package.json")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            PackageJson::load(&path)
                .map_err(|e| {
                    if let Some(reason) = e.strip_prefix("EJSONPARSE:") {
                        format!("EJSONPARSE: Invalid package.json:{reason}")
                    } else {
                        e
                    }
                })?
                .content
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
        if !dry {
            if cfg.source("registry") != Some(modpkg_config::Source::Cli)
                || cfg.interpolated("registry")
            {
                return Err("ENOTSUP: use --dry-run or specify --registry".into());
            }
            if let Some(member) = member {
                if !force
                    || !args.is_empty()
                    || member != name
                    || manifest["name"] != name
                    || spec.kind != Kind::Version
                {
                    return Err("EUSAGE: workspace unpublish requires --force, exact member versions and no package argument".into());
                }
                if cfg.registry_for(name).trim_end_matches('/')
                    != cfg
                        .get("registry")
                        .unwrap_or_default()
                        .trim_end_matches('/')
                {
                    return Err(
                        "EREGISTRY: workspace scope does not match explicit registry".into(),
                    );
                }
            }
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
        plans.push((spec, registry.to_owned()));
    }
    let prepared = plans
        .iter()
        .map(|(spec, registry)| {
            let workspace_plan = (!dry && workspace.is_some())
                .then(|| {
                    modpkg_libnpmpublish::WorkspaceUnpublish::prepare(spec, registry, &cfg, force)
                })
                .transpose()?;
            Ok::<_, String>((spec, registry, workspace_plan))
        })
        .collect::<Result<Vec<_>, _>>()?;
    for (spec, registry, workspace_plan) in prepared {
        let name = spec.name.as_deref().ok_or("EUSAGE: missing package name")?;
        let count = if let Some(plan) = workspace_plan {
            plan.execute()?
        } else {
            modpkg_libnpmpublish::unpublish(spec, registry, &cfg, force, dry)?
        };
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

//! npm/cli lib/commands/unpublish.js, preview only. This code never sends a registry write.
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
    if cfg.get("dry-run") != Some("true") {
        return Err("ENOTSUP: unpublish requires --dry-run".into());
    }
    if args.len() > 1 {
        return Err("EUSAGE: mod unpublish [package-spec] --dry-run".into());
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
        let mut url = super::ping::endpoint(
            registry,
            spec.escaped_name.as_deref().ok_or("Invalid package name")?,
        )?;
        url.query_pairs_mut().append_pair("write", "true");
        let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
            .map_err(|e| e.to_string())?;
        let document: Value =
            serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid registry response")?;
        let versions = document["versions"].as_object();
        let count = versions.map_or(0, |m| m.len());
        if count == 0 && spec.kind == Kind::Version {
            return Err(format!(
                "EUSAGE: Refusing to delete {name}@{}: the registry returned no versions for {name}.",
                spec.raw_spec
            ));
        }
        if count == 1 && versions.is_some_and(|m| m.contains_key(&spec.raw_spec)) && !force {
            return Err("EUSAGE: Refusing to delete the last version of the package. It will block from republishing a new version for 24 hours. Run with --force to do this.".into());
        }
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

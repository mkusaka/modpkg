//! Prune extraneous packages from the local installation.
use crate::utils::resolve_allow_scripts::project;
use modpkg_package_json::PackageJson;
use std::path::Path;
pub fn prune(args: &[String], json: bool) -> Result<(), String> {
    let enabled = super::workspaces::enabled(args);
    let flags: Vec<_> = args
        .iter()
        .filter(|arg| {
            !matches!(
                arg.as_str(),
                "--no-workspaces"
                    | "--workspaces=false"
                    | "--workspaces"
                    | "--workspaces=true"
                    | "-ws"
            )
        })
        .cloned()
        .collect();
    let cfg = super::ci::config(&flags)?;
    let dry_run = cfg.get("dry-run") == Some("true");
    let pkg = PackageJson::load(Path::new("."))?;
    for field in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        if let Some(v) = pkg.content.get(field)
            && !v.is_object()
        {
            return Err(format!("EINVALIDPACKAGEDATA: {field}"));
        }
    }
    let removed = pruner(&cfg, Path::new("."))?
        .prune_with_workspaces(super::ci::options(&cfg, false), dry_run, enabled)
        .map_err(|e| e.to_string())?;
    if json {
        println!(
            "{}",
            serde_json::json!({"added":0,"removed":removed.len(),"changed":0})
        )
    } else if dry_run {
        for name in &removed {
            println!("remove {name}")
        }
    } else {
        println!("removed {} packages", removed.len())
    }
    Ok(())
}

fn pruner(cfg: &modpkg_config::Config, root: &Path) -> Result<modpkg_arborist::Arborist, String> {
    Ok(project(cfg, root)?
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"))
        .with_save(cfg.get("save") != Some("false") && cfg.get("package-lock") != Some("false")))
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn forwards_script_policy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let pkg = json!({"name":"host","version":"1.0.0","allowScripts":{"canvas":true}});
        std::fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let empty = Default::default();
        let cfg = modpkg_config::Config::load_from(root, &empty, &empty, None).unwrap();
        let arb = pruner(&cfg, root).unwrap();
        assert_eq!(arb.path, root);
        assert_eq!(arb.script_policy(), Some(&pkg["allowScripts"]));
    }
}

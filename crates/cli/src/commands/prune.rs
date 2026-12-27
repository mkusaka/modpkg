//! Prune extraneous packages from the local installation.
use modpkg_arborist::Arborist;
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
    let removed = Arborist::new(".")
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"))
        .with_save(cfg.get("save") != Some("false") && cfg.get("package-lock") != Some("false"))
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

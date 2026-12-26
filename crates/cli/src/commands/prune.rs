//! Prune extraneous packages from the local installation.
use modpkg_arborist::Arborist;
use modpkg_package_json::PackageJson;
use std::path::Path;
pub fn prune(args: &[String], json: bool) -> Result<(), String> {
    let dry_run = args.iter().any(|arg| arg == "--dry-run");
    let flags: Vec<_> = args.iter().filter(|s| *s != "--dry-run").cloned().collect();
    let cfg = super::ci::config(&flags)?;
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
        .prune(super::ci::options(&cfg, false), dry_run)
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

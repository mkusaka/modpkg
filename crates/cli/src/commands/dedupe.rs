//! Ancestor replacement path of npm/cli dedupe and find-dupes.
use super::{ci, install};
use modpkg_arborist::Arborist;
pub fn dedupe(args: &[String], json: bool, find: bool) -> Result<(), String> {
    let dry = find || args.iter().any(|a| a == "--dry-run");
    let lock_only = args.iter().any(|a| a == "--package-lock-only");
    let rest: Vec<_> = args
        .iter()
        .filter(|a| !matches!(a.as_str(), "--dry-run" | "--package-lock-only"))
        .cloned()
        .collect();
    let cfg = ci::config(&rest)?;
    let mut tree = Arborist::new(".")
        .load_virtual()
        .map_err(|e| e.to_string())?;
    let removed = tree.dedupe().map_err(|e| e.to_string())?;
    if !dry && removed > 0 {
        let lock = tree.lockfile().map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(&lock).map_err(|e| e.to_string())? + "\n";
        let tmp = install::stage("package-lock.json", &text)?;
        if !lock_only {
            ci::reify_quiet(&cfg, Some(tree), false, json, "dedupe")?;
        }
        tmp.persist("package-lock.json")
            .map_err(|e| e.to_string())?;
    }
    if json {
        println!(
            "{}",
            serde_json::json!({"added":0,"removed":removed,"changed":0})
        )
    } else if dry {
        println!("would remove {removed} packages")
    } else {
        println!("removed {removed} packages")
    }
    Ok(())
}

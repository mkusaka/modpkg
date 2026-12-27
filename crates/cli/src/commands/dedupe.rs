//! Ancestor replacement path of npm/cli dedupe and find-dupes.
use super::{ci, install};
use modpkg_arborist::{Arborist, Shrinkwrap};
use std::{fs, path::Path};
pub fn dedupe(args: &[String], json: bool, find: bool) -> Result<(), String> {
    if args.iter().any(|a| {
        matches!(
            a.as_str(),
            "-g" | "--global" | "--global=true" | "--location=global"
        )
    }) {
        return Err("EDEDUPEGLOBAL: dedupe does not work in global mode".into());
    }
    let dry = find || args.iter().any(|a| a == "--dry-run");
    let lock_only = args.iter().any(|a| a == "--package-lock-only");
    let rest: Vec<_> = args
        .iter()
        .filter(|a| !matches!(a.as_str(), "--dry-run" | "--package-lock-only"))
        .cloned()
        .collect();
    let cfg = ci::config(&rest)?;
    if cfg.get("global") == Some("true") {
        return Err("EDEDUPEGLOBAL: dedupe does not work in global mode".into());
    }
    let arb = Arborist::new(".");
    let path = Path::new("package-lock.json");
    if path.is_symlink() {
        return Err("Refusing to read a symlinked lockfile".into());
    }
    let has_lock = path.try_exists().map_err(|e| e.to_string())?;
    let mut tree = if has_lock {
        arb.load_virtual().map_err(|e| e.to_string())?
    } else {
        let actual = arb.load_actual().map_err(|e| e.to_string())?;
        for (_, node) in actual.inventory.iter() {
            if let Some(error) = node.errors.first() {
                return Err(error.to_string());
            }
            if node.edges_out.values().any(|edge| !actual.edge_valid(edge)) {
                return Err("ENOLOCK: unresolved dependencies require a package-lock.json".into());
            }
        }
        actual
    };
    let removed = tree.dedupe().map_err(|e| e.to_string())?;
    let (added, hoisted) = tree.hoist_duplicate_leaves().map_err(|e| e.to_string())?;
    let removed = removed + hoisted;
    if !dry && removed > 0 {
        if !has_lock && lock_only {
            return Err("ENOLOCK: dedupe requires a package-lock.json to reify changes".into());
        }
        let lock = tree.lockfile().map_err(|e| e.to_string())?;
        let reference = fs::read(if has_lock {
            path
        } else {
            Path::new("package.json")
        })
        .map_err(|e| e.to_string())?;
        let text = Shrinkwrap::render(&lock, &reference).map_err(|e| e.to_string())?;
        let tmp = install::stage("package-lock.json", &text)?;
        if !lock_only {
            ci::reify_quiet(&cfg, Some(tree), false, true, "dedupe")?;
        }
        tmp.persist("package-lock.json")
            .map_err(|e| e.to_string())?;
    }
    if json {
        println!(
            "{}",
            serde_json::json!({"added":added,"removed":removed,"changed":0})
        )
    } else if added > 0 {
        let unit = if added == 1 { "package" } else { "packages" };
        println!("added {added} {unit}, and removed {removed} packages");
    } else if dry {
        println!("would remove {removed} packages")
    } else {
        println!("removed {removed} packages")
    }
    Ok(())
}

//! npm patch ls. Counting matching packages does not apply patches.
use modpkg_arborist::{Arborist, patched_dependencies::match_selector};
use modpkg_package_json::PackageJson;
use std::collections::{HashMap, HashSet};
pub fn patch(args: &[String]) -> Result<(), String> {
    if args != ["ls"] {
        return Err("ENOTSUP: only mod patch ls is supported".into());
    }
    let root = super::prefix::local_prefix()?;
    let pkg = PackageJson::load(&root)?;
    let Some(map) = pkg.content["patchedDependencies"].as_object() else {
        return Ok(());
    };
    let tree = Arborist::new(&root)
        .load_actual()
        .map_err(|e| e.to_string())?;
    let mut counts = HashMap::new();
    let mut ambiguous = HashSet::new();
    for (loc, node) in tree.inventory.iter() {
        if loc.is_empty() || node.target.is_some() {
            continue;
        }
        let Some(v) = node.version.as_deref() else {
            continue;
        };
        match match_selector(map.keys().map(String::as_str), &node.name, v) {
            Ok(Some(k)) => *counts.entry(k).or_insert(0usize) += 1,
            Err(keys) => ambiguous.extend(keys),
            _ => {}
        }
    }
    for (key, value) in map {
        let path = value.as_str().ok_or("Invalid patch path")?;
        if key.chars().chain(path.chars()).any(char::is_control) {
            return Err("Invalid patch entry".into());
        }
        let n = counts.get(key.as_str()).copied().unwrap_or(0);
        let message = if ambiguous.contains(key.as_str()) {
            "error: ambiguous selectors".into()
        } else {
            format!("{n} node{}", if n == 1 { "" } else { "s" })
        };
        println!("{path}\t{key}\t({message})");
    }
    Ok(())
}

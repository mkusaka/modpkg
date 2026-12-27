//! Read-only metadata for npm ls. Never use display provenance for installation.
use modpkg_arborist::{Arborist, Edge, Node, Shrinkwrap, Tree};
use serde_json::Value;
use std::{fs, path::Path};

fn regular_json(path: &Path) -> Option<Value> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(super) fn virtual_tree(arb: &Arborist) -> Result<(Tree, bool), String> {
    let root = &arb.path;
    let mut lock = match Shrinkwrap::load(root) {
        Ok(lock) => lock,
        Err(err) if err.code == "EINVALIDLOCK" => {
            // Some npm 7 lockfiles have a v2 header and only the legacy
            // dependency table. Read that table without changing the input.
            let Some(mut data) = regular_json(&root.join("package-lock.json")) else {
                return Err(err.to_string());
            };
            if data["lockfileVersion"] != 2
                || !data["dependencies"].is_object()
                || data.get("packages").is_some()
            {
                return Err(err.to_string());
            }
            data["lockfileVersion"] = 1.into();
            Shrinkwrap::from_json(data).map_err(|e| e.to_string())?
        }
        Err(err) => return Err(err.to_string()),
    };
    let legacy = lock.version == 1;
    if legacy {
        for entry in lock.packages.values_mut() {
            if entry["version"]
                .as_str()
                .is_some_and(|v| v.starts_with("git+"))
            {
                let v = entry
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("version")
                    .unwrap();
                entry["resolved"] = v;
            }
        }
    }
    let tree = Arborist::load_from_shrinkwrap(lock, regular_json(&root.join("package.json")))
        .map_err(|e| e.to_string())?;
    Ok((tree, legacy))
}

// npm displays the last known URL on extraneous directories with no
// package.json. No other fields (including version) are inferred here.
pub(super) fn missing_urls(root: &Path) -> std::collections::BTreeMap<String, String> {
    let Some(data) = regular_json(&root.join("package-lock.json")) else {
        return Default::default();
    };
    let Some(packages) = data["packages"].as_object() else {
        return Default::default();
    };
    packages
        .iter()
        .filter_map(|(location, meta)| {
            let url = meta["resolved"].as_str()?;
            let name = location.rsplit("node_modules/").next()?;
            (meta["name"].as_str().unwrap_or(name) == name && url.starts_with("https://"))
                .then(|| (location.clone(), url.to_owned()))
        })
        .collect()
}

pub(super) fn hidden(root: &Path, tree: &Tree) -> Option<Shrinkwrap> {
    let modules = root.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    match Shrinkwrap::load_hidden(root, tree) {
        Ok(lock) => return Some(lock),
        Err(e) if e.code == "EINVALIDLOCK" => {}
        Err(_) => return None,
    }
    // Older hidden caches contain a packages table with no format header.
    // Only attach metadata after verifying the installed identities and freshness.
    let path = modules.join(".package-lock.json");
    let mut data = regular_json(&path)?;
    if data.get("lockfileVersion").is_some() || !data["packages"].is_object() {
        return None;
    }
    data["lockfileVersion"] = 3.into();
    let lock = Shrinkwrap::from_json(data).ok()?;
    let stamp = path.metadata().ok()?.modified().ok()?;
    if modules.metadata().ok()?.modified().ok()? > stamp {
        return None;
    }
    for (loc, node) in tree.inventory.iter().filter(|(loc, _)| !loc.is_empty()) {
        let entry = lock.packages.get(loc)?;
        if node.target.is_some()
            || !node.errors.is_empty()
            || entry["version"] != node.package["version"]
            || entry["name"].as_str().unwrap_or(&node.name) != node.package_name()
            || root.join(loc).symlink_metadata().ok()?.modified().ok()? > stamp
        {
            return None;
        }
        for field in ["resolved", "integrity"] {
            let actual = node.package[field]
                .as_str()
                .or_else(|| node.package[format!("_{field}")].as_str());
            if actual
                .zip(entry[field].as_str())
                .is_some_and(|(a, b)| a != b)
            {
                return None;
            }
        }
    }
    Some(lock)
}

pub(super) fn matches_git(edge: &Edge, node: &Node, url: &str) -> bool {
    // Older manifests only provide _resolved. Reuse Arborist's origin
    // and requested commit validation on a display-only copy.
    let mut annotated = node.clone();
    annotated.package["resolved"] = url.into();
    annotated.dep_valid(&edge.spec)
}

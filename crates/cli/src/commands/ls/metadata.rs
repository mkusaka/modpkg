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
    let mut lock = Shrinkwrap::load_for_inspection(root).map_err(|err| err.to_string())?;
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
    let tree = arb
        .load_inspection_tree(lock, regular_json(&root.join("package.json")))
        .map_err(|e| e.to_string())?;
    Ok((tree, legacy))
}

/// npm loadActual reads the root manifest, then loadVirtual constructs
/// installed children from a fresh hidden lock. Match that long JSON
/// projection without replacing the independently observed install graph.
pub(super) fn listing_manifest(
    node: &Node,
    cwd: &Path,
    lock_only: bool,
    display_lock: Option<(&Shrinkwrap, &modpkg_config::Config)>,
    manifest_integrity: Option<&Option<Value>>,
) -> Result<Value, String> {
    if !lock_only
        && !node.is_top()
        && node.target.is_none()
        && node.errors.is_empty()
        && node.package_name() == node.name
        && let Some((lock, config)) = display_lock.filter(|(lock, _)| lock.version == 3)
        && let Some(row) = lock.packages.get(&node.location)
        && row.is_object()
        && row["link"] != true
        && row["version"].as_str() == node.version.as_deref()
        && row["name"].as_str().unwrap_or(&node.name) == node.name
        && row["integrity"]
            .as_str()
            .is_some_and(|sri| modpkg_ssri::Integrity::parse(sri).is_ok())
        && row["resolved"].as_str().is_some_and(|raw| {
            modpkg_npm_registry_fetch::in_registry(config.registry_for(node.package_name()), raw)
        })
    {
        // Eligibility is only a parsed pin and the configured registry URI,
        // not authentication of archive bytes. Use the same normalization as
        // a virtual child. Never read a path named by this metadata, use it
        // to install, or modify the lock.
        let mut package = modpkg_package_json::PackageJson::create(cwd);
        package.content = row.clone();
        if package.content["name"].is_null() {
            package.content["name"] = node.name.clone().into();
        }
        package.sync_normalize()?;
        return Ok(package.content);
    }
    let mut manifest = node.inspection_manifest(cwd, lock_only)?;
    if let Some(original) = manifest_integrity {
        // Reify/validation may need the public-lock pin in the graph, but
        // npm's long JSON actual manifest does not enumerate an added pin.
        // Restore exactly the independently observed field, including null
        // and absence, only in this already-normalized display copy.
        if let Some(value) = original {
            manifest["integrity"] = value.clone();
        } else if let Some(fields) = manifest.as_object_mut() {
            fields.shift_remove("integrity");
        }
    }
    Ok(manifest)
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

pub(super) fn legacy_hidden(root: &Path, tree: &Tree) -> Option<Shrinkwrap> {
    let modules = root.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir() {
        return None;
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

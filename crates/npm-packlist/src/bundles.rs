//! PackWalker.gatherBundles from npm-packlist/lib/index.js.
use modpkg_arborist::{Arborist, EdgeType, Tree};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io,
    path::{Path, PathBuf},
};

fn bundle_names(pkg: &Value) -> HashSet<&str> {
    let field = pkg
        .get("bundleDependencies")
        .unwrap_or(&pkg["bundledDependencies"]);
    let selected = if field == true {
        &pkg["dependencies"]
    } else {
        field
    };
    match selected {
        Value::Object(deps) => deps.keys().map(String::as_str).collect(),
        Value::Array(deps) => deps.iter().filter_map(Value::as_str).collect(),
        _ => HashSet::new(),
    }
}

pub(super) fn gather(
    root: &Path,
    pkg: &Value,
    result: &mut Vec<String>,
) -> io::Result<HashMap<String, PathBuf>> {
    visit(root, pkg, |path, manifest, location, kind| {
        let paths = super::walk(path, manifest, None, kind, &mut Vec::new())?;
        result.extend(paths.into_iter().map(|p| format!("{location}/{p}")));
        Ok(())
    })
}

/// libnpmpack checks for invalid bundles before running any pack hooks.
/// The actual file walk still runs afterwards, against the updated manifest.
pub fn check_bundle_overrides(root: &Path, pkg: &Value) -> io::Result<()> {
    if pkg["overrides"].as_object().is_none_or(|o| o.is_empty()) {
        return Ok(());
    }
    visit(root, pkg, |_, _, _, _| Ok(())).map(|_| ())
}

fn visit(
    root: &Path,
    pkg: &Value,
    mut on_bundle: impl FnMut(&Path, &Value, &str, super::Kind) -> io::Result<()>,
) -> io::Result<HashMap<String, PathBuf>> {
    let requested = bundle_names(pkg);
    if requested.is_empty() {
        return Ok(HashMap::new());
    }
    let root = root.canonicalize()?;
    let mut links = HashMap::new();
    for name in &requested {
        // Only a direct dependency may select a sibling package. Never
        // traverse a symlink inside its payload or a redirected scope.
        if pkg["dependencies"].get(name).is_none()
            && pkg["optionalDependencies"].get(name).is_none()
        {
            continue;
        }
        let valid = |s: &str| !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\', ':']);
        let valid_name = if let Some(scope) = name.strip_prefix('@') {
            scope
                .split_once('/')
                .is_some_and(|(s, n)| valid(s) && valid(n))
        } else {
            valid(name)
        };
        if !valid_name {
            continue;
        }
        let loc = format!("node_modules/{name}");
        let path = root.join(&loc);
        if !path.is_symlink() {
            continue;
        }
        let real = path.canonicalize()?;
        if !real.starts_with(&root)
            && real.parent() == root.parent()
            && path
                .parent()
                .is_some_and(|p| p.canonicalize().is_ok_and(|dir| dir == p))
        {
            links.insert(loc, real);
        }
    }
    let tree = Arborist::new(&root)
        .load_for_pack(&links)
        .map_err(|e| io::Error::other(e.to_string()))?;
    if pkg["overrides"].as_object().is_some_and(|o| !o.is_empty()) {
        check_overrides(&tree)?;
    }
    let mut seen = HashSet::new();
    let mut pending = vec![""];
    while let Some(loc) = pending.pop() {
        if !seen.insert(loc) {
            continue;
        }
        let node = tree
            .inventory
            .get(loc)
            .ok_or_else(|| io::Error::other("Missing bundled node"))?;
        for edge in node.edges_out.values() {
            if !matches!(
                edge.kind,
                EdgeType::Prod | EdgeType::Optional | EdgeType::Workspace
            ) || loc.is_empty() && !requested.contains(edge.name.as_str())
            {
                continue;
            }
            let Some(target) = edge.to.as_deref().and_then(|t| tree.inventory.get(t)) else {
                continue;
            };
            let real = target.target.as_deref().unwrap_or(&target.location);
            if real.is_empty() || seen.contains(real) {
                continue;
            }
            let child = tree
                .inventory
                .get(real)
                .ok_or_else(|| io::Error::other("Missing bundled link target"))?;
            let path = root.join(real).canonicalize()?;
            if (!path.starts_with(&root) && links.get(real) != Some(&path))
                || !target.location.starts_with("node_modules/")
            {
                return Err(io::Error::other("Unsupported bundled dependency location"));
            }
            // npm packs a zero-byte manifest as a file with no dependency metadata.
            if child.errors.iter().any(|e| {
                e.code != "ENOENT"
                    && !(e.code == "EJSONPARSE"
                        && path
                            .join("package.json")
                            .symlink_metadata()
                            .is_ok_and(|m| m.is_file() && m.len() == 0))
            }) {
                return Err(io::Error::other("Invalid bundled package manifest"));
            }
            let kind = if target.target.is_some() || links.contains_key(real) {
                super::Kind::Link
            } else if child.errors.is_empty() {
                super::Kind::Installed
            } else {
                super::Kind::NoManifest
            };
            on_bundle(&path, &child.package, &target.location, kind)?;
            pending.push(real);
        }
    }
    Ok(links)
}

// libnpmpack uses Node.inBundle, !Node.inDepBundle and Node.overridden.
// A hoisted peer can share the root bundler even though gatherBundles
// only walks production edges. A dependency's own bundle is independent.
fn check_overrides(tree: &Tree) -> io::Result<()> {
    let mut offenders = BTreeSet::new();
    for (loc, node) in tree.inventory.iter() {
        if !loc.is_empty()
            && tree.overridden(node)
            && tree.bundler(loc).is_some_and(|p| p.location.is_empty())
        {
            offenders.insert(node.name.as_str());
        }
    }
    if !offenders.is_empty() {
        let (verb, subject) = if offenders.len() == 1 {
            ("affects a bundled package", "this package")
        } else {
            ("affect bundled packages", "these packages")
        };
        return Err(io::Error::other(format!(
            "EBUNDLEOVERRIDE: Cannot pack or publish: \"overrides\" {verb} ({}). Consumers do not apply your package's overrides, so the published bundle will produce invalid dependency edges. Remove {subject} from \"bundledDependencies\"/\"bundleDependencies\" or from \"overrides\" before publishing.",
            offenders.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    Ok(())
}

//! PackWalker.gatherBundles from npm-packlist/lib/index.js.
use modpkg_arborist::{Arborist, EdgeType};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashSet},
    io,
    path::Path,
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

pub(super) fn gather(root: &Path, pkg: &Value, result: &mut Vec<String>) -> io::Result<()> {
    let requested = bundle_names(pkg);
    if requested.is_empty() {
        return Ok(());
    }
    let root = root.canonicalize()?;
    let tree = Arborist::new(&root)
        .load_actual()
        .map_err(|e| io::Error::other(e.to_string()))?;
    let mut seen = HashSet::new();
    let mut offenders = BTreeSet::new();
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
            if !matches!(edge.kind, EdgeType::Prod | EdgeType::Optional)
                || loc.is_empty() && !requested.contains(edge.name.as_str())
            {
                continue;
            }
            let Some(target) = edge.to.as_deref().and_then(|t| tree.inventory.get(t)) else {
                continue;
            };
            if edge.override_key.is_some() && edge.spec != edge.raw_spec {
                offenders.insert(edge.name.as_str());
            }
            let real = target.target.as_deref().unwrap_or(&target.location);
            if real.is_empty() || seen.contains(real) {
                continue;
            }
            let child = tree
                .inventory
                .get(real)
                .ok_or_else(|| io::Error::other("Missing bundled link target"))?;
            if !child.errors.is_empty() {
                return Err(io::Error::other("Invalid bundled package manifest"));
            }
            let path = root.join(real).canonicalize()?;
            if !path.starts_with(&root) || !target.location.starts_with("node_modules/") {
                return Err(io::Error::other("Unsupported bundled dependency location"));
            }
            let paths = super::walk(&path, &child.package, None)?;
            result.extend(
                paths
                    .into_iter()
                    .map(|p| format!("{}/{p}", target.location)),
            );
            pending.push(real);
        }
    }
    if !offenders.is_empty() {
        return Err(io::Error::other(format!(
            "EBUNDLEOVERRIDE: overrides affect bundled packages ({})",
            offenders.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    Ok(())
}

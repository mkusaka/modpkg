//! Shape npm's JSON action arrays from the same diff branches that drive its
//! depth-first reify-output visitor. This changes reporting, never the tree.
use modpkg_arborist::{FilteredDiff, Tree};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

fn path(entry: &Value) -> Option<&Path> {
    entry
        .get("path")
        .or_else(|| entry.get("to")?.get("path"))?
        .as_str()
        .map(Path::new)
}

pub(crate) fn order(summary: &mut Value, cwd: &Path, actual: &Tree, ideal: &Tree) {
    let mut diff = FilteredDiff::default();
    for (key, paths) in [
        ("add", &mut diff.added),
        ("change", &mut diff.changed),
        ("remove", &mut diff.removed),
    ] {
        let Some(entries) = summary[key].as_array() else {
            return;
        };
        for entry in entries {
            let Some(relative) = path(entry).and_then(|p| p.strip_prefix(cwd).ok()) else {
                return;
            };
            let Some(text) = relative.to_str() else {
                return;
            };
            #[cfg(windows)]
            let text = text.replace('\\', "/");
            paths.push(text.to_owned());
        }
    }
    // With only direct children the ordinary inventory reversal already
    // follows npm's order. Avoid a second inventory walk on a no-op.
    if !diff
        .added
        .iter()
        .chain(&diff.changed)
        .chain(&diff.removed)
        .any(|loc| loc.contains("/node_modules/"))
    {
        return;
    }
    let nodes = diff.branches_in_install_order(actual, ideal);
    let mut rank: HashMap<PathBuf, usize> = HashMap::new();
    let mut stack = vec![0];
    while let Some(id) = stack.pop() {
        let node = &nodes[id];
        if node.action.is_some() {
            rank.insert(cwd.join(node.location), rank.len());
        }
        // treeverse.depth uses a stack: visit the parent, then the last child.
        stack.extend(node.children.iter().copied());
    }
    for name in ["add", "change", "remove"] {
        if let Some(entries) = summary[name].as_array_mut() {
            entries.sort_by_cached_key(|entry| {
                path(entry)
                    .and_then(|p| rank.get(p).copied())
                    .unwrap_or(usize::MAX)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_arborist::{Arborist, Shrinkwrap};
    use serde_json::json;

    #[test]
    fn parent_action_precedes_its_children_in_reverse_sibling_order() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"holder":"1"}},
            "node_modules/holder":{"version":"1.0.0","dependencies":{"a":"1","b":"1"}},
            "node_modules/holder/node_modules/a":{"version":"1.0.0"},
            "node_modules/holder/node_modules/b":{"version":"1.0.0"}
        }}))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let parent = "node_modules/holder";
        let a = "node_modules/holder/node_modules/a";
        let b = "node_modules/holder/node_modules/b";
        let entries: Vec<_> = [b, a, parent]
            .iter()
            .map(|p| json!({"path":root.join(p)}))
            .collect();
        let mut result = json!({"add":[],"remove":entries,"change":[]});
        order(&mut result, root, &tree, &tree);
        assert_eq!(
            result["remove"],
            json!([{"path":root.join(parent)},{"path":root.join(b)},{"path":root.join(a)}])
        );
    }
}

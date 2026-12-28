//! npm/cli workspaces/arborist/test/diff.js. The unchanged d and x
//! directories do not introduce levels in the diff hierarchy.
use modpkg_arborist::{Arborist, DiffAction, FilteredDiff, Shrinkwrap, Tree};
use serde_json::json;
use std::path::Path;

fn sample(new: bool) -> Tree {
    let mut packages = json!({"":{"name":"root"}});
    for (path, changed) in [
        ("b", true),
        ("b/c", true),
        ("b/d", false),
        ("b/d/e", true),
        ("b/f", false),
        ("x", false),
        ("x/y", true),
        ("x/y/z", false),
        ("p", false),
        ("p/q", false),
        ("i", false),
    ] {
        if (new && path.starts_with('p')) || (!new && path == "i") {
            continue;
        }
        let loc = format!("node_modules/{}", path.replace('/', "/node_modules/"));
        let version = if new && changed { "2.0.0" } else { "1.0.0" };
        packages[loc] = json!({"version":version});
    }
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn promote_unchanged_parents_and_collect_leaf_actions() {
    let old = sample(false);
    let new = sample(true);
    let diff = FilteredDiff::calculate(&old, &new, &[], Path::new(".")).unwrap();
    let nodes = diff.branches();
    let paths = |ids: &[usize]| ids.iter().map(|&i| nodes[i].location).collect::<Vec<_>>();
    let root = &nodes[0];
    assert_eq!(root.parent, None);
    assert_eq!(root.action, None);
    assert_eq!(
        paths(&root.children),
        [
            "node_modules/b",
            "node_modules/i",
            "node_modules/p",
            "node_modules/x/node_modules/y"
        ]
    );
    assert_eq!(paths(&root.leaves).len(), 5);
    let b = root.children[0];
    assert_eq!(nodes[b].parent, Some(0));
    assert_eq!(nodes[b].action, Some(DiffAction::Change));
    assert_eq!(nodes[b].leaves, nodes[b].children);
    assert_eq!(
        paths(&nodes[b].children),
        [
            "node_modules/b/node_modules/c",
            "node_modules/b/node_modules/d/node_modules/e"
        ]
    );
    assert_eq!(nodes[b].unchanged.len(), 2);
    assert_eq!(root.unchanged.len(), 4);
    assert_eq!(nodes[root.children[1]].action, Some(DiffAction::Add));
    let p = &nodes[root.children[2]];
    assert_eq!(p.action, Some(DiffAction::Remove));
    assert_eq!(p.removed, ["node_modules/p/node_modules/q"]);
    assert_eq!(
        root.removed,
        ["node_modules/p", "node_modules/p/node_modules/q"]
    );
}

#[test]
fn unchanged_root_is_its_own_leaf() {
    let graph = sample(true);
    let diff = FilteredDiff::calculate(&graph, &graph, &[], Path::new(".")).unwrap();
    let branches = diff.branches();
    assert_eq!(branches.len(), 1);
    assert_eq!(branches[0].leaves, [0]);
    assert_eq!(
        branches[0].unchanged.len(),
        graph.inventory.iter().len() - 1
    );
}

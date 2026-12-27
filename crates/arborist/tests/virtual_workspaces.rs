//! Translations of test/arborist/load-virtual.js#workspaces. The package
//! tables come from npm/cli workspaces/arborist/test/fixtures/workspaces-*-virtual
//! at the revision pinned in Cargo.toml. See LICENSE.md.
use modpkg_arborist::{Arborist, EdgeType, Flags, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn workspace(name: &str) -> Tree {
    let mut fixtures: Value =
        serde_json::from_str(include_str!("fixtures/virtual-workspaces.json")).unwrap();
    let packages = fixtures[name].take();
    let lock =
        Shrinkwrap::from_json(json!({"lockfileVersion":2,"requires":true,"packages":packages}))
            .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    // Every location except the root survives in the hidden table, including
    // links with project-relative resolved values and computed dev flags.
    let hidden = tree.hidden_lockfile().unwrap();
    assert_eq!(
        hidden["packages"].as_object().unwrap().len() + 1,
        tree.inventory.iter().len()
    );
    for (loc, meta) in packages.as_object().unwrap() {
        if loc.is_empty() {
            continue;
        }
        let stored = &hidden["packages"][loc];
        if meta["link"] == true {
            assert_eq!(stored, meta, "{name}: {loc}");
        } else {
            for key in [
                "version",
                "resolved",
                "integrity",
                "dev",
                "dependencies",
                "devDependencies",
            ] {
                assert_eq!(stored[key], meta[key], "{name}: {loc} {key}");
            }
        }
    }
    tree
}

fn resolved<'a>(tree: &'a Tree, from: &str, name: &str) -> &'a modpkg_arborist::Node {
    let edge = &tree.inventory.get(from).unwrap().edges_out[name];
    assert!(tree.edge_valid(edge), "{edge:?}");
    tree.inventory.get(edge.to.as_deref().unwrap()).unwrap()
}

#[test]
fn simple_workspace() {
    let tree = workspace("simple");
    assert_eq!(resolved(&tree, "", "a").target.as_deref(), Some("a"));
    assert_eq!(resolved(&tree, "a", "b").target.as_deref(), Some("b"));
}

#[test]
fn shared_dependencies() {
    let tree = workspace("shared-deps");
    let dep = resolved(&tree, "packages/a", "abbrev");
    assert_eq!(dep.location, "node_modules/abbrev");
    assert!(std::ptr::eq(dep, resolved(&tree, "packages/b", "abbrev")));
    assert_eq!(
        resolved(&tree, "packages/c", "uuid").version.as_deref(),
        Some("3.3.3")
    );
}

#[test]
fn conflicting_dependency_versions() {
    let tree = workspace("conflicting-versions");
    for (from, version) in [
        ("", "1.1.1"),
        ("packages/a", "1.0.4"),
        ("packages/b", "1.1.0"),
    ] {
        let node = resolved(&tree, from, "abbrev");
        assert_eq!(node.version.as_deref(), Some(version));
        assert_eq!(
            node.location
                .strip_prefix(from)
                .unwrap()
                .trim_start_matches('/'),
            "node_modules/abbrev"
        );
    }
}

#[test]
fn prefer_linking_nested_workspaces() {
    let tree = workspace("prefer-linking");
    assert_eq!(
        resolved(&tree, "packages/a", "abbrev").target.as_deref(),
        Some("packages/abbrev")
    );
}

#[test]
fn use_registry_when_workspace_version_does_not_satisfy() {
    let tree = workspace("version-unsatisfied");
    let nested = resolved(&tree, "packages/a", "abbrev");
    assert_eq!(nested.version.as_deref(), Some("1.1.1"));
    assert!(nested.target.is_none());
    assert_eq!(
        resolved(&tree, "", "abbrev").version.as_deref(),
        Some("2.0.0")
    );
}

#[test]
fn linked_top_level_workspace() {
    let tree = workspace("top-level-link");
    assert_eq!(
        tree.root().unwrap().edges_out["a"].kind,
        EdgeType::Workspace
    );
    assert_eq!(
        resolved(&tree, "", "a").target.as_deref(),
        Some("packages/a")
    );
}

#[test]
fn transitive_dependencies() {
    let tree = workspace("transitive-deps");
    let once = resolved(&tree, "packages/a", "once");
    let wrappy = resolved(&tree, &once.location, "wrappy");
    let flags = tree.calc_dep_flags(Flags::default());
    assert!(flags[once.location.as_str()].dev);
    assert!(flags[wrappy.location.as_str()].dev);
}

#[test]
fn ignore_nested_modules() {
    let tree = workspace("ignore-nm");
    assert_eq!(tree.root().unwrap().edges_out.len(), 1);
    assert_eq!(
        resolved(&tree, "", "a").target.as_deref(),
        Some("packages/a")
    );
}

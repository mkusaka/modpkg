//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js, workspaces.
//! Fixture manifests from workspaces/arborist/test/fixtures/workspaces-* at
//! the revision pinned in Cargo.toml. Registry responses are local constants.
use modpkg_arborist::{Arborist, Error, Tree};
use serde_json::{json, Value};
use std::fs;

fn build(name: &str) -> Result<Tree, Error> {
    let manifests: Value =
        serde_json::from_str(include_str!("fixtures/ideal-workspaces.json")).unwrap();
    let files = &manifests[name];
    let tmp = tempfile::tempdir().unwrap();
    for (path, manifest) in files.as_object().unwrap() {
        let path = tmp.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, manifest.to_string()).unwrap();
    }
    let root = files["package.json"].clone();
    let arb = Arborist::new(tmp.path());
    let tree = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
        Ok(match edge.name.as_str() {
            "abbrev" => json!({"name":"abbrev","version":edge.spec.trim_start_matches(['^','='])}),
            "uuid" => json!({"name":"uuid","version":"3.3.3"}),
            "once" => json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}}),
            "wrappy" => json!({"name":"wrappy","version":"1.0.2"}),
            _ => panic!("unexpected registry request for {edge:?}"),
        })
    })?;
    for (_, node) in tree.inventory.iter() {
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
    let replay = arb.build_ideal_tree_at(root, Some(&tree), &[], |edge| {
        panic!("unexpected replay request {edge:?}")
    })?;
    assert_eq!(tree.lockfile_v3().unwrap(), replay.lockfile_v3().unwrap());
    Ok(tree)
}

fn linked(tree: &Tree, name: &str, location: &str) {
    assert_eq!(
        tree.inventory
            .get(&format!("node_modules/{name}"))
            .unwrap()
            .target
            .as_deref(),
        Some(location)
    );
}

#[test]
fn simple() {
    let tree = build("simple").unwrap();
    linked(&tree, "a", "a");
    linked(&tree, "b", "b");
    assert_eq!(tree.inventory.iter().len(), 5);
}

#[test]
fn scoped() {
    let tree = build("scoped-pkg").unwrap();
    linked(&tree, "@ruyadorno/scoped-a", "packages/a");
    linked(&tree, "@ruyadorno/scoped-b", "packages/b");
    assert_eq!(tree.inventory.iter().len(), 5);
}

#[test]
fn duplicate() {
    assert_eq!(build("duplicate").unwrap_err().code, "EDUPLICATEWORKSPACE");
}

#[test]
fn shared() {
    let tree = build("shared-deps").unwrap();
    assert_eq!(tree.inventory.iter().len(), 9);
    for member in ["packages/a", "packages/b"] {
        assert_eq!(
            tree.inventory.get(member).unwrap().edges_out["abbrev"]
                .to
                .as_deref(),
            Some("node_modules/abbrev")
        );
    }
    assert!(tree.inventory.get("node_modules/uuid").is_some());
}

#[test]
fn conflicting() {
    let tree = build("conflicting-versions").unwrap();
    for (prefix, version) in [
        ("", "1.1.1"),
        ("packages/a/", "1.0.4"),
        ("packages/b/", "1.1.0"),
    ] {
        assert_eq!(
            tree.inventory
                .get(&format!("{prefix}node_modules/abbrev"))
                .unwrap()
                .version
                .as_deref(),
            Some(version)
        );
    }
}

#[test]
fn prefer_workspace() {
    let tree = build("prefer-linking").unwrap();
    linked(&tree, "abbrev", "packages/abbrev");
    assert_eq!(tree.inventory.iter().len(), 5);
}

#[test]
fn unsatisfied() {
    let tree = build("version-unsatisfied").unwrap();
    linked(&tree, "abbrev", "packages/abbrev");
    assert_eq!(
        tree.inventory
            .get("packages/a/node_modules/abbrev")
            .unwrap()
            .version
            .as_deref(),
        Some("1.1.1")
    );
}

#[test]
fn top_level() {
    let tree = build("top-level-link").unwrap();
    linked(&tree, "a", "packages/a");
    assert_eq!(tree.inventory.iter().len(), 3);
}

#[test]
fn transitive() {
    let tree = build("transitive-deps").unwrap();
    let flags = tree.calc_dep_flags(Default::default());
    for name in ["node_modules/once", "node_modules/wrappy"] {
        assert!(flags[name].dev);
    }
}

#[test]
fn ignore_nested_modules() {
    let tree = build("ignore-nm").unwrap();
    linked(&tree, "a", "packages/a");
    assert_eq!(tree.inventory.iter().len(), 3);
}

#[test]
fn file_specs() {
    let tree = build("with-files-spec").unwrap();
    for (name, location) in [
        ("a", "packages/a"),
        ("b", "packages/b"),
        ("c", "packages/c"),
        ("d", "d"),
    ] {
        linked(&tree, name, location);
    }
    assert_eq!(tree.inventory.iter().len(), 9);
}

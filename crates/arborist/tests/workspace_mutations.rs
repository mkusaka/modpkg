//! npm/cli build-ideal-tree.js: scoped edits, workspaces-not-root and
//! competing root/member constraints. All registry metadata is local.
use modpkg_arborist::{Arborist, Edge, Error, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn member(root: &Path, name: &str, deps: Value) -> Value {
    let pkg = json!({"name":name,"version":"1.2.3","dependencies":deps});
    let dir = root.join("packages").join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    pkg
}

fn registry(edge: &Edge) -> Result<Value, Error> {
    let versions: &[&str] = match edge.name.as_str() {
        "wrappy" => &["1.0.1", "1.0.0"],
        "abbrev" => &["1.1.1"],
        "mkdirp" => &["1.0.4", "0.5.5", "0.5.0"],
        "minimist" => &["1.2.0"],
        _ => panic!("unexpected dependency {}", edge.name),
    };
    let version = versions
        .iter()
        .find(|v| modpkg_node_semver::satisfies(v, &edge.spec))
        .unwrap();
    Ok(json!({"name":edge.name,"version":version}))
}

#[test]
fn add_remove_selected_members_leaves_root_and_siblings_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"workspaces":["packages/*"],"dependencies":{"wrappy":"1.0.0","abbrev":""}});
    let mut a = member(dir, "a", json!({}));
    let mut b = member(dir, "b", json!({"abbrev":""}));
    let mut c = member(dir, "c", json!({"abbrev":""}));
    a["dependencies"]["wrappy"] = json!("1.0.1");
    c["dependencies"]["wrappy"] = json!("1.0.1");
    let tree = Arborist::new(dir)
        .with_workspace_manifest("packages/a", a.clone())
        .unwrap()
        .with_workspace_manifest("packages/c", c)
        .unwrap()
        .build_ideal_tree_at(root.clone(), None, &["wrappy".into()], registry)
        .unwrap();
    let packages = &tree.lockfile_v3().unwrap()["packages"];
    assert_eq!(packages[""]["dependencies"]["wrappy"], "1.0.0");
    for loc in ["packages/a", "packages/c"] {
        assert_eq!(packages[loc]["dependencies"]["wrappy"], "1.0.1");
        assert_eq!(
            packages[format!("{loc}/node_modules/wrappy")]["version"],
            "1.0.1"
        );
    }
    assert!(packages["packages/b"]["dependencies"]
        .get("wrappy")
        .is_none());
    a["dependencies"] = json!({});
    b["dependencies"] = json!({});
    let tree = Arborist::new(dir)
        .with_workspace_manifest("packages/a", a)
        .unwrap()
        .with_workspace_manifest("packages/b", b)
        .unwrap()
        .with_removal("abbrev")
        .build_ideal_tree_at(root, None, &[], registry)
        .unwrap();
    for loc in ["", "packages/c"] {
        assert_eq!(
            tree.inventory.get(loc).unwrap().edges_out["abbrev"].spec,
            ""
        );
    }
    for loc in ["packages/a", "packages/b"] {
        assert!(!tree
            .inventory
            .get(loc)
            .unwrap()
            .edges_out
            .contains_key("abbrev"));
    }
}

fn mkdirp_edit(include_root: bool, edit: Option<(&str, &str)>, locked: bool) -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut root =
        json!({"workspaces":["packages/*"],"dependencies":{"mkdirp":"^1.0.4","minimist":"1"}});
    let a = member(dir, "a", json!({"mkdirp":"^0.5.0"}));
    let b = member(dir, "b", json!({}));
    let mut arb = Arborist::new(dir).with_workspace_root(include_root);
    let prior = locked.then(|| {
        arb.build_ideal_tree_at(root.clone(), None, &[], registry)
            .unwrap()
    });
    let mut names = Vec::new();
    if let Some((name, spec)) = edit {
        let mut pkg = if name == "a" { a } else { b };
        if spec.is_empty() {
            pkg["dependencies"] = json!({});
            arb = arb.with_removal("mkdirp");
        } else {
            pkg["dependencies"]["mkdirp"] = json!(spec);
            if include_root {
                root["dependencies"]["mkdirp"] = json!(spec);
            }
            names.push("mkdirp".into());
        }
        arb = arb
            .with_workspace_manifest(format!("packages/{name}"), pkg)
            .unwrap();
    }
    arb.build_ideal_tree_at(root, prior.as_ref(), &names, registry)
        .unwrap()
}

#[test]
fn workspace_versions_and_nested_placement() {
    for include_root in [false, true] {
        let tree = mkdirp_edit(include_root, None, false);
        let packages = &tree.lockfile_v3().unwrap()["packages"];
        assert_eq!(packages["node_modules/mkdirp"]["version"], "1.0.4");
        assert_eq!(
            packages["packages/a/node_modules/mkdirp"]["version"],
            "0.5.5"
        );
        assert!(packages.get("packages/b/node_modules/mkdirp").is_none());
        assert!(tree.root().unwrap().edges_out.contains_key("mkdirp"));
    }
}

#[test]
fn workspace_only_and_root_inclusive_add() {
    for include_root in [false, true] {
        let tree = mkdirp_edit(include_root, Some(("b", "0.5.0")), false);
        let packages = &tree.lockfile_v3().unwrap()["packages"];
        if include_root {
            assert_eq!(packages["node_modules/mkdirp"]["version"], "0.5.0");
            assert!(tree.root().unwrap().edges_out.contains_key("mkdirp"));
        } else {
            assert_eq!(packages["node_modules/mkdirp"]["version"], "1.0.4");
            assert_eq!(
                packages["packages/a/node_modules/mkdirp"]["version"],
                "0.5.5"
            );
            assert_eq!(
                packages["packages/b/node_modules/mkdirp"]["version"],
                "0.5.0"
            );
        }
    }
}

#[test]
fn remove_or_upgrade_dedupes_nested_workspace_package() {
    for (spec, locked) in [("", false), ("1", false), ("1", true)] {
        let tree = mkdirp_edit(false, Some(("a", spec)), locked);
        let packages = &tree.lockfile_v3().unwrap()["packages"];
        assert_eq!(packages["node_modules/mkdirp"]["version"], "1.0.4");
        assert!(packages.get("packages/a/node_modules/mkdirp").is_none());
        assert!(packages.get("packages/b/node_modules/mkdirp").is_none());
        if !spec.is_empty() {
            assert_eq!(
                tree.inventory.get("packages/a").unwrap().edges_out["mkdirp"].spec,
                "1"
            );
        }
    }
}

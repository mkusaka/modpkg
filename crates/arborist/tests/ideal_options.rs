//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js options.
use modpkg_arborist::{Arborist, Tree};
use serde_json::json;
use std::fs;

#[test]
fn registry_defaults() {
    let expected = "https://registry.npmjs.org/";
    assert_eq!(Arborist::new(".").registry(), expected);
    for opts in [json!({}), json!({"registry":""})] {
        let arb = Arborist::from_options(".", &opts).unwrap();
        assert_eq!(arb.registry(), expected);
    }
    for suffix in ["", "/", "///"] {
        let opts = json!({"registry":format!("https://example.test/npm{suffix}")});
        let arb = Arborist::from_options(".", &opts).unwrap();
        assert_eq!(arb.registry(), "https://example.test/npm/");
        assert_eq!(arb.replace_registry_host(), "registry.npmjs.org");
    }
    for registry in [
        "https://user:private@example.test/",
        "https://example.test/?private",
        "https://example.test/#private",
    ] {
        let opts = json!({"registry":registry});
        let err = Arborist::from_options(".", &opts).unwrap_err();
        assert_eq!(err.code, "EINVALIDREGISTRY");
        assert!(!err.message.contains("private"));
    }
}

#[test]
fn global_workspace_options() {
    let opts = json!({"global":true,"workspaces":["a","b","c"]});
    let err = Arborist::from_options(".", &opts).unwrap_err();
    assert_eq!(err.message, "Cannot operate on workspaces in global mode");
}

fn workspace_fixture(member: bool) -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "workspaces":["packages/*"],
        "dependencies":{"wrappy":"1.0.0","abbrev":""}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for name in ["a", "b", "c"] {
        let mut pkg = json!({"name":name,"version":"1.2.3"});
        if name != "a" {
            pkg["dependencies"] = json!({"abbrev":""});
        }
        let dir = root.join("packages").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let path = if member {
        root.join("packages/a")
    } else {
        root.to_owned()
    };
    Arborist::new(path)
        .build_ideal_tree_from_disk(&[], |edge| {
            let version = match edge.name.as_str() {
                "abbrev" => "1.1.1",
                "wrappy" => "1.0.0",
                name => panic!("unexpected fetch: {name}"),
            };
            Ok(json!({"name":edge.name,"version":version}))
        })
        .unwrap()
}

fn check_warning(tree: &Tree, name: &str, expected: &str) {
    let mut warnings = vec![];
    let selected = tree.workspace_dependency_set(&[name], false, |scope, message| {
        assert_eq!(scope, "workspaces");
        warnings.push(message.to_owned());
    });
    assert!(selected.is_empty());
    assert_eq!(warnings, [expected]);
}

#[test]
fn filter_with_no_workspaces() {
    check_warning(
        &workspace_fixture(true),
        "a",
        "filter set, but no workspaces present",
    );
}

#[test]
fn filter_with_unknown_workspace() {
    let tree = workspace_fixture(false);
    check_warning(
        &tree,
        "not-here",
        "not-here in filter set, but not in workspaces",
    );
    let selected = tree.workspace_dependency_set(&["b"], false, |_, msg| panic!("{msg}"));
    assert!(selected.contains("packages/b"));
    assert!(selected.contains("node_modules/abbrev"));
}

//! npm/cli workspaces/arborist/test/query-selector-all.js:1069.
use modpkg_arborist::Arborist;
use serde_json::json;
use std::{fs, path::Path};

fn link(target: &Path, path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, path).unwrap();
}

#[test]
fn direct_links_hide_store_backing_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let modules = root.join("node_modules");
    let manifest = json!({
        "name":"linked-test","version":"1.0.0","dependencies":{"nopt":"^7.0.0","ini":"^4.0.0"}
    });
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    for (name, version) in [("nopt", "7.2.1"), ("ini", "4.1.3"), ("abbrev", "2.0.0")] {
        let target = modules.join(format!(".store/{name}-hash/node_modules/{name}"));
        fs::create_dir_all(&target).unwrap();
        let mut pkg = json!({"name":name,"version":version});
        if name == "nopt" {
            pkg["dependencies"] = json!({"abbrev":"^2.0.0"});
        }
        fs::write(target.join("package.json"), pkg.to_string()).unwrap();
        let path = if name == "abbrev" {
            modules.join(".store/nopt-hash/node_modules/abbrev")
        } else {
            modules.join(name)
        };
        link(&target, &path);
    }
    let tree = Arborist::new(root).load_actual().unwrap();
    let slot = "node_modules/.store/nopt-hash";
    assert!(tree.inventory.get(slot).is_none());
    let parents = tree.query_selector_all("#nopt-hash", "").unwrap();
    assert_eq!(parents.len(), 1);
    assert_eq!(parents[0].node.location, slot);
    assert!(!parents[0].missing);
    assert_eq!(parents[0].node.package, json!({}));
    assert!(tree.query_selector_all(":missing", "").unwrap().is_empty());
    assert!(tree.inventory.get(slot).is_none());
    let direct = tree.query_selector_all(":root > *", "").unwrap();
    let locations: Vec<_> = direct.iter().map(|i| i.node.location.as_str()).collect();
    assert_eq!(locations, ["node_modules/ini", "node_modules/nopt"]);
    assert!(direct.iter().all(|item| item.node.target.is_some()));
    let descendants = tree.query_selector_all(":root *", "").unwrap();
    assert_eq!(
        descendants
            .iter()
            .map(|item| item.node.location.as_str())
            .collect::<Vec<_>>(),
        [
            "node_modules/.store/abbrev-hash/node_modules/abbrev",
            "node_modules/.store/ini-hash/node_modules/ini",
            "node_modules/.store/nopt-hash/node_modules/abbrev",
            "node_modules/.store/nopt-hash/node_modules/nopt",
            "node_modules/ini",
            "node_modules/nopt",
        ]
    );
    let nested = tree.query_selector_all(":root > * > *", "").unwrap();
    assert_eq!(nested.len(), 1);
    assert_eq!(
        nested[0].node.location,
        "node_modules/.store/nopt-hash/node_modules/abbrev"
    );
    // The pinned test's querySelectorAll helper returns a Set of pkgids
    // after the raw location assertions above.
    let ids = |selector| {
        tree.query_selector_all(selector, "")
            .unwrap()
            .into_iter()
            .map(|i| i.node.pkgid())
            .collect::<indexmap::IndexSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(":root > *"), ["ini@4.1.3", "nopt@7.2.1"]);
    assert_eq!(ids(":root *"), ["abbrev@2.0.0", "ini@4.1.3", "nopt@7.2.1"]);
}

#[test]
fn workspace_consumers_distinguish_direct_links_from_descendant_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (path, manifest) in [
        (
            "",
            json!({"name":"app","version":"1.0.0","workspaces":["packages/*"]}),
        ),
        (
            "packages/foo",
            json!({"name":"foo","version":"1.0.0","dependencies":{"bar":"1"}}),
        ),
        (
            "packages/bar",
            json!({"name":"bar","version":"1.0.0","dependencies":{"child":"1"}}),
        ),
        (
            "node_modules/child",
            json!({"name":"child","version":"1.0.0"}),
        ),
    ] {
        fs::create_dir_all(root.join(path)).unwrap();
        fs::write(root.join(path).join("package.json"), manifest.to_string()).unwrap();
    }
    for name in ["bar", "foo"] {
        link(
            &root.join("packages").join(name),
            &root.join("node_modules").join(name),
        );
    }
    let tree = Arborist::new(root).load_actual().unwrap();
    let paths = |query| {
        tree.query_selector_all(query, "")
            .unwrap()
            .into_iter()
            .map(|item| item.node.location.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(paths("#foo > #bar"), ["node_modules/bar"]);
    assert_eq!(paths(":root > #bar"), ["node_modules/bar", "packages/bar"]);
    assert_eq!(paths("#foo #bar"), ["node_modules/bar", "packages/bar"]);
    assert_eq!(paths("#foo > #bar > #child"), ["node_modules/child"]);
}

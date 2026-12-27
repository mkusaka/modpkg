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
    let direct = tree.query_selector_all(":root > *", "").unwrap();
    let locations: Vec<_> = direct.iter().map(|i| i.node.location.as_str()).collect();
    assert_eq!(locations, ["node_modules/ini", "node_modules/nopt"]);
    assert!(direct.iter().all(|item| item.node.target.is_some()));
    let descendants = tree.query_selector_all(":root *", "").unwrap();
    assert_eq!(
        descendants[0].node.location,
        "node_modules/.store/abbrev-hash/node_modules/abbrev"
    );
    let ids = |selector| {
        tree.query_selector_all(selector, "")
            .unwrap()
            .into_iter()
            .map(|i| i.node.pkgid())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(":root > *"), ["ini@4.1.3", "nopt@7.2.1"]);
    assert_eq!(ids(":root *"), ["abbrev@2.0.0", "ini@4.1.3", "nopt@7.2.1"]);
}

//! npm/cli workspaces/arborist/test/arborist/load-actual.js
use modpkg_arborist::Arborist;
use serde_json::json;
use std::fs;

fn workspace(links: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let manifest = json!({"workspaces":["packages/*"],"dependencies":{"wrappy":"1.0.0"}});
    fs::write(base.join("package.json"), manifest.to_string()).unwrap();
    fs::create_dir(base.join("node_modules")).unwrap();
    for name in ["a", "b", "c"] {
        let path = base.join("packages").join(name);
        fs::create_dir_all(&path).unwrap();
        let member = json!({"name":name,"version":"1.2.3"});
        fs::write(path.join("package.json"), member.to_string()).unwrap();
        if links {
            let link = base.join("node_modules").join(name);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&path, link).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&path, link).unwrap();
        }
    }
    dir
}

#[test]
fn transplant_unlinked_targets() {
    let dir = workspace(false);
    let arb = Arborist::new(dir.path());
    let mut root = arb.load_actual().unwrap();
    for filter in [false, true] {
        arb.load_actual_into(&mut root, dir.path(), |node| !filter || node.name != "a")
            .unwrap();
        for name in ["a", "b", "c"] {
            let location = format!("packages/{name}");
            let present = root.inventory.get(&location).is_some();
            assert_eq!(present, !filter || name != "a");
            assert!(root
                .inventory
                .get(&format!("node_modules/{name}"))
                .is_none());
        }
    }
}

#[test]
fn transplant_linked_tree() {
    let dir = workspace(true);
    let arb = Arborist::new(dir.path());
    let mut root = arb.load_actual().unwrap();
    let other = dir.path().join("elsewhere");
    let before = root.printable(&other);
    arb.load_actual_into(&mut root, &other, |_| true).unwrap();
    assert_eq!(root.printable(&other), before);
    for filter in [false, true] {
        arb.load_actual_into(&mut root, &other, |node| !filter || node.name != "a")
            .unwrap();
        for name in ["a", "b", "c"] {
            let location = format!("node_modules/{name}");
            let link = root.inventory.get(&location);
            if filter && name == "a" {
                assert!(link.is_none());
                continue;
            }
            let target = format!("packages/{name}");
            assert_eq!(link.unwrap().target.as_ref(), Some(&target));
            assert!(root.inventory.get(&target).is_some());
            let view = modpkg_arborist::printable::Printable::new(&root, &other);
            let node = view.render(&location);
            for (field, loc) in [("path", location), ("realpath", target)] {
                let actual = node[field].as_str().unwrap();
                assert_eq!(std::path::Path::new(actual), other.join(loc));
            }
        }
    }
    assert!(!other.exists());
}

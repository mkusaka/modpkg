//! npm/cli workspaces/arborist/test/query-selector-all.js:396 (ISC).
//! Test the ordered, deduplicated package IDs used by the upstream helper.
use modpkg_arborist::Arborist;
use serde_json::Value;
use std::fs;

#[test]
fn local_query_matrix() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/query-matrix.json")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let packages = fixture["packages"].as_object().unwrap();
    for (loc, pkg) in packages {
        if pkg["link"] != true {
            let dir = root.join(loc);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
    }
    for (loc, pkg) in packages {
        if pkg["link"] == true {
            let source = root.join(pkg["resolved"].as_str().unwrap());
            #[cfg(unix)]
            std::os::unix::fs::symlink(source, root.join(loc)).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(source, root.join(loc)).unwrap();
        }
    }
    let tree = Arborist::new(root).load_actual_force().unwrap();
    let mut failures = Vec::new();
    let mut checked = 0;
    for row in fixture["queries"].as_array().unwrap() {
        let selector = row[0].as_str().unwrap();
        // Registry-backed selectors use a separate provider. Outdated
        // has a CLI matrix. Advisory rows remain in the pending inventory.
        if selector.starts_with(":outdated") || selector.contains(":vuln") {
            continue;
        }
        checked += 1;
        let results = match tree.query_selector_all(selector, "") {
            Ok(items) => items,
            Err(err) => {
                failures.push(format!("{selector}: {err:?}"));
                continue;
            }
        };
        let mut ids = Vec::new();
        for item in results {
            let id = item.node.pkgid();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if row[1] != serde_json::json!(ids) {
            failures.push(format!("{selector}: expected {}, got {ids:?}", row[1]));
        }
    }
    assert_eq!(checked, 158);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

//! npm/cli workspaces/arborist/test/query-selector-all.js:396 (ISC).
//! Test the ordered, deduplicated package IDs used by the upstream helper.
use modpkg_arborist::{Arborist, Tree};
use serde_json::{json, Value};
use std::fs;

fn query_fixture() -> (tempfile::TempDir, Tree, Value) {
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
    (tmp, tree, fixture)
}

#[test]
fn local_query_matrix() {
    let (_tmp, tree, fixture) = query_fixture();
    let mut failures = Vec::new();
    let mut checked = 0;
    for row in fixture["queries"].as_array().unwrap() {
        let selector = row[0].as_str().unwrap();
        // Outdated has a CLI matrix. Advisory rows use the bulk provider below.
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

#[test]
fn advisory_query_matrix() {
    let (_tmp, tree, fixture) = query_fixture();
    let mut checked = 0;
    for row in fixture["queries"].as_array().unwrap() {
        let selector = row[0].as_str().unwrap();
        if !selector.contains(":vuln") {
            continue;
        }
        checked += 1;
        let mut calls = 0usize;
        let fetch = |body: &Value| {
            calls += 1;
            assert!(body.get("query-selector-all-tests").is_none());
            assert_eq!(body["foo"], json!(["2.2.2"]));
            Ok(json!({
                "foo": [{
                    "id": "test-vuln", "vulnerable_versions": "*",
                    "severity": "high", "cwe": []
                }],
                "sive": [{
                    "id": "test-vuln", "vulnerable_versions": "*",
                    "severity": "low", "cwe": ["CWE-123"]
                }],
                "moo": [{"id": "test-vuln", "vulnerable_versions": "<1.0.0"}]
            }))
        };
        let results = tree
            .query_with_providers(selector, "", |_, _| unreachable!(), fetch)
            .unwrap();
        assert_eq!(calls, usize::from(selector != "#nomatch:vuln"));
        let mut ids = Vec::new();
        for item in results {
            let id = item.node.pkgid();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        assert_eq!(json!(ids), row[1], "{selector}");
    }
    assert_eq!(checked, 7);
}

#[test]
fn advisory_filters_validate_before_fetching() {
    let (_tmp, tree, _) = query_fixture();
    for selector in [":vuln(foo)", ":vuln([id])", ":vuln([severity*=high])"] {
        let result = tree.query_with_providers(
            selector,
            "",
            |_, _| unreachable!(),
            |_| panic!("invalid advisory filter reached provider"),
        );
        assert_eq!(result.err().unwrap().code, "EQUERYATTR");
    }
}

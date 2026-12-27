//! npm/cli workspaces/arborist/test/arborist/load-virtual.js:118.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::Value;
use std::fs;

#[test]
fn edited_manifest() {
    let source = include_str!("fixtures/edit-package-json.json");
    let cases: Vec<Value> = serde_json::from_str(source).unwrap();
    assert_eq!(cases.len(), 5);
    for case in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let id = case["id"].as_str().unwrap();
        let arb = Arborist::new(root);
        fs::write(root.join("package.json"), case["manifest"].to_string()).unwrap();
        let file = root.join("package-lock.json");
        fs::write(&file, case["lock"].to_string()).unwrap();
        let mut tree = arb.load_virtual().unwrap();
        let changed = !matches!(id, "ok" | "wsv");
        assert_eq!(tree.flags_suspect(true).unwrap(), changed, "{id}");
        let flags = tree.virtual_flags().unwrap();
        for (loc, expected) in case["flags"].as_object().unwrap() {
            let node = tree.inventory.get(loc).unwrap();
            let f = flags[loc.as_str()];
            for (key, actual) in [
                ("dev", f.dev),
                ("optional", f.optional),
                ("peer", f.peer),
                ("extraneous", f.extraneous),
                ("isWorkspace", tree.is_workspace(node)),
            ] {
                assert_eq!(actual, expected[key] == true, "{id} {loc} {key}");
            }
        }
        if id == "changed" {
            let meta = Shrinkwrap::from_json(case["lock"].clone()).unwrap();
            fs::remove_file(file).unwrap();
            let reused = arb.load_virtual_into(&mut tree, Some(meta)).unwrap();
            assert!(!reused.flags_suspect(false).unwrap());
            let root = reused.root().unwrap();
            assert_eq!(root.edges_out["abbrev"].spec, "^1.1.0");
        }
    }
}

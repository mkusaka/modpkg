//! Partial graph ports from npm/cli workspaces/arborist/test/arborist/
//! build-ideal-tree.js:204,725 (ISC). See tools/ideal-tap-fixtures.cjs.
//! The registry and snapshots are projected independently. In particular,
//! the selected versions and paths never come from the snapshot in fetch().
use modpkg_arborist::{Arborist, Edge, Shrinkwrap};
use serde_json::Value;
use std::{fs, path::Path};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/ideal-tap.json")).unwrap()
}

fn fetch(metadata: &Value, edge: &Edge) -> Value {
    let package = &metadata[&edge.name];
    let versions = package["versions"].as_object().unwrap();
    let candidates: Vec<_> = versions.keys().map(String::as_str).collect();
    let selected = package["tags"][&edge.spec]
        .as_str()
        .or_else(|| modpkg_node_semver::max_satisfying(&candidates, &edge.spec))
        .unwrap_or_else(|| panic!("unexpected request {}@{}", edge.name, edge.spec));
    versions[selected].clone()
}

fn compare(name: &str, case: &Value, updates: &[String], index: usize) {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join(name);
    fs::create_dir(&project).unwrap();
    let root = case["root"].clone();
    fs::write(project.join("package.json"), root.to_string()).unwrap();
    // npm's update-all starts from the root. Named updates retain the
    // previous tree and supplement old v1 metadata from the registry.
    let prior = (!updates.is_empty()).then(|| {
        let lock = Shrinkwrap::from_json(case["lock"].clone()).unwrap();
        Arborist::load_from_shrinkwrap(lock, Some(root.clone())).unwrap()
    });
    let preview = Arborist::new(&project)
        .with_named_update(!updates.is_empty())
        .preview_ideal_tree(root, prior.as_ref(), updates, |edge| {
            Ok(fetch(&case["metadata"], edge))
        })
        .unwrap();
    let base = Path::new("{CWD}/test/fixtures").join(name);
    assert_eq!(preview.printable(&base), case["snapshots"][index]);
}

#[test]
fn react15_keeps_tap_and_ink_on_nested_react16() {
    compare("tap-react15-collision", &fixture()["collision"], &[], 0);
}

#[test]
fn updating_all_selects_new_flow_parser_and_tap() {
    compare("tap-and-flow", &fixture()["flow"], &[], 0);
}

#[test]
fn updating_only_ink_respects_the_locked_flow_parser_and_tap() {
    compare("tap-and-flow", &fixture()["flow"], &["ink".to_owned()], 1);
}

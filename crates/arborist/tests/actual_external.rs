//! npm/cli workspaces/arborist/test/arborist/load-actual.js:roots (ISC).
//! Inputs from test/fixtures/index.js and the external-link* manifests.
//! Expected versions, targets and both edge directions are projections of
//! tap-snapshots/test/arborist/load-actual.js.test.cjs at 7acc37758c66bd6c7fb04d80e21b61c2e886a71a.
#![cfg(unix)]

use modpkg_arborist::{shrinkwrap::LockfileEditor, Arborist, Flags};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::symlink, path::Path};

fn write(base: &Path, dir: &str, manifest: &Value) {
    let path = base.join(dir);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), manifest.to_string()).unwrap();
}

#[test]
fn actual_external_link_graphs() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/actual-external.json")).unwrap();
    // test/shrinkwrap.js:1367. The v2 fixture's legacy entries are stale.
    // Compare the rebuilt document with the pinned TAP snapshot, including
    // filesystem parents that are absent from the package inventory.
    let locks: Value =
        serde_json::from_str(include_str!("fixtures/shrinkwrap-external.json")).unwrap();
    assert_eq!(cases.as_object().unwrap().len(), 2);
    for (fixture, case) in cases.as_object().unwrap() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let packages = case["manifests"].as_object().unwrap();
        let mut allowed = Vec::new();
        for (path, manifest) in packages {
            write(base, path, manifest);
            if !Path::new(path).starts_with("root") {
                allowed.push(format!("../{path}"));
            }
        }
        let links = case["links"].as_object().unwrap();
        for (path, to) in links {
            let link = base.join(path);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(to.as_str().unwrap(), link).unwrap();
        }
        let root = base.join("root");
        if fixture == "external-link" {
            fs::write(
                root.join("package-lock.json"),
                include_str!("fixtures/external-link-lock.json"),
            )
            .unwrap();
        }
        let arb = Arborist::new(&root);
        let allowed: Vec<_> = allowed.iter().map(String::as_str).collect();
        let tree = arb
            .load_actual_with_external_packages(base, &allowed)
            .unwrap();
        let editor = LockfileEditor::load(&root).unwrap();
        let lock = editor.commit_actual(&tree).unwrap();
        assert_eq!(lock, locks[fixture], "{fixture}/root");
        let flags = tree.calc_dep_flags(Flags::default());
        assert_eq!(tree.inventory.iter().len(), packages.len() + links.len());
        for (location, expected) in case["expected"].as_object().unwrap() {
            let context = format!("{fixture}/root/{location}");
            let node = tree.inventory.get(location).unwrap();
            assert_eq!(
                node.target.as_deref(),
                expected["target"].as_str(),
                "{context}"
            );
            assert_eq!(
                node.version.as_deref(),
                expected["version"].as_str(),
                "{context}"
            );
            assert_eq!(json!(node.edges_in), expected["incoming"], "{context}");
            assert!(node.errors.is_empty(), "{context}");
            assert_eq!(flags[location.as_str()], Flags::default(), "{context}");
            let mut edges = json!({});
            for (name, edge) in &node.edges_out {
                let raw = edge.raw_spec.as_str();
                let spec = if raw.is_empty() { "*" } else { raw };
                edges[name] = json!([edge.kind.as_str(), spec, edge.to]);
            }
            assert_eq!(edges, expected["edges"], "{context}");
        }
        for (path, manifest) in packages {
            let location = Path::new(path)
                .strip_prefix("root")
                .map_or_else(|_| format!("../{path}"), |p| p.display().to_string());
            let node = tree.inventory.get(&location).unwrap();
            assert_eq!(node.version.as_deref(), manifest["version"].as_str());
            assert_eq!(flags[location.as_str()], Flags::default());
            for edge in node.edges_out.values() {
                let child = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
                assert!(child
                    .edges_in
                    .contains(&(location.clone(), edge.name.clone())));
            }
        }
    }
}

#[test]
fn external_inspection_is_explicit_and_never_uses_the_consumers_provider() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let root = base.join("root");
    write(base, "root", &json!({"dependencies":{"a":"*"}}));
    write(
        base,
        "root/node_modules/b",
        &json!({"name":"b","version":"1.0.0"}),
    );
    write(base, "a", &json!({"name":"a","dependencies":{"b":"*"}}));
    symlink("../../a", root.join("node_modules/a")).unwrap();
    let arb = Arborist::new(&root);
    for result in [
        arb.load_actual(),
        arb.load_actual_with_external_packages(base, &[]),
        arb.load_actual_with_external_packages(&root, &["../a"]),
        arb.load_actual_with_external_packages(base, &["../../a"]),
    ] {
        assert_eq!(result.unwrap_err().code, "EINVALIDLOCATION");
    }
    let tree = arb
        .load_actual_with_external_packages(base, &["../a"])
        .unwrap();
    assert!(tree.inventory.get("../a").unwrap().edges_out["b"]
        .to
        .is_none());
    assert!(tree
        .inventory
        .get("node_modules/b")
        .unwrap()
        .edges_in
        .is_empty());
    assert_eq!(arb.load_actual().unwrap_err().code, "EINVALIDLOCATION");
}

//! npm/cli workspaces/arborist/test/arborist/reify.js:556 (ISC).
//! Inputs are the fixture manifests and registry-mocks/content/isaacs/*.min.json
//! at 7acc37758c66bd6c7fb04d80e21b61c2e886a71a. Expected trees come separately
//! from the three "dry run, do not get anything wet" TAP snapshots.
use modpkg_arborist::{Arborist, Edge, Error, Node};
use serde_json::Value;
use std::{fs, path::Path};

fn manifest(dir: &Path, pkg: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn fetch(registry: &Value, edge: &Edge) -> Result<Value, Error> {
    assert_ne!(edge.name, "@isaacs/testing-bundledeps-a");
    let versions = registry[&edge.name].as_array().unwrap();
    let pins: Vec<_> = versions
        .iter()
        .map(|pkg| pkg["version"].as_str().unwrap())
        .collect();
    let version = modpkg_node_semver::max_satisfying(&pins, &edge.spec).unwrap();
    let pkg = versions.iter().find(|p| p["version"] == version).unwrap();
    Ok(pkg.clone())
}

fn unpack(registry: &Value, node: &Node, destination: &Path) {
    assert_eq!(node.name, "@isaacs/testing-bundledeps");
    assert_eq!(node.version(), "1.0.0");
    assert!(node.package["integrity"].is_string());
    let a = "@isaacs/testing-bundledeps-a";
    let b = "@isaacs/testing-bundledeps-b";
    for name in [a, b] {
        let mut member = registry[name][0].clone();
        let fields = member.as_object_mut().unwrap();
        fields.shift_remove("resolved");
        fields.shift_remove("integrity");
        manifest(&destination.join("node_modules").join(name), &member);
    }
}

fn inputs() -> Value {
    serde_json::from_str(include_str!("fixtures/reify-dry-inputs.json")).unwrap()
}

fn observe_reify() -> (
    modpkg_arborist::timing::Guard,
    std::sync::mpsc::Receiver<String>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let guard = modpkg_arborist::timing::listen(move |phase, _| {
        if let Some(name) = phase.strip_prefix("reify:") {
            tx.send(name.to_owned()).unwrap();
        }
    });
    (guard, rx)
}

fn dry_run(case: &str, expected_additions: usize) {
    let input = inputs();
    let snapshots: Value =
        serde_json::from_str(include_str!("fixtures/reify-dry-snapshots.json")).unwrap();
    let registry = &input["registry"];
    let project = &input[case];
    let tmp = tempfile::tempdir().unwrap();
    let folder = format!("tap-testdir-reify-dry-run-do-not-get-anything-wet-{case}");
    let root = tmp.path().join(&folder);
    manifest(&root, project);
    if case == "link-dep-empty" {
        manifest(&root.join("target"), &input["target"]);
    }
    let (_guard, timed) = observe_reify();
    let mut extracted = 0;
    let (preview, diff) = Arborist::new(&root)
        .preview_reify(
            project.clone(),
            None,
            &[],
            |edge| fetch(registry, edge),
            |node, dest| {
                extracted += 1;
                assert!(!dest.starts_with(&root));
                unpack(registry, node, dest);
                Ok(())
            },
        )
        .unwrap();
    let base = Path::new("{CWD}/test/arborist").join(folder);
    assert_eq!(preview.printable(&base), snapshots[case]);
    assert_eq!(extracted, usize::from(case == "testing-bundledeps-empty"));
    let mut expected = vec!["loadTrees"];
    if extracted != 0 {
        expected.push("loadBundles");
    }
    expected.push("diffTrees");
    assert_eq!(timed.try_iter().collect::<Vec<_>>(), expected);
    assert_eq!(diff.added.len(), expected_additions);
    assert!(diff.changed.is_empty() && diff.removed.is_empty());
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
    let original = fs::read_to_string(root.join("package.json")).unwrap();
    assert_eq!(original, project.to_string());
}

#[test]
fn link_dep_empty() {
    dry_run("link-dep-empty", 1);
}

#[test]
fn link_meta_deps_empty() {
    dry_run("link-meta-deps-empty", 3);
}

#[test]
fn testing_bundledeps_empty() {
    dry_run("testing-bundledeps-empty", 3);
}

#[test]
fn bundle_error_does_not_publish_partial_preview() {
    let input = inputs();
    let root = input["testing-bundledeps-empty"].clone();
    let tmp = tempfile::tempdir().unwrap();
    manifest(tmp.path(), &root);
    let (_guard, timed) = observe_reify();
    let error = Arborist::new(tmp.path())
        .preview_reify(
            root,
            None,
            &[],
            |edge| fetch(&input["registry"], edge),
            |_, dir| {
                fs::write(dir.join("partial"), "partial").unwrap();
                Err(Error::new("EEXTRACT", "failed to extract archive"))
            },
        )
        .unwrap_err();
    assert_eq!(error.code, "EEXTRACT");
    assert_eq!(
        timed.try_iter().collect::<Vec<_>>(),
        ["loadTrees", "loadBundles"]
    );
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
}

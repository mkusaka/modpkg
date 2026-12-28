//! Additional loadActual cases from npm/cli workspaces/arborist/test/shrinkwrap.js:1367.
//! Full lock snapshots from tap-snapshots/test/shrinkwrap.js.test.cjs at
//! 7acc37758c66bd6c7fb04d80e21b61c2e886a71a (ISC).
use modpkg_arborist::{shrinkwrap::LockfileEditor, yarn_lock::YarnLock, Arborist};
use serde_json::Value;
use std::{fs, path::Path};

fn write_package(root: &Path, location: &str, manifest: &Value) {
    let dir = root.join(location);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
}

fn link(root: &Path, location: &str, target: &str) {
    let path = root.join(location);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target.replace('/', "\\"), path).unwrap();
}

fn compare(root: &Path, tree: &modpkg_arborist::Tree, snapshot: &str) {
    let expected: Value = serde_json::from_str(snapshot).unwrap();
    let editor = LockfileEditor::load(root).unwrap();
    let actual = editor.commit_actual(tree).unwrap();
    for (key, value) in expected["packages"].as_object().unwrap() {
        assert_eq!(&actual["packages"][key], value, "{key}");
    }
    assert_eq!(actual, expected);
}

#[test]
fn pnpm() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/load-actual.json")).unwrap();
    let case = &cases["pnpm"];
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("pnpm");
    for (location, manifest) in case["manifests"].as_object().unwrap() {
        write_package(&root, location, manifest);
    }
    for (location, target) in case["links"].as_object().unwrap() {
        link(&root, location, target.as_str().unwrap());
    }
    fs::write(
        root.join("package-lock.json"),
        include_str!("fixtures/shrinkwrap-extra/pnpm-input.json"),
    )
    .unwrap();
    let tree = Arborist::new(&root).load_actual().unwrap();
    compare(
        &root,
        &tree,
        include_str!("fixtures/shrinkwrap-extra/pnpm.json"),
    );
}

#[test]
fn other() {
    // The project has no manifest. Its only dependency is a symlink into
    // the nested glob installation in the neighboring root fixture.
    let cases: Value = serde_json::from_str(include_str!("fixtures/load-actual.json")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("other");
    let sibling = base.join("root");
    let glob = "node_modules/@scope/x/node_modules/glob";
    let mut locations = Vec::new();
    for (location, manifest) in cases["root"]["manifests"].as_object().unwrap() {
        if Path::new(location).starts_with(glob) {
            write_package(&sibling, location, manifest);
            locations.push(format!("../root/{location}"));
        }
    }
    assert_eq!(locations.len(), 7);
    link(&root, "node_modules/glob", &format!("../../root/{glob}"));
    let approved: Vec<_> = locations.iter().map(String::as_str).collect();
    let tree = Arborist::new(&root)
        .load_actual_with_external_packages(&base, &approved)
        .unwrap();
    compare(
        &root,
        &tree,
        include_str!("fixtures/shrinkwrap-extra/other.json"),
    );
}

#[test]
fn tap_with_yarn_lock() {
    // The input retains the dependency, platform, licensing, bin and
    // install-script fields of the 393 pinned package.json files. Resolved
    // URLs and integrity values must come from the original yarn.lock.
    let manifests: Value =
        serde_json::from_str(include_str!("fixtures/shrinkwrap-extra/tap-input.json")).unwrap();
    let packages = manifests.as_object().unwrap();
    assert_eq!(packages.len(), 393);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tap-with-yarn-lock");
    for (location, manifest) in packages {
        write_package(&root, location, manifest);
    }
    fs::write(
        root.join("yarn.lock"),
        include_str!("fixtures/yarn/tap-with-yarn-lock.txt"),
    )
    .unwrap();
    let tree = Arborist::new(&root).load_actual().unwrap();
    compare(
        &root,
        &tree,
        include_str!("fixtures/shrinkwrap-extra/tap.json"),
    );
    assert_eq!(
        YarnLock::from_tree_at(&tree, &root).to_string(),
        include_str!("fixtures/shrinkwrap-extra/tap-yarn.txt").replace("\r\n", "\n")
    );
}

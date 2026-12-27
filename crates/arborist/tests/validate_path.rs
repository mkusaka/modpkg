//! npm/cli workspaces/arborist/test/arborist/validate-path.js.
use modpkg_arborist::{Arborist, Tree};
use serde_json::json;
use std::fs;

fn empty(arb: &Arborist) -> Tree {
    arb.build_ideal_tree_at(json!({}), None, &[], |_| panic!("unexpected fetch"))
        .unwrap()
}

#[test]
fn reify_creates_missing_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("nested/does-not-exist-yet");
    let arb = Arborist::new(&root);
    let tree = empty(&arb);
    arb.validate_ideal(&tree, Default::default()).unwrap();
    assert!(!root.exists());
    arb.reify_tree(tree, Default::default(), |_, _| panic!())
        .unwrap();
    assert!(root.is_dir());
    assert!(!root.join("package.json").exists());
    assert!(!root.join("node_modules").exists());
}

#[test]
fn reify_preserves_existing_project_and_child() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("does-exist");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("keep"), "untouched").unwrap();
    let original = fs::metadata(root).unwrap();
    let nested = fs::metadata(&child).unwrap();
    let arb = Arborist::new(root);
    arb.reify_incremental(empty(&arb), Default::default(), |_, _| panic!())
        .unwrap();
    assert_eq!(fs::read(child.join("keep")).unwrap(), b"untouched");
    for (path, before) in [(root, original), (child.as_path(), nested)] {
        let after = fs::metadata(path).unwrap();
        assert_eq!(before.permissions(), after.permissions());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(before.ino(), after.ino());
            assert_eq!(before.uid(), after.uid());
            assert_eq!(before.gid(), after.gid());
            if path == child {
                // A recursive chown can update ctime even with identical IDs.
                assert_eq!(before.ctime(), after.ctime());
                assert_eq!(before.ctime_nsec(), after.ctime_nsec());
            }
        }
    }
}

#[test]
fn parallel_install_creates_missing_root_but_ci_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let arb = Arborist::new(&root);
    assert!(arb.reify(|_, _| panic!()).is_err());
    let options = Default::default();
    let frozen = arb.reify_parallel(None, options, 2, |_, _| panic!());
    assert!(frozen.is_err());
    assert!(!root.exists());
    arb.reify_parallel(Some(empty(&arb)), options, 2, |_, _| panic!())
        .unwrap();
    assert!(root.is_dir());
    assert!(arb.reify(|_, _| panic!()).is_err());
}

#[test]
fn regular_file_cannot_be_replaced_by_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("file");
    fs::write(&root, "keep").unwrap();
    let arb = Arborist::new(&root);
    let tree = Arborist::build_ideal_tree(json!({}), |_| panic!()).unwrap();
    let result = arb.reify_incremental(tree, Default::default(), |_, _| panic!());
    assert!(result.is_err());
    assert_eq!(fs::read(root).unwrap(), b"keep");
}

//! npm/cli workspaces/arborist/test/arborist/reify.js, #9433.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

const NESTED: &str = "lib/b/lib/a";
fn write(path: &Path, pkg: &Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}
fn fixture() -> (tempfile::TempDir, Arborist, Value) {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"c","version":"1.0.0","private":true,"dependencies":{"a":"file:lib/a","b":"file:lib/b"}});
    write(dir.path(), &root);
    let leaf = json!({"name":"a","version":"1.0.0","private":true});
    write(&dir.path().join("lib/a"), &leaf);
    write(
        &dir.path().join("lib/b"),
        &json!({"name":"b","version":"1.0.0","private":true,"dependencies":{"a":"file:lib/a"}}),
    );
    write(&dir.path().join(NESTED), &leaf);
    let arb = Arborist::new(dir.path());
    (dir, arb, root)
}

#[test]
fn keeps_extraneous_fs_child() {
    let (dir, arb, root) = fixture();
    let ideal = arb
        .build_ideal_tree_at(root.clone(), None, &[], |_| panic!())
        .unwrap();
    let lock = ideal.lockfile_v3().unwrap();
    let expected = json!({"version":"1.0.0","extraneous":true});
    assert_eq!(lock["packages"][NESTED], expected);
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    let virtual_tree = arb.load_virtual().unwrap();
    for (loc, _) in ideal.inventory.iter() {
        assert!(virtual_tree.inventory.get(loc).is_some(), "missing {loc}");
    }
    arb.reify_tree(ideal, ReifyOptions::default(), |_, _| panic!())
        .unwrap();
    let check = || {
        let hidden: Value = serde_json::from_slice(
            &fs::read(dir.path().join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(hidden["packages"][NESTED], expected);
        assert_eq!(
            dir.path().join("node_modules/a").canonicalize().unwrap(),
            dir.path().join("lib/a").canonicalize().unwrap()
        );
        assert!(dir
            .path()
            .join("lib/b/node_modules/a")
            .symlink_metadata()
            .is_err());
    };
    check();
    arb.reify(|_, _| panic!()).unwrap();
    check();
    let replay = arb
        .build_ideal_tree_at(root, Some(&virtual_tree), &[], |_| panic!())
        .unwrap();
    assert_eq!(replay.lockfile_v3().unwrap(), lock);
}

#[test]
fn rejects_mismatched_nested_package() {
    // Only an identical leaf at a separately validated in-project location
    // can be metadata-only. Other conflicting paths remain unsupported.
    for pkg in [
        json!({"name":"unexpected","version":"1.0.0"}),
        json!({"name":"a","version":"2.0.0"}),
        json!({"name":"a","version":"1.0.0","dependencies":{"extra":"1"}}),
    ] {
        let (dir, arb, root) = fixture();
        write(&dir.path().join(NESTED), &pkg);
        assert!(arb
            .build_ideal_tree_at(root, None, &[], |_| panic!())
            .is_err());
    }
}

#[cfg(unix)]
#[test]
fn rejects_shadowed_symlink() {
    let (dir, arb, root) = fixture();
    let nested = dir.path().join(NESTED);
    fs::remove_dir_all(&nested).unwrap();
    std::os::unix::fs::symlink(dir.path().join("lib/a"), nested).unwrap();
    assert!(arb
        .build_ideal_tree_at(root, None, &[], |_| panic!())
        .is_err());
}

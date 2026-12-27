//! Global top and linked prefix ports of test/arborist/rebuild.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn package(path: &Path, name: &str, bin: Value, scripts: Value) {
    fs::create_dir_all(path).unwrap();
    let mut pkg = json!({"name":name,"version":"1.2.3","scripts":scripts});
    if !bin.is_null() {
        pkg["bin"] = bin;
    }
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        path.join("foo.js"),
        "#!/usr/local/bin node\nconsole.log(\"hello\")\n",
    )
    .unwrap();
}

fn fixture(bin: Value, scripts: Value) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("bin")).unwrap();
    package(
        &tmp.path().join("lib/node_modules/foo"),
        "foo",
        bin,
        scripts,
    );
    tmp
}

fn command(prefix: &Path) -> PathBuf {
    prefix.join(if cfg!(windows) {
        "lib/foo.cmd"
    } else {
        "bin/foo"
    })
}

fn assert_bins(prefix: &Path) {
    if cfg!(windows) {
        for file in ["foo", "foo.cmd", "foo.ps1"] {
            let path = prefix.join("lib").join(file);
            assert!(path.symlink_metadata().unwrap().is_file());
        }
    } else {
        let file = command(prefix);
        assert!(file.is_symlink());
        let target = prefix.join("lib/node_modules/foo/foo.js");
        assert_eq!(file.canonicalize().unwrap(), target.canonicalize().unwrap());
    }
    assert!(!prefix.join("lib/node_modules/.bin/foo").exists());
}

fn arb(prefix: &Path) -> Arborist {
    Arborist::new(prefix.join("lib")).with_global_scripts()
}

#[test]
fn rebuild_global_top_bin_links() {
    let tmp = fixture(json!("foo.js"), json!({}));
    for _ in 0..2 {
        arb(tmp.path())
            .rebuild_global_filtered(Default::default(), |_, _| true)
            .unwrap();
        assert_bins(tmp.path());
    }
}

const OWNER: &str = "this is not the linked bin";

#[test]
fn conflict_precedes_preinstall() {
    let tmp = fixture(json!("foo.js"), json!({"preinstall":"echo ran > marker"}));
    let root = tmp.path();
    let file = command(root);
    fs::write(&file, OWNER).unwrap();
    let err = arb(root)
        .with_allow_all_scripts(true)
        .rebuild_global_filtered(Default::default(), |_, _| true)
        .unwrap_err();
    assert_eq!(err.code, "EEXIST");
    assert_eq!(fs::read_to_string(file).unwrap(), OWNER);
    assert!(!root.join("lib/node_modules/foo/marker").exists());
}

#[test]
fn force_overwrites_only_the_bin() {
    let tmp = fixture(json!("foo.js"), json!({"preinstall":"echo ran > marker"}));
    let root = tmp.path();
    let file = command(root);
    fs::write(&file, OWNER).unwrap();
    let report = arb(root)
        .rebuild_global_filtered_with_force(Default::default(), true, |_, _| true)
        .unwrap();
    assert_bins(root);
    assert_ne!(fs::read_to_string(file).unwrap(), OWNER);
    assert!(report.scripts_run.is_empty());
    assert!(!root.join("lib/node_modules/foo/marker").exists());
}

#[test]
fn no_bins_no_collision() {
    let tmp = fixture(Value::Null, json!({}));
    let file = command(tmp.path());
    fs::write(&file, OWNER).unwrap();
    arb(tmp.path())
        .rebuild_global_filtered(Default::default(), |_, _| true)
        .unwrap();
    assert_eq!(fs::read_to_string(file).unwrap(), OWNER);
}

#[test]
fn linked_global_top() {
    let tmp = fixture(json!("foo.js"), json!({}));
    let root = tmp.path();
    let lib = root.join("lib");
    let target = root.join("other/target");
    fs::create_dir(root.join("other")).unwrap();
    fs::rename(&lib, &target).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &lib).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&target, &lib).unwrap();
    arb(root)
        .rebuild_global_filtered(Default::default(), |_, _| true)
        .unwrap();
    assert_bins(root);
    assert!(!root.join("other/bin").exists());
}

#[test]
fn scoped_top_and_nested_use_separate_destinations() {
    let tmp = fixture(json!("foo.js"), json!({}));
    let root = tmp.path();
    fs::write(command(root), OWNER).unwrap();
    let scoped = root.join("lib/node_modules/@scope/bar");
    package(&scoped, "@scope/bar", json!("foo.js"), json!({}));
    let nested = scoped.join("node_modules/baz");
    package(&nested, "baz", json!("foo.js"), json!({}));
    arb(root)
        .rebuild_global_filtered(Default::default(), |n, _| n.name != "foo")
        .unwrap();
    let dir = if cfg!(windows) { "lib" } else { "bin" };
    assert!(root.join(dir).join("bar").is_file());
    assert!(scoped.join("node_modules/.bin/baz").is_file());
    assert!(!root.join(dir).join("baz").exists());
    assert_eq!(fs::read_to_string(command(root)).unwrap(), OWNER);
}

#[test]
fn bin_links_disabled_skips_collisions() {
    let tmp = fixture(json!("foo.js"), json!({}));
    let file = command(tmp.path());
    fs::write(&file, OWNER).unwrap();
    let options = ReifyOptions {
        no_bin_links: true,
        ..Default::default()
    };
    arb(tmp.path())
        .rebuild_global_filtered(options, |_, _| true)
        .unwrap();
    assert_eq!(fs::read_to_string(file).unwrap(), OWNER);
}

#[cfg(unix)]
#[test]
fn global_bin_directory_link_is_refused_even_with_force() {
    let tmp = fixture(json!("foo.js"), json!({}));
    let root = tmp.path();
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    fs::remove_dir(root.join("bin")).unwrap();
    std::os::unix::fs::symlink(&other, root.join("bin")).unwrap();
    let err = arb(root)
        .rebuild_global_filtered_with_force(Default::default(), true, |_, _| true)
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(!other.join("foo").exists());
}

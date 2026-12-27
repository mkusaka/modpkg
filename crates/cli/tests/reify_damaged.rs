//! npm/cli workspaces/arborist/test/arborist/reify.js, damaged lock data.
//! Expected bytes from tap-snapshots/test/arborist/reify.js.test.cjs.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const FIRST: &str = include_str!("fixtures/reify-damage-first.json");
const SECOND: &str = include_str!("fixtures/reify-damage-second.json");
const PIN: &str = "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==";

fn fixture() -> (tempfile::TempDir, PathBuf, Value) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp
        .path()
        .join("tap-testdir-reify-warn-and-correct-if-damaged-data-in-lockfile");
    fs::create_dir(&root).unwrap();
    let pkg = json!({"dependencies":{"abbrev":""}});
    let lock = json!({
        "name":"garbage-in-reify-tree","lockfileVersion":2,"requires":true,
        "packages":{"":pkg,"node_modules/abbrev":{"integrity":PIN}},
        "dependencies":{"abbrev":{"integrity":PIN}}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    (tmp, root, lock)
}

fn invoke(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .arg("--cache")
        .arg(root.parent().unwrap().join("cache"))
        .args([
            "--offline",
            "--ignore-scripts",
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ])
        .output()
        .unwrap()
}

fn first(root: &Path) {
    let manifest = fs::read(root.join("package.json")).unwrap();
    let out = invoke(root, &["install"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        "mod warn reify invalid or damaged lockfile detected\n\
         please re-try this operation once it completes\n\
         so that the damage can be corrected, or perform\n\
         a fresh install with no lockfile if the problem persists."
    );
    assert_eq!(fs::read(root.join("package.json")).unwrap(), manifest);
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        FIRST
    );
    assert!(!root.join("node_modules/abbrev").exists());
}

#[test]
fn first_pass_logs() {
    let (_tmp, root, _) = fixture();
    first(&root);
}

#[test]
fn second_pass_just_does_the_right_thing() {
    let (_tmp, root, _) = fixture();
    first(&root);
    // The metadata cache contains only the registry response. Replay the
    // lock with a local extractor so no real tarball or network is needed.
    let metadata = json!({
        "name":"abbrev","dist-tags":{"latest":"1.1.1"},
        "versions":{"1.1.1":{
            "name":"abbrev","version":"1.1.1","license":"ISC",
            "dist":{"tarball":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz","integrity":PIN}
        }}
    })
    .to_string();
    // Keep the SHA-512 content path below MAX_PATH on Windows without
    // shortening the project basename used in the upstream snapshot.
    let cache = root.parent().unwrap().join("cache/_cacache");
    let pin = modpkg_ssri::from_data(metadata.as_bytes(), "sha512").unwrap();
    let digest = modpkg_ssri::Integrity::parse(&pin.to_string()).unwrap();
    modpkg_cacache::write(&cache, &digest, metadata.as_bytes()).unwrap();
    modpkg_cacache::entry_index::record(
        &cache,
        "https://registry.npmjs.org/abbrev",
        &digest,
        metadata.len(),
    )
    .unwrap();
    let out = invoke(&root, &["install", "--package-lock-only"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        SECOND
    );
    let arb = Arborist::new(&root);
    let options = ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    arb.reify_incremental(arb.load_virtual().unwrap(), options, |node, path| {
        assert_eq!(node.name, "abbrev");
        assert_eq!(node.version(), "1.1.1");
        assert_eq!(node.package["integrity"], PIN);
        fs::write(path.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    })
    .unwrap();
    assert!(root.join("node_modules/abbrev/package.json").is_file());
}

#[test]
fn preserve_pins_and_refuse_ambiguous_repairs() {
    let (_tmp, root, mut lock) = fixture();
    let arb = Arborist::new(&root);
    let stable = json!({"version":"1.1.1","integrity":PIN});
    lock["packages"][""]["dependencies"]["stable"] = "1".into();
    lock["packages"]["node_modules/stable"] = stable.clone();
    lock["dependencies"]["stable"] = stable;
    let pkg = lock["packages"][""].clone();
    let raw = lock.to_string();
    let (tree, _, deferred) = arb.recover_install_snapshot(raw.as_bytes(), &pkg).unwrap();
    assert_eq!(deferred, ["abbrev".to_owned()]);
    let node = tree.inventory.get("node_modules/stable").unwrap();
    assert_eq!(node.version(), "1.1.1");
    assert_eq!(node.package["integrity"], PIN);
    let mut legacy = lock.clone();
    legacy["dependencies"]["abbrev"]["version"] = "1.1.1".into();
    let mut source = lock.clone();
    source["packages"]["node_modules/abbrev"]["resolved"] =
        "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz".into();
    let mut transitive = lock.clone();
    transitive["packages"]["node_modules/stable"]["dependencies"] = json!({"abbrev":"*"});
    let mut broken = lock;
    broken["packages"]["node_modules/abbrev"]["integrity"] = "invalid".into();
    broken["dependencies"]["abbrev"]["integrity"] = "invalid".into();
    for changed in [legacy, source, transitive, broken] {
        assert!(
            arb.recover_install_snapshot(changed.to_string().as_bytes(), &pkg)
                .is_none()
        );
    }
    fs::create_dir_all(root.join("node_modules/abbrev")).unwrap();
    assert!(arb.recover_install_snapshot(raw.as_bytes(), &pkg).is_none());
}

#[test]
fn ci_and_lock_only_remain_strict() {
    let (_tmp, root, lock) = fixture();
    for args in [&["ci"][..], &["install", "--package-lock-only"]] {
        let out = invoke(&root, args);
        assert!(!out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("please re-try"));
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
    }
}

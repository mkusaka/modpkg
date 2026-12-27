//! npm/cli workspaces/arborist/test/arborist/reify.js, two-bundled-deps.
//! The fixture keeps the original project, archive pins, A -> B bundle and
//! optional abbrev. Keep tap's embedded signal-exit as the second bundle,
//! omit its unrelated dependencies and place C -> B at their nested paths.
use modpkg_arborist::{Arborist, Error, InstallStrategy, Node, ReifyOptions};
use serde_json::Value;
use std::{fs, path::Path};

const LOCK: &str = include_str!("fixtures/two-bundled-deps-nested.json");
const OWNER: &str = "node_modules/@isaacs/testing-bundledeps";
const OLD: &str = r#"{"name":"previous","version":"1.0.0"}"#;

fn fixture() -> (tempfile::TempDir, Arborist, Value) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lock: Value = serde_json::from_str(LOCK).unwrap();
    let pkg = lock["packages"][""].to_string();
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::write(root.join("package-lock.json"), LOCK).unwrap();
    let previous = root.join("node_modules/previous");
    fs::create_dir_all(&previous).unwrap();
    fs::write(previous.join("package.json"), OLD).unwrap();
    let arb = Arborist::new(root).with_install_strategy(InstallStrategy::Nested);
    (tmp, arb, lock)
}

fn assert_unchanged(root: &Path) {
    let modules = root.join("node_modules");
    assert_eq!(fs::read_dir(&modules).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(modules.join("previous/package.json")).unwrap(),
        OLD
    );
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        LOCK
    );
    assert!(fs::read_dir(root).unwrap().all(|item| {
        !item
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".modpkg-")
    }));
}

fn unpack(lock: &Value, node: &Node, dest: &Path) {
    let entries = lock["packages"].as_object().unwrap();
    let prefix = format!("{}/", node.location);
    for (key, meta) in entries {
        let dir = if key == &node.location {
            dest.to_owned()
        } else if let Some(child) = key
            .strip_prefix(&prefix)
            .filter(|_| meta["inBundle"] == true)
        {
            dest.join(child)
        } else {
            continue;
        };
        fs::create_dir_all(&dir).unwrap();
        let mut manifest = meta.clone();
        manifest["name"] = key.rsplit("node_modules/").next().unwrap().into();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
}

#[test]
fn fail_loading_bundles_and_updating_trees() {
    let (tmp, arb, lock) = fixture();
    let mut partial = lock.clone();
    partial["packages"]
        .as_object_mut()
        .unwrap()
        .retain(|loc, meta| !(loc.starts_with(OWNER) && meta["inBundle"] == true));
    let tree = Arborist::load_from_shrinkwrap(
        modpkg_arborist::Shrinkwrap::from_json(partial).unwrap(),
        None,
    )
    .unwrap();
    let mut extracted = None;
    let result = arb.build_ideal_tree_with_bundles(
        lock["packages"][""].clone(),
        Some(&tree),
        &[],
        |edge| panic!("unexpected metadata request: {edge:?}"),
        |node, dest| {
            assert_eq!(node.location, OWNER);
            unpack(&lock, node, dest);
            extracted = Some(dest.to_owned());
            Err(Error::new("ETAR", "poop"))
        },
    );
    let error = result.err().unwrap();
    assert_eq!((error.code, error.message.as_str()), ("ETAR", "poop"));
    assert!(!extracted.unwrap().exists());
    assert_unchanged(tmp.path());
}

#[test]
fn fail_unpacking_new_modules() {
    let (tmp, arb, lock) = fixture();
    let options = ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    let mut extracted = Vec::new();
    let result = arb.reify_incremental(arb.load_virtual().unwrap(), options, |node, dest| {
        unpack(&lock, node, dest);
        extracted.push(node.location.clone());
        if node.name == "@isaacs/testing-bundledeps-c" {
            fs::write(dest.join("incomplete"), "not committed").unwrap();
            return Err(Error::new("ETAR", "poop"));
        }
        Ok(())
    });
    let error = result.err().unwrap();
    assert_eq!((error.code, error.message.as_str()), ("ETAR", "poop"));
    assert!(extracted.iter().any(|loc| loc == OWNER));
    assert!(extracted.iter().any(|loc| loc == "node_modules/tap"));
    assert_unchanged(tmp.path());

    // The same transaction can be retried after cleanup. The bundled B
    // and the external B under C must both be present.
    arb.reify_incremental(arb.load_virtual().unwrap(), options, |node, dest| {
        unpack(&lock, node, dest);
        Ok(())
    })
    .unwrap();
    for key in lock["packages"].as_object().unwrap().keys() {
        assert!(tmp.path().join(key).join("package.json").is_file(), "{key}");
    }
}

#[test]
fn optional_integrity_error_is_not_an_omission() {
    let (tmp, arb, lock) = fixture();
    let result = arb.reify_incremental(arb.load_virtual().unwrap(), Default::default(), |n, d| {
        if n.name == "abbrev" {
            return Err(Error::new("EINTEGRITY", "mismatch"));
        }
        unpack(&lock, n, d);
        Ok(())
    });
    let error = result.err().unwrap();
    assert_eq!(error.code, "EINTEGRITY");
    assert_eq!(error.message, "mismatch");
    assert_unchanged(tmp.path());
}

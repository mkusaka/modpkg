//! Incremental installation must inspect the on-disk tree independently of
//! the matching hidden lock. Failures after a partial extraction roll back.
use modpkg_arborist::{Arborist, Error, Node};
use serde_json::json;
use std::{fs, path::Path};

fn project() -> (tempfile::TempDir, Arborist) {
    let temp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(temp.path());
    let root = json!({"dependencies":{"a":"1.0.0", "@scope/b":"1.0.0"}});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":root,
        "node_modules/a":{"version":"1.0.0","dependencies":{"c":"1.0.0"},
            "resolved":"https://registry.example/a","integrity":"sha512-fixture"},
        "node_modules/@scope/b":{"version":"1.0.0",
            "resolved":"https://registry.example/b","integrity":"sha512-fixture"},
        "node_modules/a/node_modules/c":{"version":"1.0.0",
            "resolved":"https://registry.example/c","integrity":"sha512-fixture"}
    }});
    fs::write(temp.path().join("package.json"), root.to_string()).unwrap();
    fs::write(temp.path().join("package-lock.json"), lock.to_string()).unwrap();
    (temp, arb)
}

fn extract(node: &Node, dest: &Path) -> Result<(), Error> {
    let mut pkg = json!({"name":node.name,"version":"1.0.0"});
    if node.name == "a" {
        pkg["dependencies"] = json!({"c":"1.0.0"});
    }
    fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
    fs::write(dest.join("marker"), &node.name).unwrap();
    Ok(())
}

fn install(arb: &Arborist) -> bool {
    arb.reify_incremental(arb.load_virtual().unwrap(), Default::default(), extract)
        .unwrap()
        .1
}

#[test]
fn matching_hidden_lock_still_checks_scopes_and_nested_bins() {
    let (_temp, arb) = project();
    assert!(!install(&arb));
    assert!(install(&arb));
    let modules = arb.path.join("node_modules");
    let stale = modules.join("a/node_modules/.bin/stale");
    fs::create_dir_all(stale.parent().unwrap()).unwrap();
    fs::write(&stale, "unmanaged").unwrap();
    assert!(!install(&arb));
    assert!(!stale.exists());
    assert!(install(&arb));
    fs::remove_file(modules.join("@scope/b/package.json")).unwrap();
    assert!(!install(&arb));
    assert!(install(&arb));
    assert!(modules.join("@scope/b/package.json").is_file());
}

#[test]
fn failed_nested_repair_preserves_prior_tree_and_hidden_lock() {
    let (_temp, arb) = project();
    assert!(!install(&arb));
    let modules = arb.path.join("node_modules");
    let hidden = modules.join(".package-lock.json");
    let lock = fs::read(&hidden).unwrap();
    fs::write(modules.join("a/marker"), "existing").unwrap();
    fs::write(modules.join("a/node_modules/c/package.json"), "{}").unwrap();
    let result = arb.reify_incremental(
        arb.load_virtual().unwrap(),
        Default::default(),
        |node, dest| {
            if node.name == "c" {
                return Err(Error::new("ETAR", "synthetic failure"));
            }
            extract(node, dest)
        },
    );
    assert_eq!(result.unwrap_err().code, "ETAR");
    assert_eq!(fs::read(hidden).unwrap(), lock);
    assert_eq!(fs::read(modules.join("a/marker")).unwrap(), b"existing");
    assert_eq!(
        fs::read(modules.join("@scope/b/marker")).unwrap(),
        b"@scope/b"
    );
    assert_eq!(
        fs::read(modules.join("a/node_modules/c/package.json")).unwrap(),
        b"{}"
    );
    assert!(!install(&arb));
    assert!(install(&arb));
}

#[cfg(unix)]
#[test]
fn leaf_symlink_does_not_imply_an_absent_node_modules() {
    let (_temp, arb) = project();
    assert!(!install(&arb));
    let leaf = arb.path.join("node_modules/@scope/b/node_modules");
    let outside = tempfile::tempdir().unwrap();
    let marker = outside.path().join("marker");
    fs::write(&marker, b"unrelated").unwrap();
    std::os::unix::fs::symlink(outside.path(), &leaf).unwrap();
    assert!(!install(&arb));
    assert!(!leaf.exists());
    assert_eq!(fs::read(marker).unwrap(), b"unrelated");
}

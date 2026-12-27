//! Translated from npm/cli workspaces/arborist/test/shrinkwrap.js.
//! Installed entries use matching explicit versions before inheriting provenance.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::{
    fs,
    time::{Duration, SystemTime},
};

#[test]
fn metadata_with_only_one_of_resolved_and_integrity() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    let mut entries = json!({});
    for (name, key, value, prior) in [
        ("integrity", "integrity", "sha512-from-lock", None),
        (
            "resolved",
            "resolved",
            "file:has-resolved-no-integrity.tgz",
            None,
        ),
        (
            "intalready",
            "integrity",
            "sha512-from-lock",
            Some("sha512-installed"),
        ),
        (
            "resalready",
            "resolved",
            "https://example.org/new.tgz",
            Some("https://example.org/installed.tgz"),
        ),
    ] {
        let loc = format!("node_modules/{name}");
        fs::create_dir_all(root.join(&loc)).unwrap();
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        if let Some(old) = prior {
            pkg[key] = old.into();
        }
        fs::write(root.join(&loc).join("package.json"), pkg.to_string()).unwrap();
        entries[loc] = json!({"version":"1.0.0",(key):value});
    }
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":2,"packages":entries}).to_string(),
    )
    .unwrap();
    let tree = arb.load_actual().unwrap();
    let pkg = |name: &str| {
        &tree
            .inventory
            .get(&format!("node_modules/{name}"))
            .unwrap()
            .package
    };
    assert_eq!(pkg("integrity")["integrity"], "sha512-from-lock");
    assert!(pkg("integrity")["resolved"].is_null());
    assert_eq!(
        pkg("resolved")["resolved"],
        format!(
            "file:{}",
            root.join("has-resolved-no-integrity.tgz").display()
        )
    );
    assert!(pkg("resolved")["integrity"].is_null());
    assert_eq!(pkg("intalready")["integrity"], "sha512-installed");
    assert!(pkg("intalready")["resolved"].is_null());
    assert_eq!(
        pkg("resalready")["resolved"],
        "https://example.org/installed.tgz"
    );
    assert!(pkg("resalready")["integrity"].is_null());
}

#[test]
fn fresh_hidden_lock_cannot_change_identity_or_provenance() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let pkg = dir.path().join("node_modules/alias");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"original","version":"1.0.0","_integrity":"sha512-installed"}"#,
    )
    .unwrap();
    let hidden = dir.path().join("node_modules/.package-lock.json");
    let write = |entry: Value| {
        fs::write(
            &hidden,
            json!({"lockfileVersion":3,"packages":{"node_modules/alias":entry}}).to_string(),
        )
        .unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&hidden)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
    };
    for entry in [
        json!({"name":"other","version":"1.0.0","integrity":"sha512-installed"}),
        json!({"version":"1.0.0","integrity":"sha512-installed"}),
        json!({"name":"original","version":"1.0.0","integrity":"sha512-conflict"}),
    ] {
        write(entry);
        let tree = arb.load_actual().unwrap();
        assert_eq!(
            Shrinkwrap::load_hidden(dir.path(), &tree).unwrap_err().code,
            "ESTALE"
        );
        assert!(tree.inventory.get("node_modules/alias").unwrap().package["integrity"].is_null());
    }
    write(json!({"name":"original","version":"1.0.0","integrity":"sha512-installed"}));
    let tree = arb.load_actual().unwrap();
    assert!(Shrinkwrap::load_hidden(dir.path(), &tree).is_ok());
    assert_eq!(
        tree.inventory.get("node_modules/alias").unwrap().package["integrity"],
        "sha512-installed"
    );
}

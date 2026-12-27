//! Offline projections of npm/cli shrinkwrap.js #buildLegacyLockfile.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::{json, Value};

const PIN: &str = "git+https://example.org/widget.git#aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REQUEST: &str = "git+https://example.org/widget.git#stable";

fn read(lock: Value, manifest: Value) -> Tree {
    Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock).unwrap(), Some(manifest)).unwrap()
}

#[test]
fn git_version_is_the_pin_and_from_is_the_request() {
    let root = json!({"name":"demo","dependencies":{"widget":REQUEST}});
    let git = json!({"version":"2.1.0","resolved":PIN});
    let lock = json!({"lockfileVersion":3,"packages":{"":root,"node_modules/widget":git}});
    let tree = read(lock, root.clone());
    let expected = json!({"version":PIN,"from":format!("widget@{REQUEST}")});
    let one = tree.lockfile_with_version(Some(1)).unwrap();
    assert_eq!(one["dependencies"]["widget"], expected);
    assert!(one.get("packages").is_none());
    let two = tree.lockfile_with_version(Some(2)).unwrap();
    assert_eq!(two["dependencies"], one["dependencies"]);
    assert_eq!(two["packages"]["node_modules/widget"], git);
    let upgraded = read(two, root.clone())
        .lockfile_with_version(Some(3))
        .unwrap();
    assert_eq!(upgraded["packages"]["node_modules/widget"], git);
    assert!(upgraded.get("dependencies").is_none());

    // Re-reading a v1 lock has no package semver until metadata inflation.
    let migrated = read(one, root);
    let saved = migrated.lockfile_with_version(Some(1)).unwrap();
    assert_eq!(saved["dependencies"]["widget"], expected);
    let modern = migrated.lockfile_with_version(Some(3)).unwrap();
    let metadata = &modern["packages"]["node_modules/widget"];
    assert_eq!(metadata, &json!({"resolved":PIN}));
}

#[test]
fn invalid_request_does_not_claim_the_git_pin() {
    let root = json!({"name":"demo","dependencies":{"widget":"git+https://a.org/w.git"}});
    let lock = json!({"lockfileVersion":1,"dependencies":{
        "widget":{"version":PIN,"from":"widget@git+https://stale.example/widget.git"}
    }});
    let one = read(lock, root).lockfile_with_version(Some(1)).unwrap();
    assert_eq!(one["dependencies"]["widget"]["version"], PIN);
    assert_eq!(one["dependencies"]["widget"]["from"], PIN);
    assert!(one["dependencies"]["widget"].get("resolved").is_none());
}

//! Public lock snapshots are a per-install optimization. Replacing a source,
//! including by a same-size write preserving mtime, must invalidate the hit.
use modpkg_arborist::Arborist;
use serde_json::json;
use std::fs;

fn lock(pin: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"lockfileVersion":3,"requires":true,"packages":{
        "":{"dependencies":{"a":"1.0.0"}},
        "node_modules/a":{"version":"1.0.0","integrity":pin,"resolved":"https://registry.example/a.tgz"}
    }})).unwrap()
}

fn fixture() -> (tempfile::TempDir, Arborist) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("node_modules/a")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"a":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("node_modules/a/package.json"),
        r#"{"name":"a","version":"1.0.0"}"#,
    )
    .unwrap();
    let arb = Arborist::new(root);
    (tmp, arb)
}

#[test]
fn compare_bytes_even_if_size_and_timestamp_match() {
    let (tmp, arb) = fixture();
    let path = tmp.path().join("package-lock.json");
    let bytes = lock("sha512-old");
    let (_, reference) = arb.load_install_snapshot(&bytes).unwrap();
    let check = |expected: Option<&str>| {
        let actual = arb.load_actual_with_reference(Some(&reference)).unwrap();
        let ordinary = arb.load_actual().unwrap();
        let node = actual.inventory.get("node_modules/a").unwrap();
        assert_eq!(node, ordinary.inventory.get("node_modules/a").unwrap());
        assert_eq!(node.package["integrity"].as_str(), expected);
    };
    fs::write(&path, &bytes).unwrap();
    let stamp = path.metadata().unwrap().modified().unwrap();
    check(Some("sha512-old"));
    let replacement = lock("sha512-new");
    assert_eq!(replacement.len(), bytes.len());
    fs::write(&path, replacement).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    check(Some("sha512-new"));
    fs::write(&path, "{").unwrap();
    check(None);
    fs::remove_file(path).unwrap();
    check(None);
}

#[test]
fn hidden_lock_and_installed_identity_still_take_precedence() {
    let (tmp, arb) = fixture();
    let root = tmp.path();
    let public = lock("sha512-public");
    fs::write(root.join("package-lock.json"), &public).unwrap();
    let (_, reference) = arb.load_install_snapshot(&public).unwrap();
    let hidden = root.join("node_modules/.package-lock.json");
    fs::write(&hidden, lock("sha512-hidden")).unwrap();
    let actual = arb.load_actual_with_reference(Some(&reference)).unwrap();
    assert_eq!(
        actual.inventory.get("node_modules/a").unwrap().package["integrity"],
        "sha512-hidden"
    );
    fs::remove_file(hidden).unwrap();
    for pkg in [
        json!({"name":"a","version":"2.0.0"}),
        json!({"name":"b","version":"1.0.0"}),
        json!({"name":"a","version":"1.0.0","_integrity":"sha512-conflict"}),
    ] {
        fs::write(root.join("node_modules/a/package.json"), pkg.to_string()).unwrap();
        let actual = arb.load_actual_with_reference(Some(&reference)).unwrap();
        assert!(actual
            .inventory
            .get("node_modules/a")
            .unwrap()
            .package
            .get("integrity")
            .is_none());
    }
}

#[cfg(unix)]
#[test]
fn hidden_freshness_checks_scopes_nested_parents_and_project_roots() {
    use modpkg_arborist::Shrinkwrap;
    use std::time::{Duration, SystemTime};

    let tmp = tempfile::tempdir().unwrap();
    // A top-level workspace's parent is the project itself. The parent
    // participates in the freshness check when it looks like a scope.
    let root = tmp.path().join("@project");
    let mut packages = json!({});
    for (loc, name) in [
        ("workspace", "workspace"),
        ("node_modules/@scope/app", "@scope/app"),
        ("node_modules/@scope/app/node_modules/dep", "dep"),
        ("node_modules/other", "other"),
    ] {
        fs::create_dir_all(root.join(loc)).unwrap();
        packages[loc] = json!({"name":name,"version":"1.0.0"});
    }
    let data = json!({"lockfileVersion":3,"packages":packages});
    let tree =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data.clone()).unwrap(), None).unwrap();
    let hidden = root.join("node_modules/.package-lock.json");
    fs::write(&hidden, data.to_string()).unwrap();
    let time = SystemTime::now() + Duration::from_secs(60);
    fs::File::open(&hidden).unwrap().set_modified(time).unwrap();
    Shrinkwrap::load_hidden(&root, &tree).unwrap();
    for loc in [
        "",
        "workspace",
        "node_modules",
        "node_modules/@scope",
        "node_modules/@scope/app",
        "node_modules/@scope/app/node_modules",
        "node_modules/@scope/app/node_modules/dep",
        "node_modules/other",
    ] {
        let directory = fs::File::open(root.join(loc)).unwrap();
        directory
            .set_modified(time + Duration::from_secs(60))
            .unwrap();
        let error = Shrinkwrap::load_hidden(&root, &tree).unwrap_err();
        assert_eq!(error.code, "ESTALE");
        assert_eq!(error.message, format!("out of date, updated: {loc}"));
        directory.set_modified(time).unwrap();
    }
    Shrinkwrap::load_hidden(&root, &tree).unwrap();
}

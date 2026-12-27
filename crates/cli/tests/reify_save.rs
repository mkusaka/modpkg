//! Direct translations of npm/cli workspaces/arborist/test/arborist/reify.js.
//! Expectations follow tap-snapshots/test/arborist/reify.js.test.cjs with the
//! registry URL and temporary project path substituted at runtime.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

fn add(before: Value, flags: &[&str], expected: Value) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), before.to_string()).unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/", socket.local_addr().unwrap());
    let dist = json!({"tarball":format!("{origin}abbrev/-/abbrev-1.1.1.tgz"),"integrity":"sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q=="});
    let registry = registry::serve(
        socket,
        vec![(
            "200 OK",
            json!({
                "name":"abbrev","dist-tags":{"latest":"1.1.1"},
                "versions":{"1.1.1":{"name":"abbrev","version":"1.1.1","license":"ISC","dist":dist}}
            }),
        )],
    );
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("npm_config_offline", "false")
        .args([
            "install",
            "abbrev",
            "--package-lock-only",
            "--ignore-scripts",
            "--no-audit",
            "--registry",
            &origin,
            "--cache",
            "cache",
        ])
        .args(flags)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(registry.join().unwrap()[0].0, "GET /abbrev");
    let read =
        |name: &str| serde_json::from_slice::<Value>(&fs::read(root.join(name)).unwrap()).unwrap();
    assert_eq!(read("package.json"), expected);
    assert!(!root.join("node_modules").exists());
    let lock = read("package-lock.json");
    assert_eq!(lock["packages"]["node_modules/abbrev"]["version"], "1.1.1");
    if before == json!({}) {
        assert_eq!(
            lock,
            json!({"name":root.file_name().unwrap().to_str().unwrap(),"lockfileVersion":3,"requires":true,
                "packages":{"":expected,"node_modules/abbrev":{"version":"1.1.1","resolved":dist["tarball"],"integrity":dist["integrity"],"license":"ISC"}}
            })
        );
    }
    lock
}

#[test]
fn lock_only_adds_dependency() {
    add(
        json!({}),
        &[],
        json!({"dependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn save_prod_with_optional() {
    add(
        json!({"devDependencies": {"abbrev": "*"}, "optionalDependencies": {"abbrev": "*"}}),
        &["--save-prod"],
        json!({"dependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn save_bundle() {
    add(
        json!({"dependencies": {"abbrev": "*"}}),
        &["--save-prod", "--save-bundle"],
        json!({"dependencies": {"abbrev": "^1.1.1"}, "bundleDependencies": ["abbrev"]}),
    );
}

#[test]
fn dev_with_compatible_peer() {
    add(
        json!({"peerDependencies": {"abbrev": "*"}, "devDependencies": {"abbrev": "*"}}),
        &[],
        json!({"peerDependencies": {"abbrev": "*"}, "devDependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn dev_with_incompatible_peer() {
    add(
        json!({"peerDependencies": {"abbrev": "0.0.0"}, "devDependencies": {"abbrev": "*"}}),
        &[],
        json!({"peerDependencies": {"abbrev": "^1.1.1"}, "devDependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn dev_with_compatible_optional() {
    add(
        json!({"optionalDependencies": {"abbrev": "*"}, "devDependencies": {"abbrev": "*"}}),
        &[],
        json!({"optionalDependencies": {"abbrev": "*"}, "devDependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn dev_with_incompatible_optional() {
    add(
        json!({"optionalDependencies": {"abbrev": "0.0.0"}, "devDependencies": {"abbrev": "*"}}),
        &[],
        json!({"optionalDependencies": {"abbrev": "^1.1.1"}, "devDependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn prod_with_peer() {
    add(
        json!({"peerDependencies": {"abbrev": "*"}, "dependencies": {"abbrev": "*"}}),
        &[],
        json!({"dependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn peer_only() {
    add(
        json!({"peerDependencies": {"abbrev": "*"}}),
        &[],
        json!({"peerDependencies": {"abbrev": "^1.1.1"}}),
    );
}

#[test]
fn optional_only() {
    add(
        json!({"optionalDependencies": {"abbrev": "*"}}),
        &[],
        json!({"optionalDependencies": {"abbrev": "^1.1.1"}}),
    );
}

// Keep the fixture's local target under the project root, the supported
// boundary for mod's file dependencies. The link still targets ../../dep
// relative to the logical node_modules/abbrev location.
#[test]
fn local_dep_with_existing_dev_peer_and_optional() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let initial = json!({
        "devDependencies":{"abbrev":"^1.0.0"},
        "optionalDependencies":{"abbrev":"^1.0.0"},
        "peerDependencies":{"abbrev":"^1.0.0"}
    });
    fs::write(root.join("package.json"), initial.to_string()).unwrap();
    let dep = root.join("dep");
    fs::create_dir(&dep).unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"abbrev","version":"1.0.0"}"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "./dep",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let read =
        |name: &str| serde_json::from_slice::<Value>(&fs::read(root.join(name)).unwrap()).unwrap();
    let lock = read("package-lock.json");
    let saved = read("package.json");
    for field in initial.as_object().unwrap().keys() {
        assert_eq!(saved[field]["abbrev"], "file:dep");
        assert_eq!(lock["packages"][""][field]["abbrev"], "file:dep");
    }
    assert_eq!(lock["packages"].as_object().unwrap().len(), 3);
    assert_eq!(
        lock["packages"]["node_modules/abbrev"],
        json!({"resolved":"dep","link":true})
    );
    let link = root.join("node_modules/abbrev");
    assert!(link.is_symlink());
    assert_eq!(link.canonicalize().unwrap(), dep.canonicalize().unwrap());
}

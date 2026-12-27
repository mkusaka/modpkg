//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js "flow outdated".
//! flow-outdated.json is the fixture's v2 input lock. Only the local mock
//! supplies registry responses. No archives are downloaded in these tests.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use isolated_registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(dir: &Path, registry: &Registry, args: &[&str]) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let s = key.to_string_lossy().to_ascii_lowercase();
        if s.starts_with("npm_") || s.ends_with("_proxy") {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("NO_PROXY", "*")
        .args(args)
        .args([
            "--registry",
            &registry.url,
            "--cache",
            "cache",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--package-lock-only",
            "--fetch-retries=0",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!dir.join("node_modules").exists());
    serde_json::from_slice(&fs::read(dir.join("package-lock.json")).unwrap()).unwrap()
}

fn flow(args: &[&str], parser: &str, types: &str, vlq: &str, version: u64) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let lock = include_str!("fixtures/flow-outdated.json");
    let original: Value = serde_json::from_str(lock).unwrap();
    let root = &original["packages"][""];
    write_package(dir, root);
    fs::write(dir.join("package-lock.json"), lock).unwrap();
    let registry = Registry::start(
        &json!({"registry":[
            {"name":"flow-parser","version":"0.136.0"},
            {"name":"flow-parser","version":"0.112.0"},
            {"name":"flow-remove-types","version":"2.136.0","dependencies":{"flow-parser":"^0.136.0","pirates":"^3.0.2","vlq":"^0.2.1"}},
            {"name":"flow-remove-types","version":"2.112.0","dependencies":{"flow-parser":"^0.112.0","pirates":"^3.0.2","vlq":"^0.2.1"}},
            {"name":"node-modules-regexp","version":"1.0.0"},
            {"name":"pirates","version":"3.0.2","dependencies":{"node-modules-regexp":"^1.0.0"}},
            {"name":"vlq","version":"0.2.3"},
            {"name":"vlq","version":"0.2.1"}
        ]}),
        false,
    );
    let saved = run(dir, &registry, args);
    assert_eq!(saved["lockfileVersion"], version);
    let packages = &saved["packages"];
    assert_eq!(packages.as_object().unwrap().len(), 6);
    assert_eq!(&packages[""], root);
    for (name, pin) in [
        ("flow-parser", parser),
        ("flow-remove-types", types),
        ("node-modules-regexp", "1.0.0"),
        ("pirates", "3.0.2"),
        ("vlq", vlq),
    ] {
        assert_eq!(
            packages[format!("node_modules/{name}")]["version"],
            pin,
            "{name}: {args:?}"
        );
    }
    assert_eq!(
        packages["node_modules/flow-remove-types"]["dependencies"]["flow-parser"],
        format!("^{parser}")
    );
    assert_eq!(
        fs::read_to_string(dir.join("package.json")).unwrap(),
        root.to_string()
    );
}

#[test]
fn flow_outdated() {
    flow(&["update", "flow-parser"], "0.112.0", "2.112.0", "0.2.1", 2);
    flow(&["update"], "0.136.0", "2.136.0", "0.2.3", 3);
}

#[test]
fn update_consumer_replaces_incompatible_provider() {
    flow(
        &["update", "flow-remove-types"],
        "0.136.0",
        "2.136.0",
        "0.2.1",
        2,
    );
}

#[test]
fn update_selected_workspace_retains_unselected_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let registry = Registry::start(
        &json!({"registry":[
            {"name":"a","version":"1.1.0"},{"name":"a","version":"1.0.0"},
            {"name":"b","version":"1.1.0"},{"name":"b","version":"1.0.0"}
        ]}),
        false,
    );
    write_package(root, &json!({"name":"app","workspaces":["packages/*"]}));
    for (member, name) in [("left", "a"), ("right", "b")] {
        write_package(
            &root.join("packages").join(member),
            &json!({"name":member,"version":"1.0.0","dependencies":{(name):"1.0.0"}}),
        );
    }
    let mut lock = run(root, &registry, &["install", "--lockfile-version=2"]);
    for (member, name) in [("left", "a"), ("right", "b")] {
        let loc = format!("packages/{member}");
        let mut manifest =
            json!({"name":member,"version":"1.0.0","dependencies":{(name):"^1.0.0"}});
        write_package(&root.join(&loc), &manifest);
        lock["packages"][&loc]["dependencies"] = manifest["dependencies"].take();
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    for args in [
        &["update", "-w", "left"][..],
        &["update", "a", "--workspace=left"],
    ] {
        let result = run(root, &registry, args);
        assert_eq!(result["lockfileVersion"], 2);
        assert_eq!(result["packages"]["node_modules/a"]["version"], "1.1.0");
        assert_eq!(
            result["packages"]["node_modules/b"],
            lock["packages"]["node_modules/b"]
        );
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    }
}

#[test]
fn update_named_transitive_only() {
    flow(&["update", "vlq"], "0.112.0", "2.112.0", "0.2.3", 2);
}

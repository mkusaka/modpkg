//! npm/cli workspaces/arborist/test/arborist/reify.js, save package.json on update.
//! The v2 workspaces-need-update fixture is reconstructed with local archive
//! URLs and integrity values, then compared to the npm v2 and v3 snapshots.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn registry() -> Registry {
    Registry::start(
        &json!({"registry":[
            {"name":"abbrev","version":"1.1.1","license":"ISC"},
            {"name":"abbrev","version":"1.0.4","license":"MIT"},
            {"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"},"license":"ISC"},
            {"name":"once","version":"1.3.2","dependencies":{"wrappy":"1"},"license":"ISC"},
            {"name":"wrappy","version":"1.0.2","license":"ISC"}
        ]}),
        false,
    )
}

fn run(root: &Path, registry: &Registry, args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "false")
        .args(args)
        .args([
            "--registry",
            &registry.url,
            "--cache",
            "cache",
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
}

fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn manifests(abbrev: &str, once: &str) -> Value {
    json!({
        "":{"workspaces":["a","b"],"dependencies":{"abbrev":abbrev}},
        "a":{"dependencies":{"abbrev":abbrev,"once":once}},
        "b":{"dependencies":{"abbrev":abbrev}},
        "node_modules/a":{"resolved":"a","link":true},
        "node_modules/b":{"resolved":"b","link":true}
    })
}

fn update_workspace(args: &[&str], save: bool, update_abbrev: bool, update_once: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspaces-need-update");
    let registry = registry();
    write_package(
        &root,
        &json!({"dependencies":{"abbrev":"1.0.4","once":"1.3.2"}}),
    );
    run(&root, &registry, &["install", "--package-lock-only"]);
    let lockpath = root.join("package-lock.json");
    let pinned = read(&lockpath);
    let mut entries = manifests("^1.0.4", "^1.3.2");
    for location in ["", "a", "b"] {
        write_package(&root.join(location), &entries[location]);
    }
    for name in ["abbrev", "once", "wrappy"] {
        let path = format!("node_modules/{name}");
        let mut record = pinned["packages"][&path].clone();
        record.as_object_mut().unwrap().shift_remove("license");
        entries[&path] = record;
    }
    let before = json!({"name":"workspaces-need-update","lockfileVersion":2,"requires":true,"packages":entries});
    fs::write(&lockpath, before.to_string()).unwrap();
    run(&root, &registry, args);
    let mut packages = manifests(
        if save && update_abbrev {
            "^1.1.1"
        } else {
            "^1.0.4"
        },
        if save && update_once {
            "^1.4.0"
        } else {
            "^1.3.2"
        },
    );
    for location in ["", "a", "b"] {
        assert_eq!(
            read(root.join(location).join("package.json")),
            packages[location],
            "{location}"
        );
    }
    if args.contains(&"--no-package-lock") {
        assert_eq!(fs::read_to_string(lockpath).unwrap(), before.to_string());
        return;
    }
    let all = update_once && update_abbrev;
    let actual = read(lockpath);
    let mut legacy = json!({
        "a":{"version":"file:a","requires":packages["a"]["dependencies"]},
        "b":{"version":"file:b","requires":packages["b"]["dependencies"]}
    });
    for (name, version, updated) in [
        (
            "abbrev",
            if update_abbrev { "1.1.1" } else { "1.0.4" },
            update_abbrev,
        ),
        (
            "once",
            if update_once { "1.4.0" } else { "1.3.2" },
            update_once,
        ),
        ("wrappy", "1.0.2", all),
    ] {
        let path = format!("node_modules/{name}");
        assert_eq!(
            read(root.join(&path).join("package.json"))["version"],
            version
        );
        let integrity = actual["packages"][&path]["integrity"].as_str().unwrap();
        assert!(integrity.starts_with("sha512-"));
        let entry = json!({"version":version,"resolved":format!("{}/{name}/-/{name}-{version}.tgz",registry.url),"integrity":integrity});
        packages[&path] = entry.clone();
        legacy[name] = entry;
        if updated {
            packages[&path]["license"] = "ISC".into();
        }
        if name == "once" {
            packages[&path]["dependencies"] = json!({"wrappy":"1"});
            legacy[name]["requires"] = json!({"wrappy":"1"});
        }
    }
    let mut expected = json!({"name":"workspaces-need-update","lockfileVersion":if all{3}else{2},"requires":true,"packages":packages});
    if !all {
        expected["dependencies"] = legacy;
    }
    assert_eq!(actual, expected);
}

#[test]
fn save_every_member() {
    update_workspace(&["update", "--save"], true, true, true);
}
#[test]
fn update_lock_only() {
    update_workspace(&["update", "--no-save"], false, true, true);
}
#[test]
fn disable_save_and_lock() {
    update_workspace(
        &["update", "--no-save", "--no-package-lock"],
        false,
        true,
        true,
    );
}
#[test]
fn shared_name() {
    update_workspace(&["update", "abbrev", "--save"], true, true, false);
}
#[test]
fn member_only_name() {
    update_workspace(&["update", "once", "--save"], true, false, true);
}

fn exact(installed: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let registry = registry();
    let manifest = json!({"dependencies":{"abbrev":"1.0.4"}});
    write_package(root, &manifest);
    if installed {
        run(root, &registry, &["install", "--lockfile-version=2"]);
    }
    run(root, &registry, &["update", "--save"]);
    assert_eq!(read(root.join("package.json")), manifest);
    assert_eq!(
        read(root.join("node_modules/abbrev/package.json"))["version"],
        "1.0.4"
    );
}
#[test]
fn preserve_exact_ranges() {
    exact(true);
}
#[test]
fn preserve_exact_ranges_missing_actual() {
    exact(false);
}

#[test]
fn exact_pin_only_protects_its_own_provider() {
    for (pin, expected) in [("1.1.1", "^1.0.4"), ("1.0.4", "^1.1.1")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"host","dependencies":{"abbrev":"^1.0.4","consumer":"1.0.0"}});
        write_package(root, &pkg);
        let registry = Registry::start(
            &json!({"registry":[
                {"name":"abbrev","version":"1.1.1"},
                {"name":"abbrev","version":"1.0.4"},
                {"name":"consumer","version":"1.0.0","dependencies":{"abbrev":pin}}
            ]}),
            false,
        );
        run(root, &registry, &["update", "--save"]);
        let pkgs = &read(root.join("package-lock.json"))["packages"];
        assert_eq!(pkgs["node_modules/abbrev"]["version"], "1.1.1");
        assert_eq!(pkgs["node_modules/consumer"]["dependencies"]["abbrev"], pin);
        let nested = pkgs.get("node_modules/consumer/node_modules/abbrev");
        assert_eq!(
            nested.and_then(|p| p["version"].as_str()),
            (pin == "1.0.4").then_some(pin)
        );
        assert_eq!(pkgs[""]["dependencies"]["abbrev"], expected);
        let host = read(root.join("package.json"));
        assert_eq!(host["dependencies"]["abbrev"], expected);
    }
}

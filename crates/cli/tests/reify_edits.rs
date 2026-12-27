//! npm/cli workspaces/arborist/test/arborist/reify.js. Registry fixtures are
//! served exclusively through an isolated loopback registry.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, registry: Option<&Registry>, args: &[&str]) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    command
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(args)
        .args([
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
            "--cache",
            "cache",
        ]);
    if let Some(registry) = registry {
        command
            .args(["--registry", &registry.url])
            .env("npm_config_offline", "false");
    } else {
        command.arg("--offline");
    }
    let out = command.output().unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
}
fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn update_one_global() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let modules = prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    });
    let registry = Registry::start(
        &json!({"registry":[
            {"name":"abbrev","version":"1.1.1"},
            {"name":"abbrev","version":"1.0.4"},
            {"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},
            {"name":"wrappy","version":"1.0.2"}
        ]}),
        false,
    );
    let global = |cmd: &str, name: &str| {
        run(
            root,
            Some(&registry),
            &[cmd, "--global", "--prefix", prefix.to_str().unwrap(), name],
        )
    };
    let abbrev = modules.join("abbrev/package.json");
    let once = modules.join("once/package.json");
    global("install", "abbrev@1.0.4");
    assert_eq!(read(&abbrev)["version"], "1.0.4");
    assert!(!once.exists());
    global("install", "once");
    assert_eq!(read(&abbrev)["version"], "1.0.4");
    assert_eq!(read(&once)["version"], "1.4.0");
    global("update", "abbrev");
    assert_eq!(read(&abbrev)["version"], "1.1.1");
    assert_eq!(read(&once)["version"], "1.4.0");
}

#[test]
fn keep_file_spec() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_package(root, &json!({}));
    write_package(
        &root.join("abbrev"),
        &json!({"name":"abbrev","version":"1.1.1"}),
    );
    for spec in ["file:abbrev", "abbrev"] {
        run(root, None, &["install", spec]);
        assert_eq!(
            read(root.join("package.json"))["dependencies"]["abbrev"],
            "file:abbrev"
        );
        assert!(root.join("node_modules/abbrev").is_symlink());
    }
}

#[test]
fn prerelease_latest_range() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_package(root, &json!({}));
    let registry = Registry::start(
        &json!({"registry":[
            {"name":"latest-is-prerelease","version":"1.0.0-beta-rc.3"},
            {"name":"latest-is-prerelease","version":"0.9.0"}
        ]}),
        false,
    );
    run(root, Some(&registry), &["install", "latest-is-prerelease"]);
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        "{\n  \"dependencies\": {\n    \"latest-is-prerelease\": \"^1.0.0-beta-rc.3\"\n  }\n}\n"
    );
}

fn removed_workspace(strategy: &str, update_manifest: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut manifest =
        json!({"name":"remove-ws","version":"1.0.0","workspaces":["packages/a","packages/b"]});
    write_package(root, &manifest);
    for name in ["a", "b"] {
        write_package(
            &root.join("packages").join(name),
            &json!({"name":name,"version":"1.0.0"}),
        );
    }
    let install = || run(root, None, &["install", "--install-strategy", strategy]);
    install();
    let lock = root.join("package-lock.json");
    assert_eq!(
        read(&lock)["packages"]["node_modules/b"]["resolved"],
        "packages/b"
    );
    fs::remove_dir_all(root.join("packages/b")).unwrap();
    if update_manifest {
        manifest["workspaces"] = json!(["packages/a"]);
        write_package(root, &manifest);
    }
    install();
    let result = read(lock);
    assert_eq!(result["packages"][""]["workspaces"], manifest["workspaces"]);
    assert_eq!(
        result["packages"]["node_modules/a"]["resolved"],
        "packages/a"
    );
    assert!(result["packages"].get("packages/b").is_none());
    assert!(result["packages"].get("node_modules/b").is_none());
    assert!(result["dependencies"].get("b").is_none());
    assert!(root.join("node_modules/b").symlink_metadata().is_err());
}

#[test]
fn removed_hoisted_stale() {
    removed_workspace("hoisted", false);
}
#[test]
fn removed_linked_stale() {
    removed_workspace("linked", false);
}
#[test]
fn removed_hoisted_updated() {
    removed_workspace("hoisted", true);
}
#[test]
fn removed_linked_updated() {
    removed_workspace("linked", true);
}

// Save scope follows incoming edges of the hoisted provider even when
// installation itself is filtered.
#[test]
fn filtered_update_saves_shared_ranges() {
    let registry = Registry::start(
        &json!({"registry":[{"name":"abbrev","version":"1.1.1"}]}),
        false,
    );
    for named in [false, true] {
        for flags in [&["-w", "a"][..], &["--no-workspaces"][..]] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let mut host = json!({"dependencies":{"abbrev":"^1.0.4"},"workspaces":["a","b"]});
            if named {
                host["name"] = json!("host");
            }
            write_package(root, &host);
            for name in ["a", "b"] {
                let pkg = json!({
                    "name":name,"version":"1.0.0","dependencies":{"abbrev":"^1.0.4"}
                });
                write_package(&root.join(name), &pkg);
            }
            let args = [&["update", "--save"][..], flags].concat();
            run(root, Some(&registry), &args);
            let lock = read(root.join("package-lock.json"));
            for loc in ["", "a", "b"] {
                let pkg = read(root.join(loc).join("package.json"));
                let deps = &lock["packages"][loc]["dependencies"];
                assert_eq!(pkg["dependencies"]["abbrev"], "^1.1.1", "{loc}");
                assert_eq!(deps["abbrev"], "^1.1.1", "{loc}");
            }
        }
    }
}

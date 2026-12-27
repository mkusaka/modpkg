//! Port of npm/cli workspaces/arborist/test/arborist/reify.js. Local archives
//! contain only synthetic lifecycle commands with deterministic exit status.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, registry: &Registry, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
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
            "--fetch-retries=0",
            "--no-audit",
            "--no-fund",
        ])
        .output()
        .unwrap()
}
fn read(file: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}
fn failing(event: &str) -> Value {
    let mut scripts = json!({});
    for phase in ["preinstall", "install", "postinstall"] {
        if phase == event || event == "allinstall" {
            scripts[phase] = json!("node -e \"process.exit(3)\"");
        }
    }
    json!({"name":format!("@isaacs/testing-fail-{event}"),"version":"1.0.0","scripts":scripts,"license":"ISC","bin":{"example":"bin.js"}})
}

fn required(event: &str, ignore: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let package = failing(event);
    let name = package["name"].as_str().unwrap();
    let location = format!("node_modules/{name}");
    let registry = Registry::start(&json!({"registry":[package]}), false);
    write_package(
        root,
        &json!({"name":format!("@isaacs/testing-prod-dep-{event}-fail"),"version":"1.0.1","license":"ISC","dependencies":{(name):"^1.0.0"}}),
    );
    let result = run(
        root,
        &registry,
        &[
            "install",
            if ignore {
                "--ignore-scripts"
            } else {
                "--dangerously-allow-all-scripts"
            },
        ],
    );
    assert_eq!(result.status.success(), ignore, "{result:?}");
    if ignore {
        let lock = read(root.join("package-lock.json"));
        assert_eq!(lock["packages"][""]["dependencies"][name], "^1.0.0");
        assert_eq!(lock["packages"][&location]["version"], "1.0.0");
        assert_ne!(lock["packages"][&location]["optional"], true);
        assert_eq!(
            read(root.join(&location).join("package.json"))["name"],
            name
        );
    } else {
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("ELIFECYCLE"),
            "{result:?}"
        );
        assert!(!root.join(&location).exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

fn optional(event: &str, meta: bool, save: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let missing = event == "tgz";
    let package = if missing {
        json!({"name":"@isaacs/testing-missing-tgz","version":"1.0.1"})
    } else {
        failing(event)
    };
    let leaf = package["name"].as_str().unwrap();
    let suffix = if missing {
        "tgz-missing".to_owned()
    } else {
        format!("{event}-fail")
    };
    let parent = format!("@isaacs/testing-prod-dep-{suffix}");
    let direct = if meta { parent.as_str() } else { leaf };
    let range = if meta || missing { "*" } else { "^1.0.0" };
    let mut manifest = json!({"name":format!("optional-{}dep-{suffix}",if meta{"meta"}else{""}),"version":"1.0.0","optionalDependencies":{(direct):range}});
    if missing && !meta {
        manifest["dependencies"] = manifest["optionalDependencies"].clone();
    }
    write_package(root, &manifest);
    let registry = Registry::start(
        &json!({"registry":[
        package,{"name":parent,"version":"1.0.1","dependencies":{(leaf):if missing{"*"}else{"^1.0.0"}}}
    ],"missingTarballs":if missing{vec![leaf]}else{vec![]}}),
        false,
    );
    // In npm's postinstall fixture this exact direct dependency is already
    // on disk. Updating it to the same version must not rerun the hook.
    let installed = event == "postinstall" && !meta;
    if installed {
        let before = run(root, &registry, &["install", "--ignore-scripts"]);
        assert!(before.status.success(), "{before:?}");
    }
    let result = run(
        root,
        &registry,
        &[
            "update",
            if save { "--save" } else { "--no-save" },
            "--dangerously-allow-all-scripts",
        ],
    );
    assert!(result.status.success(), "{result:?}");
    let expected = if save && range == "*" {
        "^1.0.1"
    } else {
        range
    };
    assert_eq!(
        read(root.join("package.json"))["optionalDependencies"][direct],
        expected
    );
    let lock = read(root.join("package-lock.json"));
    let hidden = read(root.join("node_modules/.package-lock.json"));
    assert_eq!(
        lock["packages"][""]["optionalDependencies"][direct],
        expected
    );
    for name in [leaf, direct] {
        let location = format!("node_modules/{name}");
        assert_eq!(lock["packages"][&location]["optional"], true);
        assert_eq!(root.join(&location).exists(), installed);
        assert_eq!(hidden["packages"].get(&location).is_some(), installed);
    }
    if !installed {
        for bin in ["example", "example.cmd", "example.ps1"] {
            assert!(
                root.join("node_modules/.bin")
                    .join(bin)
                    .symlink_metadata()
                    .is_err()
            );
        }
    }
}

#[test]
fn optional_dep_tgz_missing() {
    optional("tgz", false, false);
}

#[test]
fn optional_dep_preinstall_fail() {
    optional("preinstall", false, false);
}

#[test]
fn optional_dep_install_fail() {
    optional("install", false, false);
}

#[test]
fn optional_dep_postinstall_fail() {
    optional("postinstall", false, false);
}

#[test]
fn optional_dep_allinstall_fail() {
    optional("allinstall", false, false);
}

#[test]
fn optional_metadep_tgz_missing() {
    optional("tgz", true, false);
}

#[test]
fn optional_metadep_preinstall_fail() {
    optional("preinstall", true, false);
}

#[test]
fn optional_metadep_install_fail() {
    optional("install", true, false);
}

#[test]
fn optional_metadep_postinstall_fail() {
    optional("postinstall", true, false);
}

#[test]
fn optional_metadep_allinstall_fail() {
    optional("allinstall", true, false);
}

#[test]
fn optional_dep_tgz_missing_save() {
    optional("tgz", false, true);
}

#[test]
fn optional_dep_preinstall_fail_save() {
    optional("preinstall", false, true);
}

#[test]
fn optional_dep_install_fail_save() {
    optional("install", false, true);
}

#[test]
fn optional_dep_postinstall_fail_save() {
    optional("postinstall", false, true);
}

#[test]
fn optional_dep_allinstall_fail_save() {
    optional("allinstall", false, true);
}

#[test]
fn optional_metadep_tgz_missing_save() {
    optional("tgz", true, true);
}

#[test]
fn optional_metadep_preinstall_fail_save() {
    optional("preinstall", true, true);
}

#[test]
fn optional_metadep_install_fail_save() {
    optional("install", true, true);
}

#[test]
fn optional_metadep_postinstall_fail_save() {
    optional("postinstall", true, true);
}

#[test]
fn optional_metadep_allinstall_fail_save() {
    optional("allinstall", true, true);
}

#[test]
fn prod_dep_preinstall_fail() {
    required("preinstall", false);
}

#[test]
fn prod_dep_install_fail() {
    required("install", false);
}

#[test]
fn prod_dep_postinstall_fail() {
    required("postinstall", false);
}

#[test]
fn prod_dep_allinstall_fail() {
    required("allinstall", false);
}

#[test]
fn prod_dep_preinstall_fail_ignore() {
    required("preinstall", true);
}

#[test]
fn prod_dep_install_fail_ignore() {
    required("install", true);
}

#[test]
fn prod_dep_postinstall_fail_ignore() {
    required("postinstall", true);
}

#[test]
fn prod_dep_allinstall_fail_ignore() {
    required("allinstall", true);
}

// CLI regression in addition to the upstream snapshots. A lifecycle error
// must not drop required consumers of an otherwise optional dependency.
#[test]
fn shared_child_and_workspace_survive_failed_hook() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_package(
        root,
        &json!({"name":"host","workspaces":["member"],"dependencies":{"shared":"1"}}),
    );
    write_package(
        &root.join("member"),
        &json!({"name":"member","version":"1.0.0","optionalDependencies":{"addon":"1"}}),
    );
    let registry = Registry::start(
        &json!({"registry":[
            {"name":"shared","version":"1.0.0","bin":{"shared":"bin.js"}},
            {"name":"addon","version":"1.0.0","dependencies":{"shared":"1"},"bin":{"addon":"bin.js"},"scripts":{"postinstall":"node -e \"process.exit(3)\""}}
        ]}),
        false,
    );
    let result = run(
        root,
        &registry,
        &["install", "--dangerously-allow-all-scripts"],
    );
    assert!(result.status.success(), "{result:?}");
    let modules = root.join("node_modules");
    assert!(modules.join("member").is_symlink());
    assert!(!modules.join("addon").exists());
    assert!(modules.join(".bin/addon").symlink_metadata().is_err());
    assert!(modules.join(".bin/shared").is_file());
    let packages = read(modules.join(".package-lock.json"));
    assert!(packages["packages"].get("node_modules/addon").is_none());
    assert_eq!(
        packages["packages"]["node_modules/shared"]["version"],
        "1.0.0"
    );
}

#[test]
fn optional_hook_does_not_bypass_script_policy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let name = "@isaacs/testing-fail-install";
    write_package(
        root,
        &json!({"name":"host","optionalDependencies":{(name):"1"}}),
    );
    let registry = Registry::start(&json!({"registry":[failing("install")]}), false);
    let result = run(root, &registry, &["install", "--strict-allow-scripts"]);
    assert!(!result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("ESTRICTALLOWSCRIPTS"),
        "{result:?}"
    );
    let result = run(root, &registry, &["install"]);
    assert!(result.status.success(), "{result:?}");
    assert!(
        root.join("node_modules")
            .join(name)
            .join("package.json")
            .is_file()
    );
}

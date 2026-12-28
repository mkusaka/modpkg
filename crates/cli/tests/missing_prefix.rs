//! Port of npm/cli workspaces/arborist/test/arborist/reify.js, missing prefix.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::Registry;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, prefix: &Path, args: &[&str], registry: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root.join("home"))
        .env("USERPROFILE", root.join("home"))
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_offline", "false")
        .args(["install", "--prefix"])
        .arg(prefix)
        .args([
            "--registry",
            registry,
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
        ])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn new_prefix_installs() {
    let registry = Registry::start(
        &json!({"registry":[{"name":"abbrev","version":"1.1.1","license":"ISC"}]}),
        false,
    );
    for relative in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("package.json"), r#"{"name":"parent"}"#).unwrap();
        fs::write(root.join(".npmrc"), "package-lock-only=true\n").unwrap();
        let relative_path = Path::new("missing/path/to/root");
        let target = root.join(relative_path);
        let result = run(
            root,
            if relative { relative_path } else { &target },
            &["abbrev"],
            &registry.url,
        );
        assert!(result.status.success(), "{result:?}");
        assert!(!root.join("package-lock.json").exists());
        let manifest = json!({"dependencies":{"abbrev":"^1.1.1"}});
        assert_eq!(
            fs::read_to_string(target.join("package.json")).unwrap(),
            format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap())
        );
        let read = |name: &str| {
            serde_json::from_slice::<Value>(&fs::read(target.join(name)).unwrap()).unwrap()
        };
        let package = read("node_modules/abbrev/package.json");
        assert_eq!(package["name"], "abbrev");
        assert_eq!(package["version"], "1.1.1");
        let lock = read("package-lock.json");
        let integrity = lock["packages"]["node_modules/abbrev"]["integrity"]
            .as_str()
            .unwrap();
        assert!(integrity.starts_with("sha512-"));
        assert_eq!(
            lock,
            json!({"name":"root","lockfileVersion":3,"requires":true,"packages":{"":manifest,"node_modules/abbrev":{"version":"1.1.1","resolved":format!("{}/abbrev/-/abbrev-1.1.1.tgz",registry.url),"integrity":integrity,"license":"ISC"}}})
        );
    }
}

#[test]
fn dry_run_keeps_missing_prefix_absent() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = dir.path().join("missing/path/to/root");
    for flag in ["--dry-run", "--package-lock-only"] {
        for extra in [&[][..], &["--install-strategy=invalid"][..]] {
            let mut args = vec!["abbrev", flag, "--offline"];
            args.extend_from_slice(extra);
            let result = run(dir.path(), &prefix, &args, "https://registry.invalid/");
            assert!(!result.status.success(), "{result:?}");
            assert!(!dir.path().join("missing").exists());
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("ENOENT"),
                "{result:?}"
            );
        }
    }
}

#[test]
fn invalid_strategy_warns_before_a_normal_offline_install() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = dir.path().join("missing/path/to/root");
    let result = run(
        dir.path(),
        &prefix,
        &["abbrev", "--install-strategy=invalid", "--offline"],
        "https://registry.invalid/",
    );
    assert!(!result.status.success(), "{result:?}");
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(
        stderr.starts_with(concat!(
            "mod warn invalid config install-strategy=\"invalid\" set in command line options\n",
            "mod warn invalid config Must be one of: hoisted, nested, shallow, linked\n"
        )),
        "{stderr}"
    );
    assert!(stderr.contains("ENOTCACHED"), "{stderr}");
    assert!(prefix.is_dir());
    assert!(!prefix.join("package-lock.json").exists());
}

#[test]
fn bare_new_prefix_creates_only_lock() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("missing/path/to/root");
    let result = run(
        dir.path(),
        &target,
        &["--offline"],
        "https://registry.invalid/",
    );
    assert!(result.status.success(), "{result:?}");
    assert!(!target.join("node_modules").exists());
    assert!(!target.join("package.json").exists());
    let lock: Value =
        serde_json::from_slice(&fs::read(target.join("package-lock.json")).unwrap()).unwrap();
    assert_eq!(
        lock,
        json!({"name":"root","lockfileVersion":3,"requires":true,"packages":{}})
    );
}

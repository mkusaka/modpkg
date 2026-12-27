//! npm/cli workspaces/arborist/test/arborist/reify.js (ISC).
//! Preserve the original selectors and versions. Replace only network-specific
//! provenance with the loopback fixture's archive URLs and digests.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("../../arborist/tests/fixtures/yarn/yarn-lock-mkdirp.txt");
const EXPECTED: &str = include_str!("fixtures/yarn-add.txt");
const LOCK: &str = include_str!("fixtures/yarn-lock-only.json");
const NPM: &str = "https://registry.npmjs.org";

fn registry() -> Registry {
    Registry::start(
        &json!({"registry":[
            {"name":"mkdirp","version":"1.0.4","license":"MIT"},
            {"name":"mkdirp","version":"1.0.2","license":"MIT",
                "bin":{"mkdirp":"bin.js"},"engines":{"node":">=10"}},
            {"name":"abbrev","version":"1.1.1","license":"ISC"}
        ]}),
        false,
    )
}

fn run(root: &Path, registry: &Registry, args: &[&str]) {
    // Keep the SHA-512 cache paths short on Windows. The long project
    // basename is part of npm's lockfile snapshot and must stay intact.
    let cache = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "false")
        .args(args)
        .args(["--registry", &registry.url, "--cache"])
        .arg(cache.path())
        .args(["--no-audit", "--no-fund", "--ignore-scripts"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{root:?} {args:?}: {output:?}");
}

fn read(root: &Path, path: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
}

fn setup(root: &Path, registry: &Registry) -> (String, Value) {
    // Bootstrap digest values from an independent exact-version install.
    let tmp = tempfile::tempdir().unwrap();
    write_package(
        tmp.path(),
        &json!({"dependencies":{"mkdirp":"1.0.2","abbrev":"1.1.1"}}),
    );
    run(tmp.path(), registry, &["install", "--package-lock-only"]);
    let pins = read(tmp.path(), "package-lock.json");
    let expected: Value = serde_json::from_str(LOCK).unwrap();
    let mut yarn = SOURCE.to_owned();
    let mut rendered = EXPECTED.replace("\r\n", "\n").replace(NPM, &registry.url);
    let mut lock = expected.clone();
    for name in ["abbrev", "mkdirp"] {
        let location = format!("node_modules/{name}");
        let digest = pins["packages"][&location]["integrity"].as_str().unwrap();
        let key = format!("{name}@");
        let old = EXPECTED
            .split(key.as_str())
            .nth(1)
            .unwrap()
            .split("  integrity ")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap();
        rendered = rendered.replace(old, digest);
        if name == "mkdirp" {
            yarn = yarn.replace(old, digest);
            let entry = &mut lock["packages"][&location];
            entry["integrity"] = digest.into();
            let url = entry["resolved"]
                .as_str()
                .unwrap()
                .replace(NPM, &registry.url);
            entry["resolved"] = url.into();
            // The shared mock registry includes an executable bin.js.
            entry["bin"]["mkdirp"] = "bin.js".into();
        }
    }
    write_package(root, &expected["packages"][""]);
    fs::write(root.join("yarn.lock"), yarn).unwrap();
    (rendered, lock)
}

#[test]
fn update_yarn_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let registry = registry();
    let (expected, _) = setup(root, &registry);
    run(root, &registry, &["install", "abbrev"]);
    let lock = read(root, "package-lock.json");
    let deps = json!({"mkdirp":"^1.0.2","abbrev":"^1.1.1"});
    assert_eq!(lock["packages"][""]["dependencies"], deps);
    assert_eq!(read(root, "package.json")["dependencies"], deps);
    assert_eq!(lock["packages"].as_object().unwrap().len(), 3);
    for (name, version) in [("mkdirp", "1.0.2"), ("abbrev", "1.1.1")] {
        let location = format!("node_modules/{name}");
        let url = format!("{}/{name}/-/{name}-{version}.tgz", registry.url);
        assert_eq!(lock["packages"][&location]["version"], version);
        assert_eq!(lock["packages"][&location]["resolved"], url);
        let data = read(root, &format!("{location}/package.json"));
        assert_eq!(data["name"], name);
        assert_eq!(data["version"], version);
    }
    assert_eq!(
        fs::read_to_string(root.join("yarn.lock")).unwrap(),
        expected
    );
}

#[test]
fn yarn_lock_mkdirp() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp
        .path()
        .join("tap-testdir-reify-just-the-lockfile-yarn-lock-mkdirp");
    let registry = registry();
    let (_, expected) = setup(&root, &registry);
    run(&root, &registry, &["install", "--package-lock-only"]);
    assert!(!root.join("node_modules").exists());
    assert_eq!(read(&root, "package-lock.json"), expected);
}

#[test]
fn npm_lock_and_ci_take_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let registry = registry();
    write_package(root, &json!({"dependencies":{"mkdirp":"^1.0.2"}}));
    run(root, &registry, &["install", "--package-lock-only"]);
    let path = root.join("yarn.lock");
    assert!(!path.exists());
    let bytes = fs::read(root.join("package-lock.json")).unwrap();
    fs::write(&path, SOURCE).unwrap();
    for args in [&["install", "--package-lock-only"][..], &["ci"][..]] {
        run(root, &registry, args);
        assert_eq!(fs::read_to_string(&path).unwrap(), SOURCE);
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), bytes);
    }
    let pkg = read(root, "node_modules/mkdirp/package.json");
    assert_eq!(pkg["version"], "1.0.4");
}

#[test]
fn unsupported_companion_is_untouched() {
    let registry = registry();
    for text in [
        "# yarn lockfile v1\nbroken\n",
        "__metadata:\n  version: 8\n",
        SOURCE,
    ] {
        let tmp = tempfile::tempdir().unwrap();
        write_package(tmp.path(), &json!({"dependencies":{"abbrev":"1.1.1"}}));
        let path = tmp.path().join("yarn.lock");
        fs::write(&path, text).unwrap();
        run(tmp.path(), &registry, &["install", "--package-lock-only"]);
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
}

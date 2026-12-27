//! Port of npm/cli workspaces/arborist/test/arborist/reify.js manifest and
//! lockfile snapshots. Only the local registry origin and archive SRI vary.
#[path = "support/isolated_registry.rs"]
mod registry;

use registry::Registry;
use serde_json::{Value, json};
use std::{fs, process::Command};

struct Fixture {
    dir: tempfile::TempDir,
    registry: Registry,
}
impl Fixture {
    fn new(manifest: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("package.json"), manifest).unwrap();
        let registry = Registry::start(
            &json!({"registry":[
                {"name":"abbrev","version":"1.1.1","license":"ISC"},
                {"name":"abbrev","version":"1.0.4","license":"MIT"},
                {"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},
                {"name":"wrappy","version":"1.0.2"}
            ]}),
            false,
        );
        Self { dir, registry }
    }
    fn run(&self, args: &[&str]) {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(self.dir.path())
            .env("HOME", self.dir.path())
            .env("USERPROFILE", self.dir.path())
            .env("npm_config_offline", "false")
            .args(args)
            .args([
                "--registry",
                &self.registry.url,
                "--cache",
                "cache",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.path().join(name)).unwrap()
    }
    fn expect_lock(&self, root: Value, version: &str, indent: &str) {
        let source = self.read("package-lock.json");
        let data: Value = serde_json::from_str(&source).unwrap();
        let integrity = data["packages"]["node_modules/abbrev"]["integrity"]
            .as_str()
            .unwrap();
        assert!(integrity.starts_with("sha512-"));
        let expected = json!({
            "name":root["name"], "version":root["version"], "lockfileVersion":3, "requires":true,
            "packages":{"":root,"node_modules/abbrev":{
                "version":version,
                "resolved":format!("{}/abbrev/-/abbrev-{version}.tgz",self.registry.url),
                "integrity":integrity,
                "license":if version=="1.0.4" {"MIT"} else {"ISC"}
            }}
        });
        let pretty = serde_json::to_string_pretty(&expected).unwrap();
        let mut snapshot = String::new();
        for line in pretty.lines() {
            let body = line.trim_start();
            snapshot.push_str(&indent.repeat((line.len() - body.len()) / 2));
            snapshot.push_str(body);
            snapshot.push('\n');
        }
        assert_eq!(source, snapshot);
    }
}

#[test]
fn tab_indentation() {
    let manifest = "{\n\t\"name\": \"tab-indented-package-json\",\n\t\"version\": \"1.0.0\",\n\t\"dependencies\": {\n\t\t\"abbrev\": \"^1.0.0\"\n\t}\n}\n";
    let project = Fixture::new(manifest);
    project.run(&["install"]);
    assert_eq!(project.read("package.json"), manifest);
    project.expect_lock(serde_json::from_str(manifest).unwrap(), "1.1.1", "\t");
}

#[test]
fn bin_and_funding_shorthands() {
    let manifest=json!({"name":"package-json-shorthands","version":"1.0.0","bin":"./index.js","main":"./index.js","funding":"https://example.com"}).to_string();
    let project = Fixture::new(&manifest);
    project.run(&["install"]);
    assert_eq!(project.read("package.json"), manifest);
}

#[test]
fn sorted_dependencies() {
    let project = Fixture::new(r#"{"name":"multiple-pkgs"}"#);
    project.run(&["install", "wrappy", "abbrev"]);
    assert_eq!(
        project.read("package.json"),
        r#"{"name":"multiple-pkgs","dependencies":{"abbrev":"^1.1.1","wrappy":"^1.0.2"}}"#
    );
    project.run(&["install", "once"]);
    assert_eq!(
        project.read("package.json"),
        r#"{"name":"multiple-pkgs","dependencies":{"abbrev":"^1.1.1","once":"^1.4.0","wrappy":"^1.0.2"}}"#
    );
}

#[test]
fn update_all_root_metadata() {
    let name = "save-package-lock-after-update-test";
    let project = Fixture::new(&json!({"name":name,"version":"1.0.0"}).to_string());
    project.run(&["install", "abbrev@1.0.4"]);
    let root = json!({"name":name,"version":"1.0.0","dependencies":{"abbrev":"^1.0.4"}});
    project.expect_lock(root.clone(), "1.0.4", "  ");
    project.run(&["update"]);
    project.expect_lock(root, "1.1.1", "  ");
}

#[test]
fn dry_run_preserves_both_locks() {
    let project = Fixture::new(r#"{"name":"dry-run-update-lockfile-test","version":"1.0.0"}"#);
    project.run(&["install", "abbrev@1.0.4"]);
    let locks = || {
        [
            project.read("package-lock.json"),
            project.read("node_modules/.package-lock.json"),
        ]
    };
    let before = locks();
    project.run(&["update", "--dry-run"]);
    assert_eq!(locks(), before);
}

// npm/arborist#70. Build the v1 fixture against these exact loopback
// archives so its recorded integrity values remain usable during promotion.
#[test]
fn promote_v1_transitive() {
    let project = Fixture::new(r#"{"dependencies":{"once":"^1.4.0"}}"#);
    project.run(&["install", "--lockfile-version=1", "--package-lock-only"]);
    let lock: Value = serde_json::from_str(&project.read("package-lock.json")).unwrap();
    assert_eq!(lock["lockfileVersion"], 1);
    assert_eq!(lock["dependencies"]["once"]["requires"]["wrappy"], "1");
    assert_eq!(lock["dependencies"]["wrappy"]["version"], "1.0.2");
    project.run(&["install", "wrappy"]);
    assert_eq!(
        project.read("package.json"),
        r#"{"dependencies":{"once":"^1.4.0","wrappy":"^1.0.2"}}"#
    );
}

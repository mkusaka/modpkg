//! npm/cli workspaces/arborist/test/arborist/reify.js, bin links and global
//! layout. The bin fixtures are inert scripts, never executed in these tests.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::json;
use std::{fs, path::Path, process::Command};

struct Project {
    dir: tempfile::TempDir,
    registry: Registry,
}
impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::start(
            &json!({"registry":[
                {"name":"rimraf","version":"2.7.1","bin":{"rimraf":"bin.js"},"dependencies":{"glob":"^7.1.3"}},
                {"name":"glob","version":"7.1.3"},
                {"name":"semver","version":"6.3.0","bin":{"semver":"bin.js"}}
            ]}),
            false,
        );
        Self { dir, registry }
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn run(&self, args: &[&str], global: bool) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(self.root())
            .env("HOME", self.root())
            .env("USERPROFILE", self.root())
            .env("npm_config_offline", "false")
            .args(args)
            .args([
                "--registry",
                &self.registry.url,
                "--cache",
                "cache",
                "--no-fund",
                "--no-audit",
                "--ignore-scripts",
            ]);
        if global {
            cmd.args(["--global", "--prefix"])
                .arg(self.root().join("prefix"));
        }
        if args[0] == "uninstall" {
            cmd.arg("--offline");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
    }
}

fn contents(dir: &Path, expected: &[&str]) {
    let mut entries = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    entries.sort();
    assert_eq!(entries, expected);
}

fn check_bin(dir: &Path, name: &str, expected: bool) {
    let extensions = if cfg!(windows) {
        &["", ".cmd", ".ps1"][..]
    } else {
        &[""][..]
    };
    for suffix in extensions {
        let path = dir.join(format!("{name}{suffix}"));
        if expected {
            assert!(path.is_file(), "{}", path.display());
        } else {
            assert!(path.symlink_metadata().is_err(), "{}", path.display());
        }
    }
}

#[test]
fn add_remove_bin() {
    let p = Project::new();
    write_package(p.root(), &json!({}));
    let bins = p.root().join("node_modules/.bin");
    p.run(&["install", "rimraf@2.7.1"], false);
    check_bin(&bins, "rimraf", true);
    p.run(&["uninstall", "rimraf"], false);
    check_bin(&bins, "rimraf", false);
}

#[test]
fn shallow_bins() {
    let p = Project::new();
    let modules = p.root().join("node_modules");
    p.run(
        &["install", "rimraf@2", "--install-strategy=shallow"],
        false,
    );
    check_bin(&modules.join(".bin"), "rimraf", true);
    contents(&modules, &[".bin", ".package-lock.json", "rimraf"]);
    assert!(
        modules
            .join("rimraf/node_modules/glob/package.json")
            .is_file()
    );
}

#[test]
fn global_sequence() {
    let p = Project::new();
    let prefix = p.root().join("prefix");
    let modules = prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    });
    let bins = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("bin")
    };
    fs::create_dir_all(modules.parent().unwrap()).unwrap();
    p.run(&["install", "rimraf@2"], true);
    check_bin(&bins, "rimraf", true);
    contents(&modules, &["rimraf"]);
    p.run(&["install", "semver@6.3.0"], true);
    check_bin(&bins, "rimraf", true);
    check_bin(&bins, "semver", true);
    contents(&modules, &["rimraf", "semver"]);
    p.run(&["uninstall", "semver"], true);
    check_bin(&bins, "rimraf", true);
    check_bin(&bins, "semver", false);
    contents(&modules, &["rimraf"]);
    p.run(&["uninstall", "rimraf"], true);
    check_bin(&bins, "rimraf", false);
    check_bin(&bins, "semver", false);
    contents(&modules, &[]);
    p.run(&["install", "rimraf@2", "--no-bin-links"], true);
    check_bin(&bins, "rimraf", false);
    check_bin(&bins, "semver", false);
    contents(&modules, &["rimraf"]);
}

//! Workspace mutation and selection from npm/cli Arborist test/arborist/reify.js.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, process::Command};

struct Project {
    dir: tempfile::TempDir,
    registry: Registry,
}
impl Project {
    fn new(pkg: Value, members: &[(&str, Value)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_package(root, &pkg);
        for (name, manifest) in members {
            write_package(&root.join("packages").join(name), manifest);
        }
        let registry = Registry::start(
            &json!({"registry":[
                {"name":"mkdirp","version":"1.0.4"},
                {"name":"mkdirp","version":"0.5.5","dependencies":{"minimist":"^1.2.5"}},
                {"name":"mkdirp","version":"0.5.0","dependencies":{"minimist":"0.0.8"}},
                {"name":"minimist","version":"1.2.5"},
                {"name":"minimist","version":"0.0.8"},
                {"name":"abbrev","version":"1.1.1"},
                {"name":"abbrev","version":"1.0.4"},
                {"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}},
                {"name":"wrappy","version":"1.0.2"},
                {"name":"semver","version":"7.3.2"}
            ]}),
            false,
        );
        Self { dir, registry }
    }

    fn run(&self, args: &[&str]) {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(self.dir.path())
            .env("HOME", self.dir.path())
            .env("npm_config_offline", "false")
            .args(args)
            .args([
                "--registry",
                &self.registry.url,
                "--cache",
                "cache",
                "--ignore-scripts",
                "--no-fund",
                "--no-audit",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
    }

    fn read(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.dir.path().join(name)).unwrap()).unwrap()
    }

    fn version(&self, loc: &str, expected: Option<&str>) {
        if let Some(version) = expected {
            assert_eq!(
                self.read(&format!("{loc}/package.json"))["version"],
                version,
                "{loc}"
            );
            assert_eq!(
                self.read("package-lock.json")["packages"][loc]["version"],
                version,
                "{loc}"
            );
        } else {
            assert!(
                self.dir.path().join(loc).symlink_metadata().is_err(),
                "unexpected {loc}"
            );
        }
    }

    fn mkdirp(full: bool) -> Self {
        let p = Self::new(
            json!({"workspaces":["packages/*"],"dependencies":{"mkdirp":"^1.0.4"}}),
            &[
                (
                    "a",
                    json!({"name":"a","version":"1.2.3","dependencies":{"mkdirp":"^0.5.0"}}),
                ),
                ("b", json!({"name":"b","version":"1.2.3"})),
            ],
        );
        if full {
            p.run(&["install"]);
        }
        p
    }
    fn layout(&self, root: bool, a: bool, b: bool) {
        self.version("node_modules/mkdirp", root.then_some("1.0.4"));
        self.version("packages/a/node_modules/mkdirp", a.then_some("0.5.5"));
        self.version("packages/b/node_modules/mkdirp", b.then_some("0.5.0"));
        self.version("node_modules/minimist", a.then_some("1.2.5"));
        self.version("packages/b/node_modules/minimist", b.then_some("0.0.8"));
        // A fresh filtered install records the unselected workspace's
        // transitive dependency without materializing it on disk.
        let lock = self.read("package-lock.json");
        assert_eq!(
            lock["packages"]["node_modules/minimist"]["version"].as_str(),
            (a || b).then_some("1.2.5")
        );
    }
    fn declaration(&self, name: &str, version: Option<&str>) {
        let loc = format!("packages/{name}");
        assert_eq!(
            self.read(&format!("{loc}/package.json"))["dependencies"]["mkdirp"].as_str(),
            version
        );
        assert_eq!(
            self.read("package-lock.json")["packages"][loc]["dependencies"]["mkdirp"].as_str(),
            version
        );
    }
}
#[test]
fn no_args() {
    let p = Project::mkdirp(true);
    p.layout(true, true, false);
    p.declaration("a", Some("^0.5.0"));
}
fn add(full: bool) {
    let p = Project::mkdirp(full);
    p.run(&["install", "mkdirp@0.5.0", "-w", "b"]);
    p.layout(full, full, true);
    p.declaration("b", Some("^0.5.0"));
    if !full {
        p.version("node_modules/a", None);
    }
}
#[test]
fn add_to_b() {
    add(true);
}
#[test]
fn add_to_b_empty() {
    add(false);
}
fn remove(full: bool) {
    let p = Project::mkdirp(full);
    p.run(&["uninstall", "mkdirp", "-w", "a"]);
    p.layout(full, false, false);
    p.declaration("a", None);
    if !full {
        p.version("node_modules/b", None);
    }
}
#[test]
fn remove_from_a() {
    remove(true);
}
#[test]
fn remove_from_a_empty() {
    remove(false);
}
fn upgrade(full: bool) {
    let p = Project::mkdirp(full);
    p.run(&["install", "mkdirp@1", "-w", "a"]);
    p.layout(true, false, false);
    p.declaration("a", Some("^1.0.4"));
    if !full {
        p.version("node_modules/b", None);
    }
}
#[test]
fn dedupe_on_root() {
    upgrade(true);
}
#[test]
fn dedupe_on_root_empty() {
    upgrade(false);
}
#[test]
fn add_a_to_root() {
    let p = Project::mkdirp(true);
    p.run(&["install", "a", "--lockfile-version=3"]);
    assert_eq!(
        p.read("package.json"),
        json!({"dependencies":{"a":"^1.2.3","mkdirp":"^1.0.4"},"workspaces":["packages/*"]})
    );
    assert_eq!(
        p.read("package-lock.json")["packages"]["node_modules/a"],
        json!({"resolved":"packages/a","link":true})
    );
    p.layout(true, true, false);
}

fn filter(include: bool) {
    let p = Project::new(
        json!({"dependencies":{"once":""},"workspaces":["packages/*"]}),
        &[
            (
                "a",
                json!({"name":"a","version":"1.0.1","dependencies":{"abbrev":""}}),
            ),
            (
                "b",
                json!({"name":"b","version":"9.8.1","dependencies":{"semver":""}}),
            ),
        ],
    );
    if include {
        p.run(&["install", "-w", "a", "--include-workspace-root"]);
    } else {
        p.run(&["install", "--workspaces=false"]);
    }
    p.version("node_modules/semver", None);
    p.version("node_modules/abbrev", include.then_some("1.1.1"));
    p.version("node_modules/once", Some("1.4.0"));
    p.version("node_modules/wrappy", Some("1.0.2"));
}
#[test]
fn include_workspace_root() {
    filter(true);
}
#[test]
fn no_workspace() {
    filter(false);
}
#[test]
fn newer_workspace_spec_retains_existing_version() {
    let p = Project::new(
        json!({"workspaces":["packages/*"],"overrides":{"doesnt-matter-can-be-anything":"1.2.3"}}),
        &[
            ("my-cool-package", json!({})),
            ("another-cool-package", json!({})),
        ],
    );
    let root = "node_modules/abbrev";
    let nested = "packages/another-cool-package/node_modules/abbrev";
    for (name, version) in [
        ("my-cool-package", "1.0.4"),
        ("another-cool-package", "1.1.1"),
        ("another-cool-package", "1.0.4"),
    ] {
        p.run(&[
            "install",
            &format!("abbrev@{version}"),
            "--save-exact",
            "-w",
            name,
        ]);
        p.version(root, Some("1.0.4"));
        p.version(nested, (version == "1.1.1").then_some("1.1.1"));
        assert_eq!(
            p.read(&format!("packages/{name}/package.json"))["dependencies"],
            json!({"abbrev":version})
        );
    }
}

#[test]
fn project_config_and_cli_switches_select_the_same_frozen_and_editable_trees() {
    for command in ["ci", "install"] {
        for configured in [false, true] {
            let p = Project::new(
                json!({"dependencies":{"once":"1.4.0"},"workspaces":["packages/*"]}),
                &[(
                    "a",
                    json!({"name":"a","version":"1.0.0","dependencies":{"abbrev":"1.1.1"}}),
                )],
            );
            p.run(&["install", "--package-lock-only"]);
            let root = p.dir.path();
            assert_eq!(
                p.read("package-lock.json")["packages"]["node_modules/abbrev"]["version"],
                "1.1.1"
            );
            fs::write(root.join(".npmrc"), format!("workspaces={configured}\n")).unwrap();
            if configured {
                p.run(&[command, "--no-workspaces"]);
            } else {
                p.run(&[command]);
            }
            p.version("node_modules/once", Some("1.4.0"));
            p.version("node_modules/wrappy", Some("1.0.2"));
            p.version("node_modules/abbrev", None);
            p.version("node_modules/a", None);
            p.run(&[command, "--workspaces", "--include-workspace-root"]);
            p.version("node_modules/once", Some("1.4.0"));
            p.version("node_modules/abbrev", Some("1.1.1"));
            assert!(root.join("node_modules/a/package.json").is_file());
        }
    }
}

#[test]
fn named_project_config_limits_frozen_install_to_the_member_graph() {
    let p = Project::new(
        json!({"dependencies":{"once":"1.4.0"},"workspaces":["packages/*"]}),
        &[
            (
                "a",
                json!({"name":"a","version":"1.0.0","dependencies":{"abbrev":"1.1.1"}}),
            ),
            (
                "b",
                json!({"name":"b","version":"1.0.0","dependencies":{"semver":"7.3.2"}}),
            ),
        ],
    );
    p.run(&["install", "--package-lock-only"]);
    let root = p.dir.path();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    p.run(&["ci"]);
    p.version("node_modules/abbrev", Some("1.1.1"));
    p.version("node_modules/semver", None);
    p.version("node_modules/once", None);
    assert!(root.join("node_modules/a/package.json").is_file());
    p.version("node_modules/b", None);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
}

#[test]
fn configured_install_edits_only_the_requested_member_manifest() {
    let p = Project::mkdirp(false);
    let root = p.dir.path();
    let host = fs::read(root.join("package.json")).unwrap();
    let other = fs::read(root.join("packages/a/package.json")).unwrap();
    fs::write(root.join(".npmrc"), "workspace[]=b\n").unwrap();
    p.run(&["install", "mkdirp@0.5.0"]);
    p.declaration("b", Some("^0.5.0"));
    p.layout(false, false, true);
    p.version("node_modules/a", None);
    assert_eq!(fs::read(root.join("package.json")).unwrap(), host);
    assert_eq!(
        fs::read(root.join("packages/a/package.json")).unwrap(),
        other
    );
}

#[test]
fn linked_workspace_selection_scopes_disk_changes_but_not_the_ideal_lock() {
    let p = Project::new(
        json!({"dependencies":{"once":"1.4.0","abbrev":"1.1.1"},"workspaces":["packages/*"]}),
        &[
            (
                "a",
                json!({"name":"a","version":"1.0.0","dependencies":{"abbrev":"1.1.1"}}),
            ),
            (
                "b",
                json!({"name":"b","version":"1.0.0","dependencies":{"semver":"7.3.2"}}),
            ),
        ],
    );
    p.run(&["install", "--package-lock-only"]);
    let root = p.dir.path();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let hidden = root.join("node_modules/.package-lock.json");
    p.run(&["ci", "--install-strategy=linked", "--workspace=a"]);
    let selected = fs::read(&hidden).unwrap();
    let a = "packages/a/node_modules/abbrev";
    let b = "packages/b/node_modules/semver";
    assert_eq!(p.read(&format!("{a}/package.json"))["version"], "1.1.1");
    p.version(b, None);
    p.version("node_modules/once", None);
    p.version("node_modules/abbrev", None);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);

    p.run(&["ci", "--install-strategy=linked"]);
    assert_eq!(p.read(&format!("{b}/package.json"))["version"], "7.3.2");
    assert_eq!(p.read("node_modules/once/package.json")["version"], "1.4.0");
    assert_eq!(
        p.read("node_modules/abbrev/package.json")["version"],
        "1.1.1"
    );
    assert_eq!(fs::read(&hidden).unwrap(), selected);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);

    let links = ["node_modules/abbrev", "node_modules/once", a, b];
    let targets = links.map(|path| fs::read_link(root.join(path)).unwrap());
    p.run(&["install", "--install-strategy=linked", "--workspace=a"]);
    for (path, target) in links.into_iter().zip(targets) {
        let actual = fs::read_link(root.join(path)).unwrap();
        assert_eq!(actual.as_os_str(), target.as_os_str(), "{path}");
        assert!(root.join(path).join("package.json").is_file(), "{path}");
    }
    assert_eq!(fs::read(hidden).unwrap(), selected);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
}

#[test]
fn linked_root_inclusion_preserves_an_existing_unselected_member_link() {
    let replay = |oracle: Option<std::ffi::OsString>| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_package(
            root,
            &json!({"name":"project","version":"1.0.0","workspaces":["packages/*"],
                "dependencies":{"b":"1.0.0"}}),
        );
        for name in ["a", "b"] {
            write_package(
                &root.join("packages").join(name),
                &json!({"name":name,"version":"1.0.0"}),
            );
        }
        let mut states = vec![];
        for flags in [&[][..], &["-w", "a", "--include-workspace-root"]] {
            let mut cmd = if let Some(path) = &oracle {
                let mut node = Command::new("node");
                node.arg(path);
                node
            } else {
                Command::new(env!("CARGO_BIN_EXE_mod"))
            };
            let output = cmd
                .current_dir(root)
                .env("HOME", root)
                .env("npm_config_update_notifier", "false")
                .args(["install", "--install-strategy=linked", "--offline"])
                .args(["--no-audit", "--no-fund", "--ignore-scripts"])
                .args(flags)
                .output()
                .unwrap();
            assert!(output.status.success(), "{flags:?} {output:?}");
            let link = root.join("node_modules/b");
            assert_eq!(
                link.canonicalize().unwrap(),
                root.join("packages/b").canonicalize().unwrap()
            );
            assert!(!root.join("node_modules/a").is_symlink());
            states.push((
                fs::read_link(link).unwrap(),
                fs::read(root.join("package-lock.json")).unwrap(),
                fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
            ));
        }
        states
    };
    let actual = replay(None);
    assert_eq!(actual[0], actual[1]);
    if let Some(path) = std::env::var_os("MODPKG_NPM_ORACLE") {
        assert_eq!(actual, replay(Some(path)));
    }
}

#[test]
fn omitted_workspace_edge_does_not_stage_a_store_package_for_an_unselected_owner() {
    let p = shared_optional_project();
    p.run(&["install", "--package-lock-only"]);
    let root = p.dir.path();
    let public = fs::read(root.join("package-lock.json")).unwrap();
    let args = [
        "ci",
        "--install-strategy=linked",
        "-w",
        "a",
        "--omit=optional",
    ];
    p.run(&args);
    assert!(root.join("packages/a/node_modules/semver").is_symlink());
    p.version("packages/a/node_modules/abbrev", None);
    p.version("node_modules/abbrev", None);
    let store = root.join("node_modules/.store");
    let installed = || {
        fs::read_dir(&store).unwrap().any(|entry| {
            entry
                .unwrap()
                .path()
                .join("node_modules/abbrev/package.json")
                .is_file()
        })
    };
    assert!(!installed());
    let hidden = root.join("node_modules/.package-lock.json");
    let scoped = fs::read(&hidden).unwrap();
    p.run(&[&args[..], &["--include-workspace-root"]].concat());
    assert!(installed());
    assert!(root.join("node_modules/abbrev").is_symlink());
    p.version("packages/a/node_modules/abbrev", None);
    assert_eq!(fs::read(hidden).unwrap(), scoped);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), public);
}

fn shared_optional_project() -> Project {
    Project::new(
        json!({"dependencies":{"abbrev":"1.1.1"},"workspaces":["packages/*"]}),
        &[(
            "a",
            json!({"name":"a","version":"1.0.0","dependencies":{"semver":"7.3.2"},
                "optionalDependencies":{"abbrev":"1.1.1"}}),
        )],
    )
}

#[test]
fn linked_workspace_previews_report_only_reachable_store_packages() {
    let p = shared_optional_project();
    p.run(&["install", "--package-lock-only"]);
    let root = p.dir.path();
    let canonical = root.canonicalize().unwrap();
    let files = [
        "package.json",
        "package-lock.json",
        "packages/a/package.json",
    ];
    let snapshot = || files.map(|name| fs::read(root.join(name)).unwrap());
    let before = snapshot();
    let preview = |mut cmd: Command, action: &str, flags: &[&str]| {
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("npm_config_update_notifier", "false")
            .args([action, "--dry-run", "--json", "--install-strategy=linked"])
            .args(["--registry", &p.registry.url, "--cache", "cache"])
            .args(["--offline", "--ignore-scripts", "--no-fund", "--no-audit"])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{action} {flags:?}: {out:?}");
        assert_eq!(snapshot(), before);
        for path in ["node_modules", "packages/a/node_modules"] {
            assert!(root.join(path).symlink_metadata().is_err(), "{path}");
        }
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    for action in ["ci", "install"] {
        for (flags, names) in [
            (vec!["-w", "a", "--omit=optional"], vec!["semver"]),
            (
                vec!["-w", "a", "--omit=optional", "--include-workspace-root"],
                vec!["abbrev", "semver"],
            ),
            (vec!["--workspaces=false"], vec!["abbrev"]),
        ] {
            let actual = preview(Command::new(env!("CARGO_BIN_EXE_mod")), action, &flags);
            assert_eq!(actual["added"], names.len(), "{actual}");
            assert_eq!(actual["changed"], 0);
            assert_eq!(actual["removed"], 0);
            let mut seen = Vec::new();
            for entry in actual["add"].as_array().unwrap() {
                let name = entry["name"].as_str().unwrap();
                let version = entry["version"].as_str().unwrap();
                let path = std::path::Path::new(entry["path"].as_str().unwrap());
                let relative = path
                    .strip_prefix(root)
                    .or_else(|_| path.strip_prefix(&canonical))
                    .unwrap();
                let slot = relative.strip_prefix("node_modules/.store").unwrap();
                let key = slot.iter().next().unwrap().to_str().unwrap();
                assert!(key.starts_with(&format!("{name}@{version}-")), "{entry}");
                let expected = std::path::Path::new(key).join("node_modules").join(name);
                assert_eq!(slot, expected);
                seen.push(name);
            }
            seen.sort_unstable();
            assert_eq!(seen, names);
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                assert_eq!(actual, preview(npm, action, &flags), "{action} {flags:?}");
            }
        }
    }
}

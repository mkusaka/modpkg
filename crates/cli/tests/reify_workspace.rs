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
// npm/cli 7acc3775 get-workspaces.js selects the union before Arborist reifies
// the tree. A valid package name can live in an option-shaped directory.
#[test]
fn filtered_install_and_ci_match_declared_dash_directories_before_mutating() {
    fn replay(
        oracle: Option<&std::ffi::OsStr>,
        filters: &[&str],
        selected: Option<&str>,
    ) -> Vec<Vec<u8>> {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_package(
            root,
            &json!({"name":"root","version":"1.0.0","workspaces":["-workspace","other"]}),
        );
        let owners = [("-workspace", "team"), ("other", "other")];
        for (directory, name) in owners {
            write_package(
                &root.join(directory),
                &json!({"name":name,"version":"1.0.0"}),
            );
        }
        let manifests = [
            "package.json",
            "-workspace/package.json",
            "other/package.json",
        ];
        let before = manifests.map(|path| fs::read(root.join(path)).unwrap());
        let mut snapshots = Vec::new();
        for action in ["install", "ci"] {
            let mut command = match oracle {
                Some(oracle) => {
                    let mut node = Command::new("node");
                    node.arg(std::path::absolute(oracle).unwrap());
                    node
                }
                None => Command::new(env!("CARGO_BIN_EXE_mod")),
            };
            let out = command
                .current_dir(root)
                .args([
                    action,
                    "--offline",
                    "--ignore-scripts",
                    "--no-audit",
                    "--no-fund",
                    "--silent",
                    "--cache",
                    "cache",
                ])
                .args(filters)
                .output()
                .unwrap();
            assert_eq!(
                out.status.code(),
                Some(if selected.is_some() { 0 } else { 1 }),
                "{action} {filters:?} {out:?}"
            );
            assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
            assert_eq!(
                manifests.map(|path| fs::read(root.join(path)).unwrap()),
                before
            );
            if let Some(selected) = selected {
                for (directory, member) in owners {
                    let link = root.join("node_modules").join(member);
                    assert_eq!(
                        link.symlink_metadata().is_ok(),
                        member == selected,
                        "{action} {filters:?} {member}"
                    );
                    if member == selected {
                        assert_eq!(
                            fs::canonicalize(link).unwrap(),
                            fs::canonicalize(root.join(directory)).unwrap()
                        );
                    }
                }
                for filename in ["package-lock.json", "node_modules/.package-lock.json"] {
                    let bytes = fs::read(root.join(filename)).unwrap();
                    let lock: Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(
                        lock["packages"][format!("node_modules/{selected}")]["link"],
                        true
                    );
                    snapshots.push(bytes);
                }
            } else {
                assert!(!root.join("package-lock.json").exists());
                assert!(!root.join("node_modules").exists());
                break;
            }
        }
        snapshots
    }
    for (filters, selected) in [
        (&["--workspace=-workspace"][..], Some("team")),
        (
            &["--workspace=other", "--workspace=-missing"][..],
            Some("other"),
        ),
        (
            &["--workspace=-missing", "--include-workspace-root"][..],
            None,
        ),
    ] {
        let native = replay(None, filters, selected);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            assert_eq!(
                native,
                replay(Some(&oracle), filters, selected),
                "{filters:?}"
            );
        }
    }
}

#[test]
fn safe_unmatched_install_selectors_report_the_npm_error_without_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_package(root, &json!({"name":"root","workspaces":["other"]}));
    write_package(
        &root.join("other"),
        &json!({"name":"other","version":"1.0.0"}),
    );
    for (flags, selector) in [
        (&["--workspace=-missing"][..], "-missing"),
        (
            &["--workspace=-missing", "--include-workspace-root"][..],
            "-missing",
        ),
        (&["--workspace="][..], ""),
    ] {
        let run = |mut command: Command| {
            command
                .current_dir(root)
                .args([
                    "install",
                    "--silent",
                    "--json",
                    "--offline",
                    "--ignore-scripts",
                    "--no-audit",
                    "--no-fund",
                    "--cache",
                    "cache",
                ])
                .args(flags)
                .output()
                .unwrap()
        };
        let out = run(Command::new(env!("CARGO_BIN_EXE_mod")));
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stderr.is_empty());
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            value,
            json!({"error":{"summary":format!("No workspaces found:\n  --workspace={selector}"),"detail":""}})
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut node = Command::new("node");
            node.arg(std::path::absolute(oracle).unwrap());
            let npm = run(node);
            assert_eq!(out.status.code(), npm.status.code());
            assert_eq!(out.stdout, npm.stdout);
            assert_eq!(out.stderr, npm.stderr);
        }
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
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

fn linked_preview(
    p: &Project,
    mut cmd: Command,
    action: &str,
    flags: &[&str],
    json: bool,
) -> Vec<u8> {
    let root = p.dir.path();
    let out = cmd
        .current_dir(root)
        .env("HOME", root)
        .env("npm_config_update_notifier", "false")
        .args([action, "--dry-run", "--install-strategy=linked"])
        .args(json.then_some("--json"))
        .args(["--registry", &p.registry.url, "--cache", "cache"])
        .args(["--offline", "--ignore-scripts", "--no-fund", "--no-audit"])
        .args(flags)
        .output()
        .unwrap();
    assert!(out.status.success(), "{action} {flags:?}: {out:?}");
    out.stdout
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
    let preview = |cmd: Command, action: &str, flags: &[&str], json: bool| {
        let stdout = linked_preview(&p, cmd, action, flags, json);
        assert_eq!(snapshot(), before);
        for path in ["node_modules", "packages/a/node_modules"] {
            assert!(root.join(path).symlink_metadata().is_err(), "{path}");
        }
        if json {
            return serde_json::from_slice::<Value>(&stdout).unwrap();
        }
        Value::String(plain_preview(stdout))
    };
    let mut reports = Vec::new();
    let mut expected = Vec::new();
    for action in ["ci", "install"] {
        for (flags, names) in [
            (vec!["-w", "a", "--omit=optional"], vec!["semver"]),
            (
                vec!["-w", "a", "--omit=optional", "--include-workspace-root"],
                vec!["abbrev", "semver"],
            ),
            (vec!["--workspaces=false"], vec!["abbrev"]),
        ] {
            let native = || Command::new(env!("CARGO_BIN_EXE_mod"));
            let actual = preview(native(), action, &flags, true);
            assert_eq!(actual["added"], names.len(), "{actual}");
            assert_eq!(actual["changed"], 0);
            assert_eq!(actual["removed"], 0);
            let mut seen = Vec::new();
            let mut packages = Vec::new();
            let mut links = Vec::new();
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
                packages.push(format!("add {name} {version}"));
                links.push(format!("add {key} {version}"));
                seen.push(name);
            }
            seen.sort_unstable();
            assert_eq!(seen, names);
            let text = preview(native(), action, &flags, false);
            let suffix = if names.len() == 1 { "" } else { "s" };
            links.extend(packages);
            if flags.contains(&"-w") {
                links.push("add a 1.0.0".into());
            }
            links.push(String::new());
            links.push(format!("added {} package{suffix}", names.len()));
            assert_eq!(text, links.join("\n"), "{action} {flags:?}");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let npm = || {
                    let mut cmd = Command::new("node");
                    cmd.arg(&oracle);
                    cmd
                };
                let json = preview(npm(), action, &flags, true);
                assert_eq!(actual, json, "{action} {flags:?}");
                reports.push((action, flags.clone(), text));
                let plain = preview(npm(), action, &flags, false);
                expected.push((action, flags, plain));
            }
        }
    }
    assert_eq!(reports, expected);
}

fn plain_preview(stdout: Vec<u8>) -> String {
    let output = String::from_utf8(stdout).unwrap();
    let lines = output.strip_suffix('\n').unwrap();
    let (report, duration) = lines.rsplit_once(" in ").unwrap();
    duration
        .strip_suffix("ms")
        .or_else(|| duration.strip_suffix('s'))
        .unwrap()
        .parse::<u64>()
        .unwrap();
    report.to_owned()
}

#[test]
fn linked_preview_distinguishes_wrong_store_targets_from_unchanged_links() {
    let p = shared_optional_project();
    p.run(&["install", "--install-strategy=linked"]);
    let root = p.dir.path();
    let files = ["package-lock.json", "node_modules/.package-lock.json"];
    let snapshot = || files.map(|name| fs::read(root.join(name)).unwrap());
    let before = snapshot();
    let modules = root.join("packages/a/node_modules");
    let semver = modules.join("semver");
    let abbrev = modules.join("abbrev");
    let original = semver.canonicalize().unwrap();
    let other = abbrev.canonicalize().unwrap();
    let slot = original
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    assert!(slot.starts_with("semver@7.3.2-"));

    let preview = |cmd: Command, action: &str| {
        let stdout = linked_preview(&p, cmd, action, &["-w", "a", "--omit=optional"], false);
        assert_eq!(snapshot(), before);
        plain_preview(stdout)
    };
    for swapped in [false, true] {
        if swapped {
            // Both store packages stay reachable. Only the targets change.
            let temp = modules.join("temp");
            fs::rename(&semver, &temp).unwrap();
            fs::rename(&abbrev, &semver).unwrap();
            fs::rename(&temp, &abbrev).unwrap();
        }
        let expected = if swapped {
            format!("add {slot} 7.3.2\nadd a 1.0.0\n\nup to date")
        } else {
            "add a 1.0.0\n\nup to date".to_owned()
        };
        for action in ["ci", "install"] {
            let native = preview(Command::new(env!("CARGO_BIN_EXE_mod")), action);
            assert_eq!(native, expected, "{action} swapped={swapped}");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                assert_eq!(native, preview(npm, action), "{action} swapped={swapped}");
            }
            let first = semver.canonicalize().unwrap();
            let second = abbrev.canonicalize().unwrap();
            let expected_targets = if swapped {
                (&other, &original)
            } else {
                (&original, &other)
            };
            assert_eq!((&first, &second), expected_targets);
        }
    }
}

#[test]
fn linked_preview_visits_owner_links_before_transitive_store_links() {
    let p = Project::new(
        json!({"workspaces":["packages/*"]}),
        &[(
            "a",
            json!({"name":"a","version":"1.0.0","dependencies":{"once":"1.4.0"}}),
        )],
    );
    p.run(&["install", "--package-lock-only"]);
    let root = p.dir.path();
    let public = fs::read(root.join("package-lock.json")).unwrap();
    let preview = |cmd: Command, action: &str| {
        let stdout = linked_preview(&p, cmd, action, &["-w", "a"], false);
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), public);
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("packages/a/node_modules").exists());
        plain_preview(stdout)
    };
    for action in ["ci", "install"] {
        let native = preview(Command::new(env!("CARGO_BIN_EXE_mod")), action);
        let lines: Vec<_> = native.lines().collect();
        assert_eq!(lines.len(), 7, "{native}");
        assert!(lines[0].starts_with("add once@1.4.0-"), "{native}");
        assert!(lines[1].starts_with("add wrappy@1.0.2-"), "{native}");
        assert_eq!(
            lines[2..],
            [
                "add wrappy 1.0.2",
                "add once 1.4.0",
                "add a 1.0.0",
                "",
                "added 2 packages",
            ]
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(native, preview(npm, action), "{action}");
        }
    }
}

#[test]
fn local_workspace_preview_uses_isolated_proxy_keys() {
    let p = Project::new(
        json!({"workspaces":["packages/*"],"dependencies":{"a":"1.0.0"}}),
        &[
            (
                "a",
                json!({"name":"a","version":"1.0.0","dependencies":{"b":"2.0.0"}}),
            ),
            ("b", json!({"name":"b","version":"2.0.0"})),
        ],
    );
    p.run(&["install", "--package-lock-only"]);
    let root = p.dir.path();
    let before = fs::read(root.join("package-lock.json")).unwrap();
    let mut reports = Vec::new();
    let mut expected = Vec::new();
    for action in ["ci", "install"] {
        for flags in [
            vec!["-w", "a"],
            vec!["-w", "a", "--include-workspace-root"],
            vec!["--workspaces=false"],
            vec![],
        ] {
            let preview = |cmd: Command| {
                let stdout = linked_preview(&p, cmd, action, &flags, false);
                assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), before);
                for path in [
                    "node_modules",
                    "packages/a/node_modules",
                    "packages/b/node_modules",
                ] {
                    assert!(root.join(path).symlink_metadata().is_err(), "{path}");
                }
                plain_preview(stdout)
            };
            let native = preview(Command::new(env!("CARGO_BIN_EXE_mod")));
            assert!(native.starts_with("add b@undefined-"), "{native}");
            assert!(native.ends_with("\n\nup to date"), "{native}");
            assert_eq!(
                native.contains("add a@undefined-"),
                flags.is_empty()
                    || flags.contains(&"--include-workspace-root")
                    || flags.contains(&"--workspaces=false"),
                "{native}"
            );
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                expected.push((action, flags.clone(), preview(npm)));
                reports.push((action, flags, native));
            }
        }
    }
    assert_eq!(reports, expected);
}

#[test]
fn linked_root_selection_follows_declared_workspaces_without_selecting_every_member() {
    let install = |cmd: &mut Command, action: &str, flags: &[&str]| {
        let p = Project::new(
            json!({"name":"project","version":"1.0.0","workspaces":["packages/*"],
                "dependencies":{"a":"1.0.0"},"devDependencies":{"e":"5.0.0"}}),
            &[
                (
                    "a",
                    json!({"name":"a","version":"1.0.0","dependencies":{"b":"2.0.0"}}),
                ),
                ("b", json!({"name":"b","version":"2.0.0"})),
                (
                    "c",
                    json!({"name":"c","version":"3.0.0","dependencies":{"a":"1.0.0"}}),
                ),
                ("d", json!({"name":"d","version":"4.0.0"})),
                ("e", json!({"name":"e","version":"5.0.0"})),
            ],
        );
        p.run(&["install", "--package-lock-only"]);
        let root = p.dir.path();
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("npm_config_update_notifier", "false")
            .args([action, "--install-strategy=linked"])
            .args(["--registry", &p.registry.url, "--cache", "cache"])
            .args(["--offline", "--ignore-scripts", "--no-fund", "--no-audit"])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{action} {flags:?}: {out:?}");
        let paths = [
            "node_modules/a",
            "packages/a/node_modules/b",
            "packages/c/node_modules/a",
            "node_modules/b",
            "node_modules/c",
            "node_modules/d",
            "node_modules/e",
        ];
        let base = root.canonicalize().unwrap();
        let links = paths.map(|path| {
            let path = root.join(path);
            if path.symlink_metadata().is_err() {
                return None;
            }
            let resolved = path.canonicalize().unwrap();
            Some(resolved.strip_prefix(&base).unwrap().to_owned())
        });
        (
            links,
            fs::read(root.join("package-lock.json")).unwrap(),
            fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
        )
    };
    for action in ["ci", "install"] {
        for flags in [
            &["--workspaces=false"][..],
            &["--workspaces=false", "--omit=dev"],
            &["-w", "d", "--include-workspace-root"],
            &["-w", "d", "--include-workspace-root", "--omit=dev"],
        ] {
            let expected = [
                Some(std::path::PathBuf::from("packages/a")),
                Some(std::path::PathBuf::from("packages/b")),
                None,
                None,
                None,
                None,
                (!flags.contains(&"--omit=dev")).then(|| std::path::PathBuf::from("packages/e")),
            ];
            let oracle = std::env::var_os("MODPKG_NPM_ORACLE").map(|path| {
                let npm = install(Command::new("node").arg(path), action, flags);
                assert_eq!(npm.0, expected, "npm {action} {flags:?}");
                npm
            });
            let actual = install(&mut Command::new(env!("CARGO_BIN_EXE_mod")), action, flags);
            assert_eq!(actual.0, expected, "mod {action} {flags:?}");
            if let Some(npm) = oracle {
                assert_eq!(actual, npm, "{action} {flags:?}");
            }
        }
    }
}

#[test]
fn independent_root_and_workspace_previews_follow_isolated_graph_order() {
    let p = Project::new(
        json!({"workspaces":["packages/*"],"dependencies":{"abbrev":"1.1.1"}}),
        &[(
            "a",
            json!({"name":"a","version":"1.0.0","dependencies":{"once":"1.4.0"}}),
        )],
    );
    p.run(&["install", "--package-lock-only"]);
    let root = p.dir.path();
    let before = fs::read(root.join("package-lock.json")).unwrap();
    let flags = ["-w", "a", "--include-workspace-root"];
    for action in ["ci", "install"] {
        for json in [true, false] {
            let preview = |cmd: Command| {
                let stdout = linked_preview(&p, cmd, action, &flags, json);
                assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), before);
                assert!(!root.join("node_modules").exists());
                assert!(!root.join("packages/a/node_modules").exists());
                if json {
                    serde_json::from_slice::<Value>(&stdout).unwrap()
                } else {
                    Value::String(plain_preview(stdout))
                }
            };
            let actual = preview(Command::new(env!("CARGO_BIN_EXE_mod")));
            if json {
                let names: Vec<_> = actual["add"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|entry| entry["name"].as_str().unwrap())
                    .collect();
                assert_eq!(names, ["abbrev", "wrappy", "once"]);
            } else {
                let report = actual.as_str().unwrap();
                assert!(report.contains("add abbrev 1.1.1\nadd wrappy 1.0.2\nadd once 1.4.0\n"));
            }
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                assert_eq!(actual, preview(npm), "{action} json={json}");
            }
        }
    }
}

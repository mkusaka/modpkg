//! npm/cli lib/utils/reify-output.js applied to a local prune transaction.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let package = json!({"name":"host","version":"1.0.0","dependencies":{"keep":"1.0.0"}});
    fs::write(root.join("package.json"), package.to_string()).unwrap();
    let mut packages = json!({"":package});
    for (name, version) in [("keep", "1.0.0"), ("@scope/unused", "2.3.4")] {
        let location = format!("node_modules/{name}");
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        let info = json!({"name":name,"version":version,"funding":"https://example.invalid"});
        fs::write(dir.join("package.json"), info.to_string()).unwrap();
        packages[location] = info;
    }
    let lock = json!({"name":"host","version":"1.0.0","lockfileVersion":3,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    temp
}

fn prune(root: &Path, flags: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env_remove("NPM_CONFIG_FUND")
        .env_remove("npm_config_fund")
        .args(["prune", "--offline", "--no-audit"])
        .args(flags)
        .output()
        .unwrap();
    assert!(out.status.success(), "{flags:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

#[test]
fn prune_reports_removed_package_identity_before_and_after_retirement() {
    let temp = fixture();
    let root = temp.path();
    let lock = root.join("package-lock.json");
    let original = fs::read(&lock).unwrap();
    let unused = root.join("node_modules").join("@scope").join("unused");
    let report = |args: &[&str]| serde_json::from_str::<Value>(&prune(root, args)).unwrap();
    let plan = report(&["--dry-run", "--json=true"]);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = Command::new("node")
            .current_dir(root)
            .env_remove("NPM_CONFIG_FUND")
            .env_remove("npm_config_fund")
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_update_notifier", "false")
            .arg(oracle)
            .args([
                "prune",
                "--offline",
                "--no-audit",
                "--ignore-scripts",
                "--dry-run",
                "--json=true",
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            plan
        );
    }
    assert_eq!(plan["remove"][0]["name"], "@scope/unused");
    assert_eq!(plan["remove"][0]["version"], "2.3.4");
    let path = Path::new(plan["remove"][0]["path"].as_str().unwrap());
    assert!(path.is_absolute());
    assert_eq!(path.canonicalize().unwrap(), unused.canonicalize().unwrap());
    assert_eq!(
        plan,
        json!({
            "add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":1,
            "remove":[{"name":"@scope/unused","version":"2.3.4","path":path}],"removed":1
        })
    );
    assert_eq!(report(&["--dry-run", "--json", "--no-fund"])["funding"], 0);
    assert_eq!(fs::read(&lock).unwrap(), original);
    assert!(unused.join("package.json").is_file());
    assert_eq!(report(&["--json"]), plan);
    assert!(!unused.exists());
    assert!(root.join("node_modules/keep/package.json").is_file());
    let empty = report(&["--json", "--dry-run"]);
    assert_eq!(empty["remove"], json!([]));
    assert_eq!(empty["removed"], 0);
}

#[test]
fn dry_run_and_long_output_show_names_and_versions_instead_of_paths() {
    let temp = fixture();
    let root = temp.path();
    for option in ["--dry-run", "--long"] {
        let text = prune(root, &[option]);
        assert!(
            text.starts_with("remove @scope/unused 2.3.4\n\nremoved 1 package in "),
            "{text}"
        );
        assert!(text.contains("1 package is looking for funding"));
    }
    let text = prune(root, &["--no-fund"]);
    assert!(text.starts_with("\nup to date in "), "{text}");
    assert!(!text.contains("funding"));
}

#[test]
fn silent_suppresses_output_without_changing_the_plan() {
    let temp = fixture();
    let root = temp.path();
    let unused = root.join("node_modules/@scope/unused");
    assert_eq!(prune(root, &["--silent", "--dry-run"]), "");
    assert!(unused.exists());
    assert_eq!(prune(root, &["--silent", "--json"]), "");
    assert!(!unused.exists());
}

fn disabled_workspace_report(links: bool) {
    for omit in [None, Some("dev"), Some("optional")] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let package = |location: &str, value: Value| {
            let path = root.join(location);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("package.json"), value.to_string()).unwrap();
        };
        let mut host = json!({
            "name":"host","version":"1.0.0","workspaces":["packages/a","packages/b"],
            "dependencies":{"keep":"1"}
        });
        if let Some(kind) = omit {
            host[if kind == "dev" {
                "devDependencies"
            } else {
                "optionalDependencies"
            }] = json!({"roottool":"1"});
            package(
                "node_modules/roottool",
                json!({"name":"roottool","version":"1.0.0"}),
            );
        }
        package("", host);
        for name in ["a", "b"] {
            let value = if name == "a" {
                json!({"name":name,"version":"1.2.3","dependencies":{"hoist":"1"}})
            } else {
                json!({"name":name,"version":"1.2.3"})
            };
            package(&format!("packages/{name}"), value.clone());
            if links {
                #[cfg(unix)]
                {
                    fs::create_dir_all(root.join("node_modules")).unwrap();
                    std::os::unix::fs::symlink(
                        format!("../packages/{name}"),
                        root.join(format!("node_modules/{name}")),
                    )
                    .unwrap();
                }
                #[cfg(not(unix))]
                unreachable!("links fixture is Unix-only");
            } else {
                package(&format!("node_modules/{name}"), value);
            }
        }
        for name in ["keep", "hoist", "spare"] {
            package(
                &format!("node_modules/{name}"),
                json!({"name":name,"version":"1.0.0"}),
            );
        }
        let mut flags = vec![
            "--workspaces=false",
            "--ignore-scripts",
            "--no-fund",
            "--json",
        ];
        let omission = omit.map(|kind| format!("--omit={kind}"));
        if let Some(arg) = &omission {
            flags.push(arg);
        }
        let physical = ["node_modules/a", "node_modules/b", "node_modules/hoist"];
        flags.push("--dry-run");
        let preview: Value = serde_json::from_str(&prune(&root, &flags)).unwrap();
        let expected_remove = if omit.is_some() {
            let path = Path::new(preview["remove"][0]["path"].as_str().unwrap());
            assert!(path.is_absolute());
            assert_eq!(
                path.canonicalize().unwrap(),
                root.join("node_modules/roottool").canonicalize().unwrap()
            );
            json!([{"name":"roottool","version":"1.0.0","path":path}])
        } else {
            json!([])
        };
        let expected_count = if omit.is_some() { 1 } else { 0 };
        let expected = json!({
            "add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":0,
            "remove":expected_remove,"removed":expected_count
        });
        assert_eq!(preview, expected);
        for loc in physical {
            assert!(root.join(loc).join("package.json").is_file(), "{loc}");
        }
        if omit.is_some() {
            assert!(root.join("node_modules/roottool/package.json").is_file());
        }
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules/.package-lock.json").exists());
        let text_flags: Vec<_> = flags
            .iter()
            .copied()
            .filter(|arg| *arg != "--json")
            .collect();
        let text = prune(&root, &text_flags);
        if omit.is_some() {
            assert!(
                text.starts_with("remove roottool 1.0.0\n\nremoved 1 package in "),
                "{text}"
            );
        } else {
            assert!(text.starts_with("\nup to date in "), "{text}");
        }
        assert!(
            !text.contains("remove a ")
                && !text.contains("remove b ")
                && !text.contains("remove hoist "),
            "{text}"
        );
        flags.pop();
        assert_eq!(
            serde_json::from_str::<Value>(&prune(&root, &flags)).unwrap(),
            expected
        );
        for loc in physical {
            assert!(root.join(loc).symlink_metadata().is_err(), "{loc}");
        }
        assert!(!root.join("node_modules/roottool").exists());
        for loc in [
            "packages/a",
            "packages/b",
            "node_modules/keep",
            "node_modules/spare",
        ] {
            assert!(root.join(loc).join("package.json").is_file(), "{loc}");
        }
    }
}

#[test]
fn disabled_workspace_copies_report_only_filtered_actions() {
    disabled_workspace_report(false);
}

#[cfg(unix)]
#[test]
fn disabled_workspace_links_report_only_filtered_actions() {
    disabled_workspace_report(true);
}

// Pinned npm 12.2.3 retains nodes outside the disabled-workspace filter in
// its logical reporting tree, even when the separate cleanup retires their
// physical copies or links. Funding counts follow that logical tree.
fn disabled_workspace_funding(links: bool) {
    for omit in [None, Some("dev"), Some("optional")] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let package = |location: &str, value: Value| {
            let path = root.join(location);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("package.json"), value.to_string()).unwrap();
        };
        let mut host = json!({
            "name":"host","version":"1.0.0","workspaces":["packages/a","packages/b"],
            "dependencies":{"qs":"","derp":""}
        });
        if let Some(kind) = omit {
            host[if kind == "dev" {
                "devDependencies"
            } else {
                "optionalDependencies"
            }] = json!({"roottool":"1.0.0"});
            package(
                "node_modules/roottool",
                json!({"name":"roottool","version":"1.0.0","funding":"https://example.org/roottool"}),
            );
        }
        package("", host);
        for name in ["a", "b"] {
            let value = if name == "a" {
                json!({"name":name,"version":"1.2.3","dependencies":{"once":""},"funding":"https://example.org/a"})
            } else {
                json!({"name":name,"version":"1.2.3"})
            };
            package(&format!("packages/{name}"), value.clone());
            if links {
                #[cfg(unix)]
                {
                    fs::create_dir_all(root.join("node_modules")).unwrap();
                    std::os::unix::fs::symlink(
                        format!("../packages/{name}"),
                        root.join(format!("node_modules/{name}")),
                    )
                    .unwrap();
                }
                #[cfg(not(unix))]
                unreachable!("links fixture is Unix-only");
            } else {
                package(&format!("node_modules/{name}"), value);
            }
        }
        package(
            "node_modules/derp",
            json!({"name":"derp","version":"90.2.11"}),
        );
        for name in ["qs", "once", "wrappy"] {
            let mut value = json!({"name":name,"version":"1.2.3","funding":format!("https://example.org/{name}")});
            if name == "once" {
                value["dependencies"] = json!({"derp":"","wrappy":""});
            }
            package(&format!("node_modules/{name}"), value);
        }
        let mut flags = vec!["--workspaces=false", "--ignore-scripts", "--fund", "--json"];
        let omission = omit.map(|kind| format!("--omit={kind}"));
        if let Some(arg) = &omission {
            flags.push(arg);
        }
        let physical = [
            "node_modules/a",
            "node_modules/b",
            "node_modules/once",
            "node_modules/wrappy",
        ];
        flags.push("--dry-run");
        let preview: Value = serde_json::from_str(&prune(&root, &flags)).unwrap();
        let expected_remove = if omit.is_some() {
            let path = Path::new(preview["remove"][0]["path"].as_str().unwrap());
            assert!(path.is_absolute());
            assert_eq!(
                path.canonicalize().unwrap(),
                root.join("node_modules/roottool").canonicalize().unwrap()
            );
            json!([{"name":"roottool","version":"1.0.0","path":path}])
        } else {
            json!([])
        };
        let expected_count = if omit.is_some() { 1 } else { 0 };
        let expected = json!({
            "add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":4,
            "remove":expected_remove,"removed":expected_count
        });
        assert_eq!(preview, expected);
        let unfunded_flags: Vec<_> = flags
            .iter()
            .copied()
            .map(|arg| if arg == "--fund" { "--no-fund" } else { arg })
            .collect();
        let mut unfunded = expected.clone();
        unfunded["funding"] = 0.into();
        assert_eq!(
            serde_json::from_str::<Value>(&prune(&root, &unfunded_flags)).unwrap(),
            unfunded
        );
        let text_flags: Vec<_> = flags
            .iter()
            .copied()
            .filter(|arg| *arg != "--json")
            .collect();
        assert!(prune(&root, &text_flags).contains("4 packages are looking for funding"));
        for loc in physical {
            assert!(root.join(loc).join("package.json").is_file(), "{loc}");
        }
        if omit.is_some() {
            assert!(root.join("node_modules/roottool/package.json").is_file());
        }
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules/.package-lock.json").exists());
        flags.pop();
        assert_eq!(
            serde_json::from_str::<Value>(&prune(&root, &flags)).unwrap(),
            expected
        );
        for loc in physical {
            assert!(root.join(loc).symlink_metadata().is_err(), "{loc}");
        }
        assert!(!root.join("node_modules/roottool").exists());
        for loc in [
            "packages/a",
            "packages/b",
            "node_modules/qs",
            "node_modules/derp",
        ] {
            assert!(root.join(loc).join("package.json").is_file(), "{loc}");
        }
    }
}

#[test]
fn disabled_workspace_copy_funding_uses_filtered_report_tree() {
    disabled_workspace_funding(false);
}

#[cfg(unix)]
#[test]
fn disabled_workspace_link_funding_uses_filtered_report_tree() {
    disabled_workspace_funding(true);
}

// npm 12.2.3 flushes its buffered prune summary with JSON.stringify(...,
// null, 2) and one newline. Check the actual command bytes independently of
// the production formatter, keeping raw layout separate from report semantics.
#[cfg(target_os = "linux")]
#[test]
fn prune_json_uses_npm_two_space_stdout_layout() {
    const REMOVAL: &str = r#"{
  "add": [],
  "added": 0,
  "audited": 0,
  "change": [],
  "changed": 0,
  "funding": <FUNDING>,
  "remove": [
    {
      "name": "@scope/unused",
      "version": "2.3.4",
      "path": <PATH>
    }
  ],
  "removed": 1
}
"#;
    const EMPTY: &str = r#"{
  "add": [],
  "added": 0,
  "audited": 0,
  "change": [],
  "changed": 0,
  "funding": 0,
  "remove": [],
  "removed": 0
}
"#;
    let temp = fixture();
    let root = temp.path().canonicalize().unwrap();
    let unused = root.join("node_modules/@scope/unused");
    let expected = |funding: u64| {
        REMOVAL
            .replace("<FUNDING>", &funding.to_string())
            .replace("<PATH>", &serde_json::to_string(&unused).unwrap())
    };
    let paths = [
        "package.json",
        "package-lock.json",
        "node_modules/keep/package.json",
        "node_modules/@scope/unused/package.json",
    ];
    let before = paths.map(|p| fs::read(root.join(p)).unwrap());
    let hidden = root.join("node_modules/.package-lock.json");
    let oracle = std::env::var_os("MODPKG_NPM_ORACLE");
    let run = |flags: &[&str], stock: Option<&std::ffi::OsStr>| {
        let home = tempfile::tempdir().unwrap();
        let mut command = if let Some(oracle) = stock {
            let mut command = Command::new("node");
            command.arg(oracle);
            command
        } else {
            Command::new(env!("CARGO_BIN_EXE_mod"))
        };
        command.current_dir(&root).env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        let output = command
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("LC_ALL", "C.UTF-8")
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("npm_config_cache", home.path().join("cache"))
            .env(
                "npm_config_userconfig",
                home.path().join("absent-user.npmrc"),
            )
            .env(
                "npm_config_globalconfig",
                home.path().join("absent-global.npmrc"),
            )
            .env("npm_config_update_notifier", "false")
            .env("npm_config_registry", "https://registry.npmjs.org/")
            .env("npm_config_fetch_retries", "0")
            .args(["prune", "--offline", "--ignore-scripts", "--no-audit"])
            .args(flags)
            .output()
            .unwrap();
        assert!(output.status.success(), "{flags:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{flags:?}: {output:?}");
        output.stdout
    };
    for (flags, want) in [
        (&["--dry-run", "--json", "--fund"][..], expected(1)),
        (&["--dry-run", "--json", "--no-fund"][..], expected(0)),
        (&["--dry-run", "--json", "--silent"][..], String::new()),
    ] {
        assert_eq!(run(flags, None), want.as_bytes());
        assert_eq!(paths.map(|p| fs::read(root.join(p)).unwrap()), before);
        assert!(!hidden.exists());
        if let Some(oracle) = oracle.as_deref() {
            assert_eq!(run(flags, Some(oracle)), want.as_bytes());
            assert_eq!(paths.map(|p| fs::read(root.join(p)).unwrap()), before);
            assert!(!hidden.exists());
        }
    }
    assert_eq!(run(&["--json", "--no-fund"], None), expected(0).as_bytes());
    assert!(!unused.exists());
    assert_eq!(fs::read(root.join(paths[2])).unwrap(), before[2]);
    // The separate prune lock/physical tests and raw differential remain
    // authoritative for saved runs; do not normalize their lock differences.
    assert_eq!(
        run(&["--dry-run", "--json", "--no-fund"], None),
        EMPTY.as_bytes()
    );
}

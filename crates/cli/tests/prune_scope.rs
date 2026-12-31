//! A workspace selector must never be interpreted as permission to edit
//! the entire dependency tree.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

#[test]
fn validate_filters_before_touching_the_root_tree() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let manifest = json!({"name":"root","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    for member in ["a", "b"] {
        let dir = root.join("packages").join(member);
        fs::create_dir_all(&dir).unwrap();
        let pkg = json!({"name":member,"version":"1.0.0"});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let removed = root.join("node_modules/unused");
    fs::create_dir_all(&removed).unwrap();
    let payload = removed.join("package.json");
    fs::write(&payload, r#"{"name":"unused","version":"1.0.0"}"#).unwrap();
    let lock = root.join("package-lock.json");
    let baseline = json!({"lockfileVersion":3,"packages":{"":manifest}}).to_string();
    fs::write(&lock, &baseline).unwrap();
    for command in ["prune", "dedupe", "find-dupes"] {
        for (args, error) in [
            (vec!["--workspace=missing"], "No workspaces found"),
            (
                vec!["--workspace=a", "--no-workspaces"],
                "Cannot use --no-workspaces",
            ),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args([command, "--offline", "--ignore-scripts"])
                .args(args)
                .output()
                .unwrap();
            assert!(!out.status.success(), "{command}: {out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(error),
                "{command}: {out:?}"
            );
            assert_eq!(fs::read_to_string(&lock).unwrap(), baseline);
            assert!(payload.is_file());
            assert!(!root.join("node_modules/.package-lock.json").exists());
        }
    }
}

fn package(root: &Path, path: &str, manifest: Value) {
    let dir = root.join(path);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
}

fn link(root: &Path, name: &str) {
    let target = root.join("packages").join(name);
    let dest = root.join("node_modules").join(name);
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, dest).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, dest).unwrap();
}

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    package(
        root,
        "",
        json!({
            "name":"host","version":"1.0.0","workspaces":["packages/*"],
            "dependencies":{"rootdep":"1.0.0"}
        }),
    );
    for member in ["a", "b"] {
        package(
            root,
            &format!("packages/{member}"),
            json!({"name":member,"version":"1.0.0","dependencies":{"shared":"1.0.0"}}),
        );
    }
    for (location, name) in [
        ("node_modules/shared", "shared"),
        ("node_modules/rootdep", "rootdep"),
        ("node_modules/loose", "loose"),
        ("node_modules/shared/node_modules/nested", "nested"),
        ("node_modules/rootdep/node_modules/other", "other"),
        ("packages/a/node_modules/once", "once"),
        ("packages/b/node_modules/abbrev", "abbrev"),
    ] {
        package(root, location, json!({"name":name,"version":"1.0.0"}));
    }
    link(root, "a");
    link(root, "b");
    temp
}

fn plan(cwd: &Path, args: &[&str], dry: bool) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    command
        .current_dir(cwd)
        .args([
            "prune",
            "--offline",
            "--ignore-scripts",
            "--json",
            "--no-fund",
        ])
        .args(args);
    if dry {
        command.arg("--dry-run");
    }
    let out = command.output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

// npm/cli workspaces/arborist/test/diff.js:359 plus a shared hoist.
// Only extras of the selected member and its dependencies are in scope.
#[test]
fn selected_prune_matches_the_plan_without_touching_unselected_members() {
    let temp = fixture();
    let root = temp.path();
    let preview = plan(root, &["--workspace=a"], true);
    assert_eq!(preview["removed"], 2, "{preview}");
    assert_eq!(plan(&root.join("packages/a"), &[], true), preview);
    for path in [
        "packages/a/node_modules/once",
        "node_modules/shared/node_modules/nested",
    ] {
        let dir = root.join(path);
        assert!(dir.join("package.json").is_file());
        let mut paths = preview["remove"].as_array().unwrap().iter().map(|item| {
            Path::new(item["path"].as_str().unwrap())
                .canonicalize()
                .unwrap()
        });
        let expected = dir.canonicalize().unwrap();
        assert!(paths.any(|p| p == expected));
    }
    assert_eq!(plan(root, &["-w", "packages/a"], false), preview);
    assert!(!root.join("packages/a/node_modules/once").exists());
    assert!(
        !root
            .join("node_modules/shared/node_modules/nested")
            .exists()
    );
    for path in [
        "node_modules/loose",
        "node_modules/shared",
        "node_modules/rootdep/node_modules/other",
        "packages/b/node_modules/abbrev",
    ] {
        assert!(root.join(path).join("package.json").is_file(), "{path}");
    }
}

#[test]
fn include_root_adds_root_dependencies_without_selecting_loose_root_entries() {
    let temp = fixture();
    let root = temp.path();
    let all = plan(root, &["--workspaces"], true);
    let both = plan(root, &["-w", "a", "--workspace=b"], true);
    assert_eq!(all, both);
    assert_eq!(all["removed"], 3, "{all}");
    let selected = plan(root, &["-w", "b", "--include-workspace-root"], false);
    assert_eq!(selected["removed"], 3, "{selected}");
    assert!(!root.join("packages/b/node_modules/abbrev").exists());
    assert!(
        !root
            .join("node_modules/rootdep/node_modules/other")
            .exists()
    );
    assert!(
        !root
            .join("node_modules/shared/node_modules/nested")
            .exists()
    );
    assert!(root.join("node_modules/loose").exists());
    assert!(root.join("packages/a/node_modules/once").exists());
}

#[test]
fn project_workspace_switch_applies_until_overridden() {
    let temp = fixture();
    let root = temp.path();
    let all = plan(root, &["--workspaces"], true);
    let disabled = plan(root, &["--workspaces=false"], true);
    fs::write(root.join(".npmrc"), "workspaces=false\n").unwrap();
    assert_eq!(plan(root, &["--workspaces"], true), all);
    assert_eq!(plan(root, &[], true), disabled);
    plan(root, &[], false);
    assert!(root.join("node_modules/rootdep/package.json").is_file());
    for name in ["a", "b"] {
        let link = root.join("node_modules").join(name);
        assert!(link.symlink_metadata().is_err());
        assert!(
            root.join("packages")
                .join(name)
                .join("package.json")
                .is_file()
        );
    }
}

#[test]
fn disabled_project_rejects_named_members_before_running_the_command() {
    let temp = fixture();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "workspaces=false\n").unwrap();
    let check = |mut command: Command, name: &str| {
        command.current_dir(root).arg(name).arg("--workspace=a");
        if name == "explain" {
            command.arg("shared");
        }
        let out = command
            .env("npm_config_offline", "true")
            .env("npm_config_ignore_scripts", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap();
        assert!(!out.status.success(), "{name}: {out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("Cannot use --no-workspaces and --workspace at the same time"),
            "{name}: {stderr}"
        );
    };
    if let Some(npm) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut command = Command::new("node");
        command.arg(npm);
        check(command, "ls");
    }
    for name in [
        "ls", "fund", "explain", "outdated", "ci", "install", "dedupe", "prune", "rebuild",
    ] {
        check(Command::new(env!("CARGO_BIN_EXE_mod")), name);
    }
    assert!(
        root.join("packages/a/node_modules/once/package.json")
            .is_file()
    );
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn configured_member_prune_preserves_siblings_and_respects_root_overrides() {
    let temp = fixture();
    let root = temp.path();
    let selected = plan(root, &["--workspace=a"], true);
    let included = plan(root, &["--workspace=a", "--include-workspace-root"], true);
    let sibling = plan(root, &["--workspace=b", "--include-workspace-root"], true);
    fs::write(
        root.join(".npmrc"),
        "workspace[]=a\ninclude-workspace-root=true\n",
    )
    .unwrap();
    assert_eq!(plan(root, &[], true), included);
    assert_eq!(plan(root, &["--workspace=b"], true), sibling);
    assert_eq!(plan(root, &["--no-include-workspace-root"], true), selected);
    plan(root, &[], false);
    assert!(!root.join("packages/a/node_modules/once").exists());
    assert!(
        !root
            .join("node_modules/rootdep/node_modules/other")
            .exists()
    );
    assert!(root.join("packages/b/node_modules/abbrev").is_dir());
    assert!(root.join("node_modules/loose").is_dir());
}

#[test]
fn lock_only_never_applies_a_workspace_removal_plan() {
    for (cwd, args) in [
        ("", vec!["--workspace=a", "--package-lock-only"]),
        ("packages/a", vec!["--package-lock-only"]),
        (
            "",
            vec!["-w", "b", "--include-workspace-root", "--package-lock-only"],
        ),
        (
            "",
            vec![
                "-w",
                "a",
                "--workspace=b",
                "--package-lock-only",
                "--no-save",
            ],
        ),
    ] {
        let temp = fixture();
        let root = temp.path();
        let member_a = root.join("node_modules/a");
        let member_b = root.join("node_modules/b");
        let links = [
            fs::read_link(&member_a).unwrap(),
            fs::read_link(&member_b).unwrap(),
        ];
        let live = [
            "node_modules/shared/node_modules/nested",
            "node_modules/rootdep/node_modules/other",
            "node_modules/loose",
            "packages/a/node_modules/once",
            "packages/b/node_modules/abbrev",
        ]
        .map(|p| root.join(p).join("package.json"));
        let before = live.each_ref().map(|p| fs::read(p).unwrap());
        let report = plan(&root.join(cwd), &args, false);
        assert_eq!(report["removed"], 0, "{args:?}");
        assert_eq!(report["remove"], json!([]));
        assert_eq!(live.each_ref().map(|p| fs::read(p).unwrap()), before);
        assert_eq!(
            [
                fs::read_link(member_a).unwrap(),
                fs::read_link(member_b).unwrap()
            ],
            links
        );
    }
}

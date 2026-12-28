//! BaseCommand.setWorkspaces excludes the project root for Arborist commands.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(mut command: Command, root: &Path, args: &[&str], status: i32) -> Value {
    let home = tempfile::tempdir().unwrap();
    command.current_dir(root).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let output = command
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .env("npm_config_update_notifier", "false")
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_offline", "true")
        .args(args)
        .args(["--json", "--silent"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let member = root.path().join("members/lib");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["members/*"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    root
}

fn compare(root: &Path, args: &[&str], status: i32) -> Value {
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")), root, args, status);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        assert_eq!(actual, run(npm, root, args, status), "{args:?}");
    }
    actual
}

#[test]
fn root_inclusion_does_not_turn_a_missing_filter_into_an_unrestricted_inspection() {
    for configured in [false, true] {
        let root = fixture();
        if configured {
            fs::write(
                root.path().join(".npmrc"),
                "include-workspace-root=true\nworkspace[]=missing\n",
            )
            .unwrap();
        }
        for command in ["ls", "why", "outdated"] {
            let mut args = vec![command, "demo"];
            if !configured {
                args.extend(["--include-workspace-root", "--workspace=missing"]);
            }
            let data = compare(root.path(), &args, 1);
            assert_eq!(
                data["error"],
                json!({"summary":"No workspaces found:\n  --workspace=missing","detail":""})
            );
        }
    }
}

#[test]
fn query_can_select_the_root_itself() {
    let root = fixture();
    let report = compare(
        root.path(),
        &[
            "query",
            ":root",
            "--workspace=missing",
            "--include-workspace-root",
        ],
        0,
    );
    assert_eq!(report[0]["name"], "app");
}

#[test]
fn query_resolves_project_root_inclusion_before_rejecting_a_filter() {
    let root = fixture();
    fs::write(root.path().join(".npmrc"), "include-workspace-root=true\n").unwrap();
    let report = compare(root.path(), &["query", ":root", "--workspace=missing"], 0);
    assert_eq!(report[0]["name"], "app");
    let rejected = compare(
        root.path(),
        &[
            "query",
            ":root",
            "--workspace=missing",
            "--no-include-workspace-root",
        ],
        1,
    );
    assert_eq!(
        rejected["error"]["summary"],
        "No workspaces found:\n  --workspace=missing"
    );
}

#[test]
fn empty_workspace_list_still_requires_members_for_arborist_commands() {
    let root = fixture();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["empty/*"]}"#,
    )
    .unwrap();
    for cmd in ["ls", "explain", "outdated"] {
        let rejected = compare(
            root.path(),
            &[cmd, "demo", "--workspaces", "--include-workspace-root"],
            1,
        );
        assert_eq!(rejected["error"]["summary"], "No workspaces found!");
    }
    let report = compare(
        root.path(),
        &["query", ":root", "--workspaces", "--include-workspace-root"],
        0,
    );
    assert_eq!(report[0]["name"], "app");
}

#[test]
fn explicit_member_prefix_does_not_search_parent_workspaces() {
    let root = fixture();
    let member = root.path().join("members/lib");
    for configured in [false, true] {
        if configured {
            fs::write(member.join(".npmrc"), "workspace[]=lib\n").unwrap();
        }
        for (cwd, prefix) in [(root.path(), "members/lib"), (member.as_path(), ".")] {
            for cmd in ["ls", "why", "outdated", "query"] {
                let operand = if cmd == "query" { ":root" } else { "demo" };
                let mut args = vec![cmd, operand, "--prefix", prefix];
                if !configured {
                    args.push("--workspace=lib");
                }
                let rejected = compare(cwd, &args, 1);
                assert_eq!(
                    rejected["error"]["summary"],
                    "No workspaces found:\n  --workspace=lib"
                );
            }
        }
    }
}

#[test]
fn configured_ls_filters_missing_root_edges_like_explicit_workspace_flags() {
    let root = fixture();
    let manifest = json!({
        "name":"app","version":"1.0.0","workspaces":["members/*"],
        "dependencies":{"absent":"^1.0.0","present":"^1.0.0"}
    });
    fs::write(root.path().join("package.json"), manifest.to_string()).unwrap();
    let lock = json!({
        "name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":manifest,
            "members/lib":{"name":"lib","version":"1.0.0"},
            "node_modules/lib":{"resolved":"members/lib","link":true},
            "node_modules/present":{"version":"1.0.0","resolved":"http://127.0.0.1:1/present.tgz"}
        }
    });
    fs::write(root.path().join("package-lock.json"), lock.to_string()).unwrap();
    let explicit = compare(
        root.path(),
        &[
            "ls",
            "--package-lock-only",
            "--workspace=lib",
            "--include-workspace-root",
        ],
        0,
    );
    assert_eq!(explicit["dependencies"]["lib"]["version"], "1.0.0");
    assert_eq!(explicit["dependencies"]["present"]["version"], "1.0.0");
    assert!(explicit["dependencies"].get("absent").is_none());
    fs::write(
        root.path().join(".npmrc"),
        "workspace[]=lib\ninclude-workspace-root=true\n",
    )
    .unwrap();
    let configured = compare(root.path(), &["ls", "--package-lock-only"], 0);
    assert_eq!(configured, explicit);
}

#[test]
fn lock_only_query_keeps_the_project_prefix_when_a_subfolder_contains_a_lock() {
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("nested");
    fs::create_dir(&nested).unwrap();
    for (dir, version) in [(root.path(), "1.0.0"), (nested.as_path(), "2.0.0")] {
        let pkg = json!({"name":"app", "version":"1.0.0", "dependencies":{"demo":version}});
        let lock = json!({
            "name":"app", "version":"1.0.0", "lockfileVersion":3, "requires":true,
            "packages":{"":pkg, "node_modules/demo":{"version":version}}
        });
        if dir == root.path() {
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    }
    let inherited = compare(&nested, &["query", "#demo", "--package-lock-only"], 0);
    assert_eq!(inherited[0]["version"], "1.0.0");
    let explicit = compare(
        &nested,
        &["query", "#demo", "--package-lock-only", "--prefix", "."],
        0,
    );
    assert_eq!(explicit[0]["version"], "2.0.0");
}

//! Workspace cases from npm/cli test/lib/commands/{pkg,run}.js and get-workspaces.js.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"root","version":"1.0.0","workspaces":["tools/*","packages/*","!packages/excluded"],"scripts":{"test":"echo root"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for (name, path) in [
        ("b", "packages/b"),
        ("@test/a", "packages/a"),
        ("excluded", "packages/excluded"),
        ("tool", "tools/tool"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(&path).unwrap();
        let mut pkg =
            json!({"name":name,"version":"1.0.0","scripts":{"test":format!("echo {name}")}});
        if name == "@test/a" {
            pkg["scripts"]["fail"] = "exit 13".into()
        }
        if name == "b" {
            pkg["scripts"]["fail"] = "echo after".into()
        }
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    dir
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}
fn text(root: &Path, args: &[&str]) -> String {
    let out = run(root, args);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

fn get(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&text(dir, args)).unwrap()
}

// npm/cli 7acc3775 test/lib/utils/get-workspaces.js, "missing workspace".
#[test]
fn install_root_does_not_satisfy_a_missing_workspace_filter() {
    for command in ["install", "ci", "update"] {
        let tmp = fixture();
        let root = tmp.path();
        let out = run(
            root,
            &[
                command,
                "--workspace=missing",
                "--include-workspace-root",
                "--offline",
                "--no-audit",
                "--ignore-scripts",
            ],
        );
        assert!(!out.status.success(), "{command}: {out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains("No workspaces found"), "{error}");
        assert!(error.contains("--workspace=missing"), "{error}");
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 get-workspaces.js matches the union of literal filters.
// An option-shaped workspace name is still a name when bound to -w.
#[test]
fn run_matches_dash_prefixed_workspace_names_before_reporting_no_matches() {
    let tmp = fixture();
    let root = tmp.path();
    let member = root.join("packages/team");
    fs::create_dir(&member).unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"-team","version":"1.0.0","scripts":{"test":"echo ran-team"}}"#,
    )
    .unwrap();

    let check = |args: &[&str], env: &[(&str, &str)], success: bool, expected: &str| {
        let invoke = |mut command: Command| {
            command
                .current_dir(root)
                .args(args)
                .envs(env.iter().copied())
                .output()
                .unwrap()
        };
        let out = invoke(Command::new(env!("CARGO_BIN_EXE_mod")));
        assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
            expected,
            "{args:?}"
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut node = Command::new("node");
            node.arg(std::path::absolute(oracle).unwrap());
            let npm = invoke(node);
            assert_eq!(out.status.code(), npm.status.code(), "{args:?}");
            assert_eq!(out.stdout, npm.stdout, "{args:?}");
            assert_eq!(out.stderr, npm.stderr, "{args:?}");
        }
    };
    for (args, success, expected) in [
        (
            &["run", "test", "--silent", "--workspace=-team"][..],
            true,
            "ran-team\n",
        ),
        (
            &["run", "test", "--silent", "-w", "-team"][..],
            true,
            "ran-team\n",
        ),
        (
            &["run", "test", "--silent", "--workspace=-missing", "-w", "b"][..],
            true,
            "b\n",
        ),
        (
            &["run", "test", "--silent", "-w", "b", "--workspace=-missing"][..],
            true,
            "b\n",
        ),
        (
            &["run", "test", "--silent", "--workspace=", "-w", "b"][..],
            true,
            "b\n",
        ),
        (
            &["run", "test", "--silent", "--workspace=-missing"][..],
            false,
            "",
        ),
    ] {
        check(args, &[], success, expected);
    }

    let args = ["run", "test", "--silent"];
    check(
        &args,
        &[("npm_config_workspace", "-team")],
        true,
        "ran-team\n",
    );
    fs::write(root.join(".npmrc"), "workspace[]=-missing\nworkspace[]=b\n").unwrap();
    check(&args, &[], true, "b\n");
    fs::write(root.join(".npmrc"), "workspace=-team\n").unwrap();
    check(&args, &[], true, "ran-team\n");
}

#[test]
fn unmatched_script_option_assignments_are_not_echoed() {
    let tmp = fixture();
    let out = run(
        tmp.path(),
        &[
            "run",
            "test",
            "--silent",
            "--json",
            "-w",
            "--token=dummy-workspace-value",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("dummy-workspace-value"));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("dummy-workspace-value"));
}

#[test]
fn run_in_declared_workspace_order_and_forward_arguments() {
    let tmp = fixture();
    let root = tmp.path();
    assert_eq!(
        text(
            root,
            &[
                "test",
                "--workspaces",
                "--silent",
                "--include-workspace-root"
            ]
        ),
        "root\ntool\n@test/a\nb\n"
    );
    assert_eq!(
        text(
            root,
            &[
                "run", "test", "-w", "b", "-w", "@test/a", "-w", "b", "--silent"
            ]
        ),
        "b\n@test/a\n"
    );
    assert_eq!(
        text(root, &["test", "-w", "./packages", "--silent"]),
        "@test/a\nb\n"
    );
    assert_eq!(
        text(root, &["run", "test", "--workspace=packages/a", "-s"]),
        "@test/a\n"
    );
    assert_eq!(
        text(&root.join("packages/a"), &["test", "-w", "b", "--silent"]),
        "b\n"
    );
    assert_eq!(
        text(root, &["test", "--silent", "--no-workspaces"]),
        "root\n"
    );
    #[cfg(unix)]
    assert_eq!(
        text(
            root,
            &[
                "test",
                "--silent",
                "-w",
                "b",
                "--",
                "--workspaces",
                "-w",
                "tool"
            ]
        ),
        "b --workspaces -w tool\n"
    );
}

#[test]
fn run_continues_after_failure_and_rejects_bad_selectors() {
    let tmp = fixture();
    let root = tmp.path();
    let out = run(root, &["run", "fail", "--workspaces", "-s", "--if-present"]);
    assert_eq!(out.status.code(), Some(13), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "after");
    assert_eq!(String::from_utf8(out.stderr).unwrap(), "\n");
    let visible = run(root, &["run", "fail", "--workspaces", "--if-present"]);
    assert_eq!(visible.status.code(), Some(13));
    assert!(
        String::from_utf8(visible.stderr)
            .unwrap()
            .contains("@test/a")
    );
    for args in [
        vec!["test", "-w", "missing"],
        vec!["test", "-w"],
        vec!["test", "--no-workspaces", "-w", "b"],
        vec!["pkg", "get", "name", "-w", "excluded"],
    ] {
        assert!(!run(root, &args).status.success(), "{args:?}");
    }
}

#[test]
fn list_script_and_pkg_output_by_workspace() {
    let tmp = fixture();
    let root = tmp.path();
    let scripts: Value =
        serde_json::from_str(&text(root, &["run", "--workspaces", "--json"])).unwrap();
    assert_eq!(scripts["b"]["test"], "echo b");
    assert!(scripts.get("root").is_none());
    assert_eq!(
        text(root, &["run", "-w", "tool", "--parseable"]),
        "tool:test:echo tool\n"
    );
    assert_eq!(
        text(root, &["pkg", "get", "version", "--workspaces"]),
        "tool 1.0.0\n@test/a 1.0.0\nb 1.0.0\n"
    );
    let info: Value = serde_json::from_str(&text(
        root,
        &["pkg", "get", "name", "--json", "-w", "packages/a"],
    ))
    .unwrap();
    assert_eq!(info, json!({"@test/a":{"name":"@test/a"}}));
}

#[test]
fn pkg_writes_only_selected_packages() {
    let tmp = fixture();
    let root = tmp.path();
    text(
        root,
        &["pkg", "set", "private=true", "--json", "-w", "packages"],
    );
    text(root, &["pkg", "delete", "version", "--workspace=b"]);
    let read = |dir: &str| -> Value {
        serde_json::from_slice(&fs::read(root.join(dir).join("package.json")).unwrap()).unwrap()
    };
    assert_eq!(read("packages/a")["private"], true);
    assert_eq!(read("packages/b")["private"], true);
    assert!(read("packages/b").get("version").is_none());
    assert_eq!(read("packages/a")["version"], "1.0.0");
    for path in ["", "tools/tool", "packages/excluded"] {
        assert!(read(path).get("private").is_none());
    }
}

#[test]
fn pack_all_and_one_workspace() {
    let tmp = fixture();
    let root = tmp.path();
    for args in [
        vec!["pack", "--workspaces", "--dry-run"],
        vec!["pack", ".", "--workspaces", "--dry-run"],
    ] {
        assert_eq!(
            text(root, &args),
            "tool-1.0.0.tgz\ntest-a-1.0.0.tgz\nb-1.0.0.tgz\n"
        );
    }
    assert_eq!(
        text(root, &["pack", "-w", "b", "--dry-run"]),
        "b-1.0.0.tgz\n"
    );
    let data: Value = serde_json::from_str(&text(
        root,
        &[
            "pack",
            "--workspaces",
            "--include-workspace-root",
            "--json",
            "--dry-run",
        ],
    ))
    .unwrap();
    assert_eq!(data.as_object().unwrap().len(), 4);
    assert!(
        data["root"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| !entry["path"].as_str().unwrap().starts_with("packages/a/"))
    );
    assert!(!root.join("b-1.0.0.tgz").exists());
}

#[test]
fn exec_runs_in_workspace() {
    let tmp = fixture();
    let root = tmp.path();
    text(root, &["exec", "-w", "b", "-c", "echo fixture > marker"]);
    assert!(root.join("packages/b/marker").is_file());
    assert!(!root.join("packages/a/marker").exists());
    assert!(!root.join("marker").exists());
}

// npm-packlist/test/workspace.js: inherit only the preferred ignore file at
// each level between the project root and selected workspace.
#[test]
fn workspace_ancestor_ignore_rules_for_pack_and_publish() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(root.join(".gitignore"), "keep\n").unwrap();
    fs::write(root.join(".npmignore"), "ignore-me\n").unwrap();
    fs::write(root.join("packages/.gitignore"), "ignore-me-also\n").unwrap();
    for path in ["keep", "ignore-me", "ignore-me-also"] {
        fs::write(root.join("packages/b").join(path), "test").unwrap();
    }
    for command in ["pack", "publish"] {
        let data: Value =
            serde_json::from_str(&text(root, &[command, "-w", "b", "--dry-run", "--json"]))
                .unwrap();
        let files = data["b"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["path"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(files, ["keep", "package.json"]);
    }
    let data: Value = serde_json::from_str(&text(
        root,
        &["pack", "./packages/b", "--dry-run", "--json"],
    ))
    .unwrap();
    assert_eq!(data["b"]["entryCount"], 4);
}

#[test]
fn pkg_options_before_command_and_subcommand() {
    let tmp = fixture();
    let root = tmp.path();
    text(
        root,
        &[
            "-w",
            "b",
            "pk",
            "--json=true",
            "set",
            "files=[\"lib\",\"bin\"]",
        ],
    );
    assert_eq!(
        text(root, &["pkg", "--workspace=b", "get", "files"]),
        "b lib,bin\n"
    );
    assert_eq!(
        text(root, &["--ws", "pkg", "get", "name"]),
        "tool tool\n@test/a @test/a\nb b\n"
    );
    let before = fs::read(root.join("tools/tool/package.json")).unwrap();
    let out = run(root, &["pkg", "--workspaces", "set", "files.node=cli.js"]);
    assert!(!out.status.success());
    assert_eq!(
        fs::read(root.join("tools/tool/package.json")).unwrap(),
        before
    );
    text(root, &["--workspace", "b", "pkg", "delete", "files[0]"]);
    assert_eq!(text(root, &["pkg", "-w", "b", "get", "files"]), "b bin\n");
}

// npm/cli workspaces/config test for loadLocalPrefix implicit workspaces.
#[test]
fn implicit_workspace_selection_and_overrides() {
    let tmp = fixture();
    let root = tmp.path();
    let child = root.join("packages/a");
    let sub = child.join("src");
    fs::create_dir(&sub).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    for (args, expected) in [
        (vec!["prefix"], root.to_owned()),
        (vec!["root"], root.join("node_modules")),
        (vec!["prefix", "--no-workspaces"], child.clone()),
    ] {
        let observed = text(&sub, &args);
        assert_eq!(
            Path::new(observed.trim()).canonicalize().unwrap(),
            expected.canonicalize().unwrap()
        );
    }
    for args in [
        vec!["pkg", "get", "name", "--json"],
        vec!["pkg", "get", "name", "--workspaces", "--json"],
    ] {
        assert_eq!(get(&sub, &args), json!({"@test/a":{"name":"@test/a"}}));
    }
    assert_eq!(
        get(&sub, &["pkg", "get", "name", "--json", "-w", "b"]),
        json!({"b":{"name":"b"}})
    );
    assert_eq!(
        get(&sub, &["pkg", "get", "name", "--json", "--no-workspaces"]),
        json!({"name":"@test/a"})
    );
    assert_eq!(
        get(
            &sub,
            &["pkg", "get", "name", "--json", "--include-workspace-root"]
        ),
        json!({"root":{"name":"root"},"@test/a":{"name":"@test/a"}})
    );
    assert_eq!(
        get(
            root,
            &["--prefix", "packages/a", "pkg", "get", "name", "--json"]
        ),
        json!({"name":"@test/a"})
    );
    assert_eq!(
        get(&sub, &["run", "--json"])["@test/a"]["test"],
        "echo @test/a"
    );
    assert_eq!(
        get(
            &root.join("packages/excluded"),
            &["pkg", "get", "name", "--json"]
        ),
        json!({"name":"excluded"})
    );
}

#[test]
fn cli_rejects_abbreviations_and_accepts_workspace_aliases() {
    let dir = fixture();
    let root = dir.path();
    for (flag, suggestion) in [
        ("-ws", "--ws"),
        ("-iwr", "--iwr"),
        ("--bef=secret", "--before"),
    ] {
        for args in [[flag, "pkg", "get", "name"], ["pkg", "get", "name", flag]] {
            let out = run(root, &args);
            assert!(!out.status.success());
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(
                stderr.contains("EUNKNOWNCONFIG") && stderr.contains(suggestion),
                "{stderr}"
            );
            assert!(!stderr.contains("secret"));
        }
    }
    assert_eq!(
        text(root, &["--ws", "pkg", "get", "name", "--iwr"]),
        text(
            root,
            &[
                "pkg",
                "get",
                "name",
                "--workspaces",
                "--include-workspace-root"
            ]
        )
    );
    assert_eq!(
        text(root, &["run", "test", "--", "--bef", "--ws"])
            .lines()
            .last(),
        Some(if cfg!(windows) {
            r#"root "--bef" "--ws""#
        } else {
            "root --bef --ws"
        })
    );
}

// npm config shorthands expand before nopt consumes a boolean operand.
#[test]
fn workspace_switches_consume_boolean_operands() {
    let tmp = fixture();
    let root = tmp.path();
    let all = ["--ws", "true", "test", "--silent", "--iwr", "true"];
    assert_eq!(text(root, &all), "root\ntool\n@test/a\nb\n");
    let members = ["test", "--silent", "--workspaces", "true", "--iwr=false"];
    assert_eq!(text(root, &members), "tool\n@test/a\nb\n");
    let single = ["--iwr", "false", "test", "-w", "b", "--silent"];
    assert_eq!(text(root, &single), "b\n");
    let root_only = ["test", "--silent", "--ws", "false"];
    assert_eq!(text(root, &root_only), "root\n");
    let negated = ["--no-workspaces", "false", "test", "--silent"];
    assert_eq!(text(root, &negated), "tool\n@test/a\nb\n");
}

#[test]
fn explicit_prefix_limits_scripts_and_package_selection_to_its_own_workspaces() {
    let dir = fixture();
    let root = dir.path();
    for command in [
        vec!["run", "test"],
        vec!["exec", "--offline", "-c", "echo unexpected"],
        vec!["pkg", "get", "name"],
    ] {
        let mut args = vec!["--prefix", "packages/a", "--silent", "--json", "-w", "b"];
        args.extend(command);
        let output = run(root, &args);
        assert_eq!(output.status.code(), Some(1), "{args:?} {output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            json!({"error":{"summary":"No workspaces found:\n  --workspace=b", "detail":""}})
        );
    }
    assert_eq!(
        get(
            root,
            &[
                "--prefix",
                "packages/a",
                "pkg",
                "get",
                "name",
                "--json",
                "--workspaces",
                "--include-workspace-root"
            ]
        ),
        json!({"@test/a":{"name":"@test/a"}})
    );
}

#[test]
fn prefix_does_not_rebase_filters_inside_the_selected_project() {
    let dir = fixture();
    let member = dir.path().join("packages/a");
    for (selector, name) in [(".", "@test/a"), ("../b", "b")] {
        let args = ["--prefix", "../..", "--workspace", selector];
        let mut read = args.to_vec();
        read.extend(["pkg", "get", "name", "--json"]);
        assert_eq!(get(&member, &read), json!({(name):{"name":name}}));
        let mut script = args.to_vec();
        script.extend(["--silent", "run", "test"]);
        assert_eq!(text(&member, &script).trim(), name);
    }
    let output = run(
        &member,
        &[
            "--prefix",
            "../..",
            "run",
            "test",
            "--silent",
            "-w",
            "./packages/b",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}

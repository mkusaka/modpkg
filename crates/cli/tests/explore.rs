//! npm/cli test/lib/commands/explore.js local scenarios.
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .arg("explore")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn basic_non_interactive() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = root.join("node_modules/@test/pkg");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"@test/pkg","version":"1.0.0","scripts":{"_explore":"exit 99"}}"#,
    )
    .unwrap();
    let out = run(root, &["@test/pkg", "--", "echo fixture > marker"]);
    assert!(out.status.success(), "{out:?}");
    assert!(pkg.join("marker").exists());
    assert!(!root.join("marker").exists());
    assert_eq!(
        run(root, &["@test/pkg", "--", "exit", "7"]).status.code(),
        Some(7)
    );
    let out = run(root, &["@test/pkg", "--shell", "echo custom"]);
    assert!(out.status.success());
    let out = String::from_utf8(out.stdout).unwrap();
    assert!(out.contains("Exploring"));
    assert!(out.contains("custom"));
}

#[test]
fn usage_if_no_pkg_provided() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for args in [
        vec![],
        vec!["foo/../.."],
        vec!["asdf/.."],
        vec!["."],
        vec![".."],
        vec!["../.."],
    ] {
        let out = run(dir, &args);
        assert!(!out.status.success(), "{args:?}");
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(message.contains("EUSAGE"), "{out:?}");
        assert!(
            message.contains("mod error mod explore <pkg> [ -- <command>]"),
            "{out:?}"
        );
    }
}

#[test]
#[cfg(unix)]
fn refuses_external_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    std::os::unix::fs::symlink(tmp.path(), root.join("node_modules/pkg")).unwrap();
    assert!(
        !run(&root, &["pkg", "--", "echo unsafe > marker"])
            .status
            .success()
    );
    assert!(!tmp.path().join("marker").exists());
}

#[test]
fn missing_package() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(tmp.path(), &["missing", "ls"]);
    assert!(!out.status.success());
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(message.contains("It doesn't look like missing is installed."));
}

#[test]
fn whitespace_uses_shell_without_banner() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("node_modules/demo");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    let out = run(dir.path(), &["demo", "--shell", "echo custom", "--", " "]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "custom");
}

#[cfg(unix)]
#[test]
fn signal_non_interactive() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("node_modules/demo");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    let out = run(dir.path(), &["demo", "--", "kill -TERM $$"]);
    assert_eq!(out.status.code(), Some(143));
    let interactive = run(dir.path(), &["demo", "--shell", "kill -TERM $$"]);
    assert_eq!(interactive.status.code(), Some(1));
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a lib/npm.js and
// lib/commands/{edit,explore}.js reject implicit as well as explicit selection.
#[test]
fn installed_commands_check_workspace_before_package_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/a");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(member.join("package.json"), r#"{"name":"a"}"#).unwrap();
    for command in ["edit", "explore"] {
        for (cwd, flags) in [
            (root, &["--workspace", "a"][..]),
            (root, &["--workspaces"][..]),
            (member.as_path(), &[][..]),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(cwd)
                .args([command, "missing"])
                .args(flags)
                .output()
                .unwrap();
            assert!(!out.status.success(), "{out:?}");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("ENOWORKSPACES"), "{command}: {out:?}");
            assert!(err.contains("This command does not support workspaces."));
        }
    }

    let pkg = member.join("node_modules/demo");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    let out = run(&member, &["demo", "--no-workspaces", "--", "echo", "-w"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "-w");
}

#[test]
fn noninteractive_notices_and_failure_details_use_the_selected_package() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = root.join("node_modules/demo");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"demo","version":"1.2.3","scripts":{"_explore":"exit 99"}}"#,
    )
    .unwrap();
    fs::write(
        pkg.join("event.cjs"),
        "console.log(process.env.npm_command, process.env.npm_lifecycle_event, process.argv[2])",
    )
    .unwrap();
    let out = run(root, &["demo", "--", "node", "event.cjs", "--silent"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "explore _explore --silent"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "mod notice run demo@1.2.3 _explore\nmod notice run node event.cjs --silent\n"
    );
    let out = run(root, &["demo", "--json", "--silent", "--", "exit", "7"]);
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], 7);
    assert_eq!(report["error"]["summary"], "command failed");
    let detail = report["error"]["detail"].as_str().unwrap();
    assert!(detail.ends_with("exit 7"), "{detail}");
    let out = run(
        root,
        &[
            "demo",
            "--json",
            "--",
            "echo --token=fixture > marker && exit 7",
        ],
    );
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("fixture"));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("fixture"));
}

#[test]
fn missing_installed_manifest_has_signed_enoent_status_and_no_shell() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("node_modules/empty")).unwrap();
    for pkg in ["absent", "empty"] {
        let out = run(
            root,
            &[pkg, "--silent", "--json", "--", "echo forbidden > marker"],
        );
        assert_eq!(
            out.status.code(),
            Some(if cfg!(windows) { -4058 } else { 254 }),
            "{out:?}"
        );
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOENT");
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(summary.contains(pkg) && summary.contains("package.json"));
        assert!(!root.join("node_modules").join(pkg).join("marker").exists());
    }
}

//! Integration coverage of npm/cli test/lib/commands/install-{ci-,}test.js.
use std::{fs, path::Path, process::Command};
fn run(dir: &Path, cmd: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .args([cmd, "--offline"])
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn install_then_test_and_propagate_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","scripts":{"test":"echo run >> tested && exit 6"}}"#,
    )
    .unwrap();
    for cmd in ["install-test", "install-ci-test", "it", "cit"] {
        let out = run(root, cmd, &[]);
        assert_eq!(out.status.code(), Some(6), "{out:?}");
        assert!(root.join("package-lock.json").is_file());
    }
    assert_eq!(
        fs::read_to_string(root.join("tested"))
            .unwrap()
            .lines()
            .count(),
        4
    );
}
#[test]
fn failed_install_skips_test() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","scripts":{"test":"echo run > tested"}}"#,
    )
    .unwrap();
    assert!(!run(root, "install-ci-test", &[]).status.success());
    assert!(
        !run(root, "install-test", &["--invalid-option"])
            .status
            .success()
    );
    assert!(!root.join("tested").exists());
}

#[test]
fn dry_run_still_tests_with_the_effective_install_script_policy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = serde_json::json!({
        "name":"app",
        "version":"1.0.0",
        "scripts":{
            "pretest":"echo before>>events",
            "test":"echo test>>events",
            "posttest":"echo after>>events"
        }
    });
    let lock = serde_json::json!({
        "name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":{"name":"app","version":"1.0.0"}}
    });
    let lock = lock.to_string();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    fs::write(root.join(".npmrc"), "ignore-scripts=true\n").unwrap();
    for alias in ["it", "cit"] {
        let invoke = |extra: &[&str]| {
            fs::write(root.join("events"), "").unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("npm_config_offline", "true")
                .args(["--dry-run", "true", alias, "--package-lock-only", "true"])
                .args(extra)
                .output()
                .unwrap();
            assert!(out.status.success(), "{alias} {extra:?}: {out:?}");
            assert_eq!(
                fs::read_to_string(root.join("package-lock.json")).unwrap(),
                lock
            );
            fs::read_to_string(root.join("events"))
                .unwrap()
                .replace("\r\n", "\n")
        };
        assert_eq!(invoke(&[]), "test\n");
        let all = ["--ignore-scripts=true", "--no-ignore-scripts"];
        assert_eq!(invoke(&all), "before\ntest\nafter\n");
        let test_only = ["--no-ignore-scripts", "--ignore-scripts", "true"];
        assert_eq!(invoke(&test_only), "test\n");
    }
}

#[test]
fn local_scope_flags_apply_to_install_before_the_test_runs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","scripts":{"test":"echo run >> tested"}}"#,
    )
    .unwrap();
    for args in [
        ["--global", "false", "it"],
        ["cit", "--global", "--local"],
        ["--location", "project", "sit"],
        ["clean-install-test", "--no-global", "true"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root)
            .args(args)
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
    }
    let log = fs::read_to_string(root.join("tested")).unwrap();
    assert_eq!(log.lines().count(), 4);
}

#[test]
fn composite_test_uses_the_install_configuration_and_command() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = serde_json::json!({
        "name":"project", "version":"1.0.0", "scripts":{"test":"node probe.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        r#"{"lockfileVersion":3,"packages":{"":{"name":"project","version":"1.0.0"}}}"#,
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_command, e.npm_lifecycle_event,
  e.npm_config_dry_run, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    for (alias, command) in [("it", "install-test"), ("cit", "install-ci-test")] {
        let out = run(root, alias, &["--dry-run", "--silent", "--no-audit"]);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!([command, "test", "true"])
        );
    }
    fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
    for alias in ["it", "cit"] {
        let out = run(root, alias, &["--dry-run", "--silent", "--if-present"]);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
    }
}

#[test]
fn composite_test_does_not_execute_the_root_for_an_explicit_member() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["member"],"scripts":{"test":"echo wrong > marker"}}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0","scripts":{"test":"echo chosen > marker"}}"#,
    )
    .unwrap();
    for alias in ["it", "cit"] {
        let out = run(
            root,
            alias,
            &["-w", "member", "--silent", "--no-audit", "--ignore-scripts"],
        );
        assert!(out.status.success(), "{alias}: {out:?}");
        assert!(!root.join("marker").exists());
        let marker = member.join("marker");
        assert_eq!(fs::read_to_string(&marker).unwrap().trim(), "chosen");
        fs::remove_file(marker).unwrap();
    }
}

#[test]
fn implicit_member_keeps_original_invocation_directory_after_install() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["member"],"scripts":{"test":"echo wrong > marker"}}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0","scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        member.join("probe.cjs"),
        r#"const path = require('path')
console.log(JSON.stringify([process.env.npm_package_name,
  path.relative(process.env.INIT_CWD, process.cwd())]))"#,
    )
    .unwrap();
    for alias in ["it", "cit"] {
        let out = run(
            &member,
            alias,
            &["--silent", "--no-audit", "--ignore-scripts"],
        );
        assert!(out.status.success(), "{alias} {out:?}");
        assert!(!root.join("marker").exists());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!(["member", ""])
        );
    }
}

#[test]
fn global_clean_install_rejects_before_deleting_files_or_running_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","scripts":{"test":"echo wrong > tested"}}"#,
    )
    .unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"project"}}}"#;
    fs::write(root.join("package-lock.json"), lock).unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    fs::write(modules.join("keep"), "untouched").unwrap();
    let hidden = r#"{"lockfileVersion":3,"packages":{}}"#;
    fs::write(modules.join(".package-lock.json"), hidden).unwrap();
    let invoke = |cmd: &str, setting: &str, flags: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env_remove("npm_config_global")
            .env_remove("npm_config_location")
            .args([cmd, "--silent", "--json", "--no-audit", "--offline"])
            .args(flags);
        match setting {
            "global" => command.env("npm_config_global", "true"),
            "location" => command.env("npm_config_location", "global"),
            _ => command.arg("-g"),
        };
        command.output().unwrap()
    };
    for cmd in ["ci", "cit", "clean-install-test"] {
        for source in ["global", "location", "cli"] {
            let out = invoke(cmd, source, &[]);
            assert_eq!(out.status.code(), Some(1), "{cmd} {source} {out:?}");
            assert!(out.stderr.is_empty(), "{out:?}");
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
                serde_json::json!({"error":{
                    "code":"ECIGLOBAL",
                    "summary":"`mod ci` does not work for global packages",
                    "detail":""
                }})
            );
            assert_eq!(
                fs::read_to_string(modules.join("keep")).unwrap(),
                "untouched"
            );
            assert_eq!(
                fs::read_to_string(modules.join(".package-lock.json")).unwrap(),
                hidden
            );
            assert_eq!(
                fs::read_to_string(root.join("package-lock.json")).unwrap(),
                lock
            );
            assert!(!root.join("tested").exists());
        }
    }
    for (source, flag) in [
        ("global", "--no-global"),
        ("location", "--location=project"),
    ] {
        let out = invoke("ci", source, &[flag, "--dry-run"]);
        assert!(out.status.success(), "{source} {out:?}");
    }
}

#[test]
fn global_install_test_uses_the_local_manifest_unless_prefix_is_explicit() {
    for explicit in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().join("prefix");
        let project = tmp.path().join("project");
        for (dir, name) in [(&project, "fixture"), (&prefix, "prefix-fixture")] {
            fs::create_dir(dir).unwrap();
            let package = serde_json::json!({
                "name":name,"version":"1.0.0","scripts":{"test":"node probe.cjs"}
            });
            fs::write(dir.join("package.json"), package.to_string()).unwrap();
            fs::write(
                dir.join("probe.cjs"),
                r#"const e = process.env
console.log(JSON.stringify([e.npm_command, e.npm_config_global, e.npm_package_name,
  require('path').relative(e.npm_config_global_prefix, e.EXPECTED_PREFIX)]))"#,
            )
            .unwrap();
        }
        let fallback = tmp.path().join("unused");
        let inherited = if explicit { &fallback } else { &prefix };
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(&project)
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("PREFIX", inherited)
            .env("npm_config_prefix", inherited)
            .env("EXPECTED_PREFIX", &prefix)
            .args([
                "it",
                "-g",
                "--offline",
                "--silent",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
            ]);
        if explicit {
            cmd.arg("--prefix").arg(&prefix);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{explicit} {out:?}");
        let expected = if explicit {
            "prefix-fixture"
        } else {
            "fixture"
        };
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!(["install-test", "true", expected, ""])
        );
        let modules = if cfg!(windows) {
            prefix.join("node_modules")
        } else {
            prefix.join("lib/node_modules")
        };
        assert_eq!(
            fs::canonicalize(modules.join("fixture")).unwrap(),
            fs::canonicalize(&project).unwrap()
        );
        assert!(!fallback.exists());
        assert!(!project.join("node_modules").exists());
        assert!(!project.join("package-lock.json").exists());
    }
}

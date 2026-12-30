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
// npm/cli 7acc3775 test/lib/commands/install-test.js "install fails"
// and "install and test": both phases must use the requested prefix.
#[test]
fn missing_install_test_prefix_never_runs_the_callers_test() {
    for (cmd, flag, created) in [
        ("it", "--dry-run", false),
        ("install-test", "--package-lock-only", false),
        ("it", "--ignore-scripts", true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"caller","scripts":{"test":"echo ran > marker"}}"#,
        )
        .unwrap();
        let out = run(root, cmd, &["--prefix", "absent", "--silent", flag]);
        assert!(!out.status.success(), "{cmd} {flag} {out:?}");
        assert_eq!(root.join("absent/package-lock.json").exists(), created);
        assert_eq!(root.join("absent").exists(), created);
        assert!(!root.join("marker").exists());
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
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
            "cli" => command.arg("-g"),
            _ => &mut command,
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
    for (cmd, flags, canonical) in [
        (
            "ci",
            &["--no-allow-unused-patches"][..],
            "allow-unused-patches",
        ),
        (
            "cit",
            &["--ignore-patch-failures=false"],
            "ignore-patch-failures",
        ),
        (
            "clean-install-test",
            &["--ignore-patch-failures", "--no-allow-unused-patches"],
            "allow-unused-patches",
        ),
    ] {
        let out = invoke(cmd, "patch", flags);
        assert_eq!(out.status.code(), Some(1), "{cmd} {out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!({"error":{
                "code":"ECIPATCHFLAG",
                "summary":format!("The --{canonical} flag is not allowed with `mod ci`."),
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

#[test]
fn install_test_global_environment_allows_per_key_local_overrides() {
    for (key, value, local) in [
        ("npm_config_global", "true", "--no-global"),
        ("NPM_CONFIG_LOCATION", "global", "--location=project"),
    ] {
        for override_scope in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("project");
            let prefix = tmp.path().join("prefix");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&prefix).unwrap();
            fs::write(
                root.join("package.json"),
                r#"{"name":"fixture","version":"1.0.0","scripts":{"test":"node probe.cjs"}}"#,
            )
            .unwrap();
            fs::write(
                root.join("probe.cjs"),
                "console.log(process.env.npm_command)",
            )
            .unwrap();
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            cmd.current_dir(&root)
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .env("PREFIX", &prefix)
                .env("npm_config_prefix", &prefix)
                .env_remove("NPM_CONFIG_GLOBAL")
                .env_remove("NPM_CONFIG_LOCATION")
                .env_remove("npm_config_global")
                .env_remove("npm_config_location")
                .env(key, value)
                .args([
                    "it",
                    "--offline",
                    "--silent",
                    "--ignore-scripts",
                    "--no-audit",
                    "--no-fund",
                ]);
            if override_scope {
                cmd.arg(local);
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{key} {override_scope} {out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "install-test");
            assert_eq!(root.join("package-lock.json").exists(), override_scope);
            let modules = if cfg!(windows) {
                prefix.join("node_modules")
            } else {
                prefix.join("lib/node_modules")
            };
            if override_scope {
                assert!(!modules.exists());
            } else {
                assert_eq!(
                    fs::canonicalize(modules.join("fixture")).unwrap(),
                    fs::canonicalize(&root).unwrap()
                );
            }
        }
    }
}

#[test]
fn clean_install_discards_package_operands_and_literal_script_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("store");
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"project"}}}"#;
    fs::write(root.join("package-lock.json"), lock).unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_command, e.npm_config_dry_run, process.argv.slice(2)]))"#,
    )
    .unwrap();
    for cmd in ["ci", "cit"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", &prefix)
            .env("npm_config_prefix", &prefix)
            .args([
                cmd,
                "ignored-package",
                "--silent",
                "--offline",
                "--dry-run",
                "--no-audit",
                "--no-fund",
                "--fetch-retries",
                "0",
                "--",
                "--global",
                "--workspace",
                "missing",
                "--allow-unused-patches",
                "--no-dry-run",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{cmd} {out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        if cmd == "ci" {
            assert!(out.stdout.is_empty());
        } else {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
                serde_json::json!(["install-ci-test", "true", []])
            );
        }
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock
        );
        assert!(!root.join("node_modules").exists());
        assert!(!prefix.exists());
    }
}

#[test]
fn uninstall_validates_literal_switches_as_packages_before_editing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let prefix = tmp.path().join("prefix");
    let local = root.join("local");
    fs::create_dir_all(&local).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
    let package = r#"{"name":"demo","version":"1.0.0"}"#;
    fs::write(local.join("package.json"), package).unwrap();
    let invoke = |cmd: &str, global: bool, spec: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(&root)
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("PREFIX", &prefix)
            .env("npm_config_prefix", &prefix)
            .args([
                cmd,
                "--silent",
                "--offline",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
            ]);
        if global {
            command.arg("-g").arg("--prefix").arg(&prefix);
        }
        if cmd != "install" {
            command.arg("--json");
        }
        command.args(["--", spec]).output().unwrap()
    };
    let out = invoke("install", false, "./local");
    assert!(out.status.success(), "{out:?}");
    let snapshot = || {
        [
            "package.json",
            "package-lock.json",
            "node_modules/.package-lock.json",
        ]
        .map(|path| fs::read(root.join(path)).unwrap())
    };
    let expected = snapshot();
    let sibling = if cfg!(windows) {
        prefix.join("node_modules/unrelated")
    } else {
        prefix.join("lib/node_modules/unrelated")
    };
    fs::create_dir_all(&sibling).unwrap();
    fs::write(
        sibling.join("package.json"),
        r#"{"name":"unrelated","version":"1.0.0"}"#,
    )
    .unwrap();
    for (alias, global) in [("uninstall", false), ("rm", true)] {
        let out = invoke(alias, global, "--save");
        assert_eq!(out.status.code(), Some(1), "{alias} {out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!({"error":{
                "code":"ERMARGS",
                "summary":"Remove arguments must only contain package names, eg:\n    mod rm <pkg>",
                "detail":""
            }})
        );
        assert_eq!(snapshot(), expected);
        assert_eq!(
            fs::canonicalize(root.join("node_modules/demo")).unwrap(),
            fs::canonicalize(&local).unwrap()
        );
        assert!(sibling.join("package.json").is_file());
    }
}

#[test]
fn configured_save_types_respect_explicit_false_and_environment_precedence() {
    for (project, env, flag, section) in [
        (true, false, None, "devDependencies"),
        (false, true, None, "devDependencies"),
        (true, false, Some("--no-save-dev"), "dependencies"),
        (false, true, Some("--save-prod"), "dependencies"),
        (true, false, Some("--save-prod"), ""),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("local")).unwrap();
        fs::write(
            root.join("local/package.json"),
            r#"{"name":"demo","version":"1.0.0"}"#,
        )
        .unwrap();
        let manifest = r#"{"name":"project"}"#;
        fs::write(root.join("package.json"), manifest).unwrap();
        if project {
            fs::write(root.join(".npmrc"), "save-dev=true\n").unwrap();
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .env_remove("npm_config_save_dev")
            .args([
                "install",
                "./local",
                "--offline",
                "--silent",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
            ]);
        if env {
            cmd.env("npm_config_save_dev", "true");
        }
        if let Some(flag) = flag {
            cmd.arg(flag);
        }
        if section.is_empty() {
            cmd.arg("--json");
        }
        let out = cmd.output().unwrap();
        let saved = fs::read_to_string(root.join("package.json")).unwrap();
        if section.is_empty() {
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert!(out.stdout.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                "Exit prior to config file resolving\ncause\n--save-dev cannot be provided when using --save-prod\n"
            );
            assert_eq!(saved, manifest);
            assert!(!root.join("package-lock.json").exists());
            assert!(!root.join("node_modules").exists());
        } else {
            assert!(out.status.success(), "{out:?}");
            let pkg: serde_json::Value = serde_json::from_str(&saved).unwrap();
            assert_eq!(pkg[section]["demo"], "file:local", "{pkg}");
        }
    }
}

#[test]
fn self_install_arguments_are_filtered_before_root_lifecycle_selection() {
    for extra in [None, Some("--ignore-scripts"), Some("./local")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"project","version":"1.0.0","scripts":{"preinstall":"node probe.cjs","install":"node probe.cjs"}}"#,
        )
        .unwrap();
        fs::write(
            root.join("probe.cjs"),
            r#"require('fs').appendFileSync('events', process.env.npm_lifecycle_event + '\n')"#,
        )
        .unwrap();
        fs::create_dir(root.join("local")).unwrap();
        fs::write(
            root.join("local/package.json"),
            r#"{"name":"demo","version":"1.0.0"}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args([
                "i",
                "--offline",
                "--silent",
                "--no-audit",
                "--no-fund",
                ".",
                "./",
                "missing/..",
            ])
            .args(extra)
            .output()
            .unwrap();
        assert!(out.status.success(), "{extra:?} {out:?}");
        if extra.is_none() {
            assert_eq!(
                fs::read_to_string(root.join("events")).unwrap(),
                "preinstall\ninstall\n"
            );
        } else {
            assert!(!root.join("events").exists());
        }
        let lock: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("package-lock.json")).unwrap()).unwrap();
        assert!(lock["packages"].get("node_modules/project").is_none());
        assert_eq!(
            lock["packages"].get("node_modules/demo").is_some(),
            extra == Some("./local")
        );
        assert!(!root.join("node_modules/project").exists());
        assert!(!root.join("missing").exists());
    }
}

#[test]
fn composite_lifecycle_exports_explicit_save_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"project"}}}"#;
    fs::write(root.join("package-lock.json"), lock).unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_save_dev, e.npm_config_save_bundle,
    e.npm_config_save, e.npm_config_save_exact]))"#,
    )
    .unwrap();
    for alias in ["it", "cit"] {
        for flags in [
            ["--save-dev", "--save-bundle", "--no-save"],
            ["-D", "-B", "--save=false"],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("PREFIX", root.join("prefix"))
                .env("npm_config_prefix", root.join("prefix"))
                .args([
                    alias,
                    "--dry-run",
                    "--offline",
                    "--silent",
                    "--no-audit",
                    "--no-fund",
                ])
                .args(flags)
                .output()
                .unwrap();
            assert!(out.status.success(), "{alias} {flags:?} {out:?}");
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
                serde_json::json!(["true", "true", "", null])
            );
            assert_eq!(
                fs::read_to_string(root.join("package-lock.json")).unwrap(),
                lock
            );
            assert!(!root.join("node_modules").exists());
        }
    }
}

#[test]
fn composite_lifecycle_keeps_the_outer_command_through_install_and_test() {
    for (alias, command) in [("it", "install-test"), ("cit", "install-ci-test")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let events = [
            "preinstall",
            "install",
            "postinstall",
            "pretest",
            "test",
            "posttest",
        ];
        let mut pkg = serde_json::json!({"name":"project","version":"1.0.0"});
        for event in events {
            pkg["scripts"][event] = "node probe.cjs".into();
        }
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let lock = serde_json::json!({
            "name":"project","version":"1.0.0","lockfileVersion":3,
            "packages":{"":{"name":"project","version":"1.0.0","hasInstallScript":true}}
        });
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        fs::write(
            root.join("probe.cjs"),
            r#"const e = process.env
require('fs').appendFileSync('events', e.npm_command + ' ' + e.npm_lifecycle_event + '\n')"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args([alias, "--offline", "--silent", "--no-audit", "--no-fund"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{alias} {out:?}");
        assert_eq!(
            fs::read_to_string(root.join("events")).unwrap(),
            events.map(|e| format!("{command} {e}\n")).concat()
        );
    }
}

#[test]
fn dry_run_executes_only_enabled_project_hooks_without_replacing_modules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let local = root.join("local");
    fs::create_dir(&local).unwrap();
    fs::write(
        local.join("package.json"),
        serde_json::json!({
            "name":"demo","version":"1.0.0",
            "scripts":{"install":"node -e \"require('fs').writeFileSync('ran', 'wrong')\""}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        serde_json::json!({
            "name":"project","version":"1.0.0","dependencies":{"demo":"file:local"},
            "scripts":{"preinstall":"node probe.cjs","postinstall":"node probe.cjs"}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"require('fs').appendFileSync('events', process.env.npm_lifecycle_event + '\n')"#,
    )
    .unwrap();
    let invoke = |cmd: &str, flags: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args([cmd, "--offline", "--silent", "--no-audit", "--no-fund"])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{cmd} {flags:?} {out:?}");
    };
    invoke("install", &["--ignore-scripts"]);
    let marker = root.join("node_modules/keep");
    fs::write(&marker, b"existing").unwrap();
    let locks = || {
        ["package-lock.json", "node_modules/.package-lock.json"]
            .map(|path| fs::read(root.join(path)).unwrap())
    };
    let before = locks();
    for cmd in ["install", "ci"] {
        invoke(cmd, &["--dry-run", "--ignore-scripts"]);
        assert!(!root.join("events").exists());
        invoke(cmd, &["--dry-run"]);
        assert_eq!(
            fs::read_to_string(root.join("events")).unwrap(),
            "preinstall\npostinstall\n"
        );
        fs::remove_file(root.join("events")).unwrap();
        assert!(!local.join("ran").exists());
        assert_eq!(fs::read(&marker).unwrap(), b"existing");
        assert_eq!(locks(), before);
    }
    invoke("install", &["--dry-run", "./local"]);
    assert!(!root.join("events").exists());
    assert!(!local.join("ran").exists());
    assert_eq!(locks(), before);
}

#[test]
fn lock_only_install_brackets_publication_with_project_hooks() {
    for ignored in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            serde_json::json!({
                "name":"project","version":"1.0.0",
                "scripts":{"preinstall":"node probe.cjs","install":"node probe.cjs","prepare":"node probe.cjs"}
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            root.join("probe.cjs"),
            r#"const fs = require('fs')
const event = process.env.npm_lifecycle_event
fs.appendFileSync('events', event + ' ' + fs.existsSync('package-lock.json') + '\n')"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args([
                "install",
                "--package-lock-only",
                "--offline",
                "--silent",
                "--no-audit",
                "--no-fund",
            ])
            .arg(format!("--ignore-scripts={ignored}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(root.join("package-lock.json").is_file());
        assert!(!root.join("node_modules").exists());
        if ignored {
            assert!(!root.join("events").exists());
        } else {
            assert_eq!(
                fs::read_to_string(root.join("events")).unwrap(),
                "preinstall false\ninstall true\nprepare true\n"
            );
        }
    }
}

#[test]
fn preinstall_can_generate_a_direct_dependency_before_resolution() {
    for dry in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            serde_json::json!({
                "name":"project","version":"1.0.0","dependencies":{"demo":"file:vendor"},
                "scripts":{"preinstall":"node probe.cjs","install":"node probe.cjs"}
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            root.join("probe.cjs"),
            r#"const fs = require('fs')
const event = process.env.npm_lifecycle_event
if (event === 'preinstall') {
  fs.mkdirSync('vendor')
  fs.writeFileSync('vendor/package.json', JSON.stringify({name: 'demo', version: '1.0.0'}))
}
const lock = fs.existsSync('package-lock.json')
const installed = fs.existsSync('node_modules/demo/package.json')
fs.appendFileSync('events', [event, lock, installed].join(' ') + '\n')"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args([
                "install",
                "--offline",
                "--silent",
                "--no-audit",
                "--no-fund",
            ])
            .arg(format!("--dry-run={dry}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        if dry {
            assert_eq!(
                fs::read_to_string(root.join("events")).unwrap(),
                "preinstall false false\ninstall false false\n"
            );
            assert!(root.join("vendor/package.json").is_file());
            assert!(!root.join("node_modules").exists());
            assert!(!root.join("package-lock.json").exists());
            continue;
        }
        assert_eq!(
            fs::read_to_string(root.join("events")).unwrap(),
            "preinstall false false\ninstall true true\n"
        );
        let lock: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("package-lock.json")).unwrap()).unwrap();
        assert_eq!(lock["packages"]["node_modules/demo"]["link"], true);
        assert_eq!(lock["packages"]["vendor"]["version"], "1.0.0");
    }
}

#[test]
fn clean_install_reloads_owner_scripts_without_mutating_the_frozen_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = serde_json::json!({
        "name":"project","version":"1.0.0",
        "scripts":{"preinstall":"node probe.cjs seed","install":"node probe.cjs stale",
                   "postinstall":"node probe.cjs stale","prepare":"node probe.cjs removed"}
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"project","version":"1.0.0","hasInstallScript":true}}}"#;
    fs::write(root.join("package-lock.json"), lock).unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    fs::write(modules.join("old"), b"before").unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const fs = require("fs")
const pkg = JSON.parse(fs.readFileSync("package.json"))
const event = process.env.npm_lifecycle_event
if (event === "preinstall") {
  if (fs.readdirSync("node_modules").length) process.exit(7)
  pkg.scripts.install = "node probe.cjs new"
} else if (event === "install") {
  pkg.scripts.postinstall = "node probe.cjs fresh"
  delete pkg.scripts.prepare
}
fs.writeFileSync("package.json", JSON.stringify(pkg))
fs.appendFileSync("events", [event, process.argv[2], process.env.npm_package_name].join(" ") + "\n")"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root.join("prefix"))
        .env("npm_config_prefix", root.join("prefix"))
        .args(["ci", "--offline", "--silent", "--no-audit", "--no-fund"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        fs::read_to_string(root.join("events")).unwrap(),
        "preinstall seed project\ninstall new project\npostinstall fresh project\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock
    );
    assert!(!modules.join("old").exists());
}

#[test]
fn ci_owner_postinstall_failure_leaves_the_verified_tree_and_hidden_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let vendor = root.join("vendor");
    fs::create_dir(&vendor).unwrap();
    fs::write(
        vendor.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        serde_json::json!({
            "name":"project","version":"1.0.0","dependencies":{"demo":"file:vendor"},
            "scripts":{"postinstall":"exit 7","test":"echo unexpected > ran"}
        })
        .to_string(),
    )
    .unwrap();
    let invoke = |cmd: &str, flag: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args([
                cmd,
                flag,
                "--offline",
                "--silent",
                "--no-audit",
                "--no-fund",
            ])
            .output()
            .unwrap()
    };
    let seed = invoke("install", "--ignore-scripts");
    assert!(seed.status.success(), "{seed:?}");
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let modules = root.join("node_modules");
    let hidden = fs::read(modules.join(".package-lock.json")).unwrap();
    for cmd in ["ci", "cit"] {
        fs::write(modules.join("old"), b"obsolete").unwrap();
        let out = invoke(cmd, "--json");
        assert_eq!(out.status.code(), Some(7), "{cmd} {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], 7);
        assert_eq!(report["error"]["summary"], "command failed");
        #[cfg(unix)]
        assert_eq!(report["error"]["detail"], "sh -c exit 7");
        assert!(!modules.join("old").exists());
        assert!(!root.join("ran").exists());
        assert_eq!(
            fs::canonicalize(modules.join("demo")).unwrap(),
            fs::canonicalize(&vendor).unwrap()
        );
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
        assert_eq!(
            fs::read(modules.join(".package-lock.json")).unwrap(),
            hidden
        );
    }
}

#[test]
fn owner_hook_diagnostics_redact_credentials_before_reporting_the_status() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let synthetic = "credential-placeholder";
    let script = format!("node -e \"process.exit(9)\" https://demo:{synthetic}@registry.invalid/");
    fs::write(
        root.join("package.json"),
        serde_json::json!({
            "name":"project","version":"1.0.0","scripts":{"preinstall":script}
        })
        .to_string(),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root.join("prefix"))
        .env("npm_config_prefix", root.join("prefix"))
        .args(["install", "--json", "--offline", "--no-audit", "--no-fund"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(9));
    for bytes in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains(synthetic));
        assert!(text.contains("https://demo:***@registry.invalid/"));
    }
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}

#[cfg(unix)]
#[test]
fn ci_propagates_owner_termination_after_cleaning_without_printing_json() {
    use std::os::unix::process::ExitStatusExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        serde_json::json!({
            "name":"project","version":"1.0.0",
            "scripts":{"preinstall":"kill -TERM $$","install":"echo unexpected > ran"}
        })
        .to_string(),
    )
    .unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"project","version":"1.0.0","hasInstallScript":true}}}"#;
    fs::write(root.join("package-lock.json"), lock).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::write(root.join("node_modules/old"), b"obsolete").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root.join("prefix"))
        .env("npm_config_prefix", root.join("prefix"))
        .args([
            "ci",
            "--json",
            "--silent",
            "--offline",
            "--no-audit",
            "--no-fund",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.signal(), Some(libc::SIGTERM), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    assert!(!root.join("ran").exists());
    assert!(!root.join("node_modules/old").exists());
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock
    );
}

#[test]
fn owner_install_failure_replaces_the_success_report_in_all_install_modes() {
    for flags in [&[][..], &["--dry-run"], &["--package-lock-only"]] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"project","version":"1.0.0","scripts":{"postinstall":"exit 7"}}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args(["install", "--json", "--offline", "--no-audit", "--no-fund"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(7), "{flags:?} {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], 7);
        assert_eq!(report["error"]["summary"], "command failed");
        assert!(report.get("added").is_none());
        assert_eq!(
            root.join("package-lock.json").exists(),
            !flags.contains(&"--dry-run")
        );
    }
}

#[test]
fn owner_bootstrap_can_declare_a_dependency_but_cannot_bypass_source_policy() {
    for allowed in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"project","version":"1.0.0","scripts":{"preinstall":"node declare.cjs"}}"#,
        )
        .unwrap();
        fs::write(
            root.join("declare.cjs"),
            r#"const fs = require('fs')
const pkg = JSON.parse(fs.readFileSync('package.json'))
fs.mkdirSync('vendor')
fs.writeFileSync('vendor/package.json', JSON.stringify({name: 'demo', version: '1.0.0'}))
pkg.dependencies = {demo: 'file:vendor'}
fs.writeFileSync('package.json', JSON.stringify(pkg))"#,
        )
        .unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", root.join("prefix"))
            .env("npm_config_prefix", root.join("prefix"))
            .args(["install", "--offline", "--no-audit", "--no-fund"]);
        if !allowed {
            cmd.arg("--allow-directory=none");
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.success(), allowed, "{out:?}");
        assert!(root.join("vendor/package.json").is_file());
        if allowed {
            for file in ["package-lock.json", "node_modules/.package-lock.json"] {
                let lock: serde_json::Value =
                    serde_json::from_slice(&fs::read(root.join(file)).unwrap()).unwrap();
                assert_eq!(lock["packages"]["node_modules/demo"]["link"], true);
            }
            assert_eq!(
                fs::canonicalize(root.join("node_modules/demo")).unwrap(),
                fs::canonicalize(root.join("vendor")).unwrap()
            );
        } else {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("EALLOWDIRECTORY"),
                "{out:?}"
            );
            assert!(!root.join("package-lock.json").exists());
            assert!(!root.join("node_modules/demo").exists());
        }
    }
}

#[test]
fn owner_notices_precede_install_and_ci_hooks_and_respect_loglevel() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.2.3","scripts":{
            "preinstall":"echo preinstall","install":"echo install","postinstall":"echo postinstall"
        }}"#,
    )
    .unwrap();
    let expected = concat!(
        "mod notice run demo@1.2.3 preinstall\nmod notice run echo preinstall\n",
        "mod notice run demo@1.2.3 install\nmod notice run echo install\n",
        "mod notice run demo@1.2.3 postinstall\nmod notice run echo postinstall\n"
    );
    for command in ["install", "ci"] {
        for (level, stderr) in [("notice", expected), ("warn", ""), ("silent", "")] {
            let out = run(
                root,
                command,
                &["--no-audit", "--no-fund", "--loglevel", level],
            );
            assert!(out.status.success(), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stderr), stderr);
            assert!(String::from_utf8_lossy(&out.stdout).contains("postinstall"));
        }
        let out = run(
            root,
            command,
            &["--no-audit", "--no-fund", "--ignore-scripts"],
        );
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stdout).contains("postinstall"));
    }
}

#[test]
fn composite_notices_share_one_history_without_skipping_repeated_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.2.3","scripts":{"install":"echo shared","test":"echo shared"}}"#,
    )
    .unwrap();
    for command in ["it", "cit"] {
        let out = run(
            root,
            command,
            &["--no-audit", "--no-fund", "--loglevel", "notice"],
        );
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            concat!(
                "mod notice run demo@1.2.3 install\n",
                "mod notice run echo shared\n",
                "mod notice run demo@1.2.3 test\n"
            )
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter(|line| *line == "shared")
                .count(),
            2
        );
    }
}

#[test]
fn missing_explicit_shell_returns_enoent_only_when_an_owner_hook_runs() {
    for command in ["install", "ci", "it", "cit"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let shell = root.join("missing-shell");
        fs::write(
            root.join("package.json"),
            r#"{"scripts":{"preinstall":"echo should-not-run > marker","test":"echo ok"}}"#,
        )
        .unwrap();
        let lock = run(
            root,
            "install",
            &["--ignore-scripts", "--package-lock-only"],
        );
        assert!(lock.status.success(), "{lock:?}");
        let out = run(
            root,
            command,
            &[
                "--silent",
                "--json",
                "--no-fund",
                "--no-audit",
                "--script-shell",
                shell.to_str().unwrap(),
            ],
        );
        assert_eq!(
            out.status.code(),
            Some(if cfg!(windows) { -4058 } else { 254 }),
            "{command}: {out:?}"
        );
        assert!(out.stderr.is_empty(), "{out:?}");
        let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(response["error"]["code"], "ENOENT");
        assert_eq!(
            response["error"]["summary"],
            format!("spawn {} ENOENT", shell.display())
        );
        assert!(!response.to_string().contains("should-not-run"));
        assert!(!root.join("marker").exists());
        let skipped = run(
            root,
            "ci",
            &[
                "--ignore-scripts",
                "--script-shell",
                shell.to_str().unwrap(),
            ],
        );
        assert!(skipped.status.success(), "{skipped:?}");
    }
}

#[test]
fn nullable_cli_shell_reset_reaches_install_hooks_and_the_following_test() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"preinstall":"echo pre >> markers","test":"echo test >> markers"}}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), "script-shell=absent-for-test\n").unwrap();
    for (action, reset) in [
        ("install", "--no-script-shell"),
        ("ci", "--script-shell="),
        ("it", "--script-shell=null"),
        ("cit", "--script-shell=false"),
    ] {
        let out = run(
            root,
            action,
            &["--silent", "--no-fund", "--no-audit", reset],
        );
        assert!(out.status.success(), "{action} {reset} {out:?}");
        let markers = fs::read_to_string(root.join("markers")).unwrap();
        let expected = if matches!(action, "it" | "cit") {
            "pre test"
        } else {
            "pre"
        };
        assert_eq!(
            markers.split_whitespace().collect::<Vec<_>>().join(" "),
            expected
        );
        fs::remove_file(root.join("markers")).unwrap();
    }
    let out = run(
        root,
        "install",
        &["--silent", "--json", "--no-script-shell", "--offline"],
    );
    assert_eq!(
        out.status.code(),
        Some(if cfg!(windows) { -4058 } else { 254 }),
        "{out:?}"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["summary"], "spawn --offline ENOENT");
    assert!(!root.join("markers").exists());
}

#[test]
fn owner_hooks_share_leading_and_inline_switches_but_not_ci_literal_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","scripts":{"preinstall":"node flags.cjs","test":"node flags.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("flags.cjs"),
        r#"const e = process.env
const row = [e.npm_lifecycle_event, e.npm_config_workspaces_update, e.npm_config_update_notifier,
    e.npm_config_foreground_scripts, e.npm_config_rebuild_bundle]
require('fs').appendFileSync('flags', JSON.stringify(row) + '\n')"#,
    )
    .unwrap();
    let check = |args: &[&str], expected: serde_json::Value| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env_remove("npm_config_update_notifier")
            .env_remove("npm_config_workspaces_update")
            .env_remove("npm_config_foreground_scripts")
            .env_remove("npm_config_rebuild_bundle")
            .args(["--offline", "--silent", "--no-audit", "--no-fund"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let flags = root.join("flags");
        let rows = fs::read_to_string(&flags)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(serde_json::Value::Array(rows), expected);
        fs::remove_file(flags).unwrap();
    };
    check(
        &[
            "--workspaces-update",
            "false",
            "it",
            "--foreground-scripts=true",
            "--no-rebuild-bundle",
            "--no-update-notifier",
        ],
        serde_json::json!([
            ["preinstall", "", "", "true", ""],
            ["test", "", "", "true", ""]
        ]),
    );
    check(
        &["ci", "--", "--foreground-scripts", "--no-workspaces-update"],
        serde_json::json!([["preinstall", null, null, null, null]]),
    );
}

#[test]
fn include_dev_keeps_the_earlier_omit_layers_production_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","scripts":{"preinstall":"node probe.cjs","test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const e = process.env
const row = [e.npm_lifecycle_event, e.NODE_ENV, e.npm_config_omit, e.npm_config_include]
require('fs').appendFileSync('envs', JSON.stringify(row) + '\n')"#,
    )
    .unwrap();
    let check = |args: &[&str], expected: serde_json::Value| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env_remove("NODE_ENV")
            .env_remove("npm_config_omit")
            .env_remove("npm_config_include")
            .args(args)
            .args(["--silent", "--offline", "--no-audit", "--no-fund"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let file = root.join("envs");
        let rows = fs::read_to_string(&file)
            .unwrap()
            .lines()
            .map(|row| serde_json::from_str::<serde_json::Value>(row).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(serde_json::Value::Array(rows), expected);
        fs::remove_file(file).unwrap();
    };
    fs::write(root.join(".npmrc"), "omit[]=dev\n").unwrap();
    for action in ["it", "cit"] {
        check(
            &[action, "--include=dev"],
            serde_json::json!([
                ["preinstall", "production", "dev", "dev"],
                ["test", "production", "dev", "dev"]
            ]),
        );
    }
    fs::remove_file(root.join(".npmrc")).unwrap();
    check(
        &[
            "exec",
            "--omit=dev",
            "--omit",
            "optional",
            "-c",
            "node probe.cjs",
        ],
        serde_json::json!([["npx", "production", "dev\n\noptional", null]]),
    );
    check(
        &["install", "--omit=dev", "--omit", "optional"],
        serde_json::json!([["preinstall", "production", "dev\n\noptional", null]]),
    );
}

#[test]
fn member_config_is_reported_once_only_when_discovery_ignores_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["member"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0","scripts":{"test":"echo ok"}}"#,
    )
    .unwrap();
    fs::write(member.join(".npmrc"), "ignore-scripts=true\n").unwrap();
    for action in ["test", "exec", "it", "cit"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(&member)
            .args([action, "--offline", "--loglevel=warn"]);
        if action == "exec" {
            command.args(["-c", "echo ok"]);
        } else if matches!(action, "it" | "cit") {
            command.args(["--no-audit", "--no-fund"]);
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{action} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err.lines().count(), 1, "{action} {out:?}");
        assert!(err.starts_with("mod warn config ignoring workspace config at "));
        assert!(err.trim_end().ends_with(".npmrc"));
    }
    for (cwd, args) in [
        (member.as_path(), &["--silent"][..]),
        (
            member.as_path(),
            &["--no-workspaces", "--loglevel=warn"][..],
        ),
        (root, &["-w", "member", "--loglevel=warn"][..]),
    ] {
        let out = run(cwd, "test", args);
        assert!(out.status.success(), "{args:?} {out:?}");
        assert!(out.stderr.is_empty(), "{args:?} {out:?}");
    }
}

#[test]
fn nullable_legacy_overrides_do_not_reapply_dev_omission_after_list_replacement() {
    for (setting, flags) in [
        ("only=prod", &["--no-only"][..]),
        ("production=true", &["--production=null"][..]),
        ("production=true", &["--production", "null"][..]),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dep = root.join("dep");
        fs::create_dir(&dep).unwrap();
        fs::write(
            dep.join("package.json"),
            r#"{"name":"dep","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"app","devDependencies":{"dep":"file:dep"}}"#,
        )
        .unwrap();
        fs::write(root.join(".npmrc"), setting).unwrap();
        for command in ["install", "ci"] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(flags)
                .args([
                    command,
                    "--offline",
                    "--silent",
                    "--omit=peer",
                    "--no-audit",
                    "--no-fund",
                ])
                .output()
                .unwrap();
            assert!(out.status.success(), "{command} {flags:?} {out:?}");
            assert_eq!(
                root.join("node_modules/dep").canonicalize().unwrap(),
                dep.canonicalize().unwrap()
            );
        }
    }
}

#[test]
fn legacy_options_warn_once_per_source_and_not_again_during_composite_tests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","scripts":{"test":"echo ok"}}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), "production=false\n").unwrap();
    let project = "mod warn config production Use `--omit=dev` instead.\n";
    for action in ["install", "ci", "it", "cit", "exec"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command.current_dir(root).args([
            action,
            "--offline",
            "--loglevel=warn",
            "--no-fund",
            "--no-audit",
            "--also=dev",
            "--only=prod",
        ]);
        if action == "exec" {
            command.args(["-c", "echo ok"]);
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{action} {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "mod warn config also Please use --include=dev instead.\n\
                 mod warn config only Use `--omit=dev` to omit dev dependencies from the install.\n\
                 {project}"
            )
        );
    }
    let out = run(
        root,
        "install",
        &[
            "--loglevel=warn",
            "--no-fund",
            "--no-audit",
            "--production=true",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), project.repeat(2));
}

#[test]
fn run_and_exec_parse_legacy_cache_limits_without_exposing_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","scripts":{"check":"echo ok"}}"#,
    )
    .unwrap();
    for action in ["run", "exec"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command.current_dir(root).args([
            "--cache-min",
            "2",
            action,
            "--loglevel=warn",
            "--offline",
            "--legacy-bundling",
            "--cache-max=20",
            "--global-style",
        ]);
        if action == "exec" {
            command.args(["-c", "echo ok"]);
        } else {
            command.arg("check");
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{action} {out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        let keys = stderr
            .lines()
            .map(|line| {
                line.strip_prefix("mod warn config ")
                    .unwrap()
                    .split(' ')
                    .next()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            ["cache-min", "legacy-bundling", "cache-max", "global-style"]
        );
    }
}

#[test]
fn workspace_config_warning_follows_the_invocation_not_the_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["a","b"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("package-lock.json"),
        r#"{"name":"root","lockfileVersion":3,"packages":{
        "":{"name":"root","workspaces":["a","b"]},
        "a":{"name":"a","version":"1.0.0"},"b":{"name":"b","version":"1.0.0"},
        "node_modules/a":{"resolved":"a","link":true},"node_modules/b":{"resolved":"b","link":true}
    }}"#,
    )
    .unwrap();
    for member in ["a", "b"] {
        let dir = root.join(member);
        fs::create_dir(&dir).unwrap();
        let manifest =
            serde_json::json!({"name":member,"version":"1.0.0","scripts":{"test":"echo ok"}});
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let cwd = root.join("a");
    fs::write(cwd.join(".npmrc"), "color=false\n").unwrap();
    for action in ["test", "exec", "install", "ci"] {
        for explicit in [false, true] {
            let mut args = vec!["--loglevel=warn"];
            if explicit {
                args.extend(["--prefix", "..", "-w", "a"]);
            } else {
                args.extend(["-w", "b"]);
            }
            if action == "exec" {
                args.extend(["-c", "echo ok"]);
            } else if matches!(action, "install" | "ci") {
                args.extend(["--dry-run", "--no-audit", "--no-fund", "--ignore-scripts"]);
            }
            let out = run(&cwd, action, &args);
            assert!(out.status.success(), "{action} {args:?} {out:?}");
            let log = String::from_utf8(out.stderr).unwrap();
            if explicit {
                assert!(log.is_empty(), "{action} {log}");
            } else {
                assert_eq!(log.lines().count(), 1, "{action} {log}");
                assert!(log.starts_with("mod warn config ignoring workspace config at "));
                assert!(log.trim_end().ends_with(".npmrc"));
            }
        }
    }
}

// npm/cli 7acc3775 test/lib/npm.js "forceful loading". The warning is
// emitted before command errors and only once across install and test.
#[test]
fn install_commands_report_force_once_even_if_test_cannot_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","scripts":{"test":"echo ok"}}"#,
    )
    .unwrap();
    let warning = "using --force Recommended protections disabled.";
    for (cmd, ok) in [
        ("cit", false),
        ("uninstall", false),
        ("install", true),
        ("ci", true),
        ("it", true),
        ("cit", true),
        ("update", true),
    ] {
        let out = run(root, cmd, &["--force", "--loglevel=warn", "--no-color"]);
        assert_eq!(out.status.success(), ok, "{cmd}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err.matches(warning).count(), 1, "{cmd}: {err}");
    }
    for flag in ["--no-force", "--loglevel=error", "--silent"] {
        let out = run(root, "it", &["--force", flag]);
        assert!(out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains(warning));
    }
}

// npm/cli 7acc3775 lib/commands/install-{ci-,}test.js dispatch through
// npm.exec twice, and test dispatches again through the lifecycle command.
#[test]
fn composite_commands_check_developer_engines_at_each_dispatch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut pkg = serde_json::json!({
        "name":"app","version":"1.0.0",
        "devEngines":{"cpu":{"name":"impossible","onFail":"warn"}},
        "scripts":{"test":"echo ran >> tested"}
    });
    let manifest = root.join("package.json");
    fs::write(&manifest, pkg.to_string()).unwrap();
    let marker = root.join("tested");
    for (cmd, count) in [("install", 1), ("it", 4), ("ci", 1), ("cit", 4)] {
        let out = run(root, cmd, &["--ignore-scripts", "--loglevel=warn"]);
        assert!(out.status.success(), "{cmd} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            err.matches("Invalid devEngines.cpu").count(),
            count,
            "{err}"
        );
    }
    assert_eq!(fs::read_to_string(&marker).unwrap().lines().count(), 2);
    pkg["devEngines"]["cpu"]["onFail"] = "error".into();
    fs::write(&manifest, pkg.to_string()).unwrap();
    for cmd in ["it", "cit"] {
        let out = run(root, cmd, &["--loglevel=warn"]);
        assert_eq!(out.status.code(), Some(1), "{cmd} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err.matches("Invalid devEngines.cpu").count(), 1, "{err}");
    }
    assert_eq!(fs::read_to_string(&marker).unwrap().lines().count(), 2);
}

// npm/cli 7acc3775 test/lib/commands/install.js "with args does not run
// lifecycle scripts". nopt splits non-boolean save values into requests.
#[test]
fn inline_save_operands_are_installed_without_running_owner_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    for (flag, section) in [
        ("--save-dev", "devDependencies"),
        ("-D", "devDependencies"),
        ("--no-save-dev", "dependencies"),
        ("--save-exact", "dependencies"),
        ("--save-bundle", "dependencies"),
        ("--save", "dependencies"),
    ] {
        let app = tmp.path().join(flag);
        fs::create_dir(&app).unwrap();
        let pkg = serde_json::json!({
            "name":"app","version":"1.0.0",
            "scripts":{"preinstall":"echo ran > marker"}
        });
        fs::write(app.join("package.json"), pkg.to_string()).unwrap();
        // A sibling requires an explicit file: argument. Also exercise a
        // plain relative operand inside the project without that grant.
        let (request, target, saved_spec) = if flag == "-D" {
            let local = app.join("lib");
            fs::create_dir(&local).unwrap();
            fs::copy(lib.join("package.json"), local.join("package.json")).unwrap();
            ("./lib", local, "file:lib")
        } else {
            ("file:../lib", lib.clone(), "file:../lib")
        };
        let arg = format!("{flag}={request}");
        let out = run(&app, "install", &["--no-audit", "--no-fund", &arg]);
        assert!(out.status.success(), "{arg} {out:?}");
        assert!(!app.join("marker").exists(), "{arg}");
        let raw = fs::read(app.join("package.json")).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(saved[section]["lib"], saved_spec, "{arg} {saved}");
        if flag == "--save-bundle" {
            assert_eq!(saved["bundleDependencies"], serde_json::json!(["lib"]));
        }
        let linked = app.join("node_modules/lib").canonicalize().unwrap();
        assert_eq!(linked, target.canonicalize().unwrap());
    }
}

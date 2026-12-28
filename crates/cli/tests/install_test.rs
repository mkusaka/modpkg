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

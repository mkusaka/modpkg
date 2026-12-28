//! CLI-level validation behavior from npm/cli test/lib/base-cmd.js.
use std::{
    fs,
    process::{Command, Output},
};
fn run(user: &str, args: &[&str]) -> Output {
    let root = tempfile::tempdir().unwrap();
    let userconfig = root.path().join("user.npmrc");
    fs::write(&userconfig, user).unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"foo","version":"1.0.0","homepage":"https://example.com"}"#,
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(root.path())
        .env("HOME", root.path())
        .env("npm_config_userconfig", userconfig)
        .env("npm_config_globalconfig", root.path().join("global.npmrc"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn unknown_flags() {
    for (args, expected) in [
        (vec!["docs", "--unknown-flag"], "Unknown cli flag:"),
        (
            vec!["docs", "--unknown-one", "--unknown-two"],
            "Unknown cli flags:",
        ),
    ] {
        let out = run("", &args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains("EUNKNOWNCONFIG") && err.contains(expected),
            "{out:?}"
        );
        for flag in &args[1..] {
            assert!(err.contains(flag), "{err}");
        }
    }
}
#[test]
fn bypass_config() {
    let out = run(
        "bogus-user-key=yes\nstrict-npmrc=true",
        &["config", "get", "registry"],
    );
    assert!(
        out.status.success() && !String::from_utf8_lossy(&out.stderr).contains("bogus-user-key"),
        "{out:?}"
    );
}
#[test]
fn strict_install() {
    let out = run(
        "bogus-user-key=value-not-for-output",
        &[
            "install",
            "--offline",
            "--strict-npmrc",
            "--unknown-cli=also-private",
        ],
    );
    let msg = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success()
            && msg.contains("EUNKNOWNCONFIG")
            && msg.contains("--unknown-cli")
            && msg.contains("bogus-user-key"),
        "{out:?}"
    );
    assert!(!msg.contains("value-not-for-output") && !msg.contains("also-private"));
}

#[test]
fn aliases_report_unknown_options_without_values_in_json() {
    for command in [
        "list",
        "la",
        "why",
        "query",
        "pkg",
        "rum",
        "x",
        "prefix",
        "root",
        "help-search",
        "diff",
        "explore",
        "sbom",
        "patch",
    ] {
        let args = [
            "--unknown-first",
            command,
            "--unknown-second=private-value",
            "--silent",
            "--json",
            "--",
            "--literal",
        ];
        let out = run("", &args);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let expected = concat!(
            "Unknown cli flags:\n  - --unknown-first\n  - --unknown-second\n",
            "Run `npm help config` for supported options."
        );
        assert_eq!(report["error"]["code"], "EUNKNOWNCONFIG");
        assert_eq!(report["error"]["summary"], expected);
        assert_eq!(report["error"]["detail"], "");
    }
}

#[test]
fn path_commands_validate_configuration_after_workspace_selection() {
    for action in ["prefix", "root"] {
        let user = "bad-user-key=private-value\nstrict-npmrc=true\n";
        let out = run(user, &[action, "--no-strict-npmrc"]);
        assert!(out.status.success(), "{out:?}");
        let warning = String::from_utf8_lossy(&out.stderr);
        assert_eq!(warning.matches("bad-user-key").count(), 1);
        assert!(!warning.contains("private-value"));

        let out = run(user, &[action, "--bad-cli-key=private-value", "--json"]);
        assert!(!out.status.success());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(summary.contains("--bad-cli-key"));
        assert!(summary.contains("bad-user-key"));
        assert!(!summary.contains("private-value"));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("mod error code EUNKNOWNCONFIG"));
        assert!(!err.contains("private-value"));

        let out = run(user, &[action, "--workspaces", "--bad-cli-key"]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("ENOWORKSPACES"), "{out:?}");
        assert!(!err.contains("bad-cli-key"));
    }
}

#[test]
fn pkg_applies_strict_npmrc_before_editing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    let original = r#"{"name":"demo"}"#;
    fs::write(&path, original).unwrap();
    fs::write(dir.path().join(".npmrc"), "unknown-field=private-value").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .env("npm_config_userconfig", dir.path().join("user.npmrc"))
        .args(["--strict-npmrc", "true", "pkg", "set", "name=changed"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("EUNKNOWNCONFIG") && err.contains("unknown-field"));
    assert!(!err.contains("private-value"));
    assert_eq!(fs::read_to_string(path).unwrap(), original);

    let out = run(
        "unknown-field=private-value\nstrict-npmrc=true\n",
        &["pkg", "--no-strict-npmrc", "get", "name"],
    );
    assert!(out.status.success(), "{out:?}");
    let warning = String::from_utf8_lossy(&out.stderr);
    assert_eq!(warning.matches("unknown-field").count(), 1);
}

#[test]
fn inherited_force_warning_respects_explicit_overrides() {
    for args in [&["prefix"][..], &["root"], &["pkg", "get", "name"]] {
        let out = run("force=true", args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().trim(),
            "mod warn using --force Recommended protections disabled."
        );
        for flag in [
            "--silent",
            "--loglevel=error",
            "--no-force",
            "--force=false",
        ] {
            let out = run("force=true", &[args, &[flag]].concat());
            assert!(out.status.success(), "{out:?}");
            assert!(out.stderr.is_empty(), "{out:?}");
        }
    }
}

#[test]
fn pkg_resolves_cli_config_files_before_switching_prefix() {
    let root = tempfile::tempdir().unwrap();
    let child = root.path().join("child");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("package.json"), r#"{"name":"child"}"#).unwrap();
    fs::write(root.path().join("set"), "json=true").unwrap();
    fs::write(root.path().join("delete"), "json=false").unwrap();
    for args in [
        ["--userconfig", "set", "pkg", "--globalconfig", "delete"],
        ["pkg", "--globalconfig", "delete", "--userconfig", "set"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .args(args)
            .args(["get", "name", "--prefix", "child"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["name"], "child");
    }
}

#[test]
fn pkg_keeps_cache_and_registry_values_out_of_field_selection() {
    for args in [
        ["--cache", "fix", "pkg", "get", "name"],
        ["pkg", "--cache", "delete", "get", "name"],
        ["pkg", "get", "--registry", "http://127.0.0.1:9/", "name"],
    ] {
        let out = run("", &args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "foo");
    }
}

#[test]
fn path_reports_accept_display_options_without_adding_color_codes() {
    for command in ["prefix", "root"] {
        for args in [
            ["--color", "always", command],
            [command, "--no-color", "--include-workspace-root"],
            [command, "--color=true", "--no-include-workspace-root"],
        ] {
            let out = run("", &args);
            assert!(out.status.success(), "{out:?}");
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(!text.contains('\x1b'));
            let path = std::path::Path::new(text.trim_end());
            assert!(path.is_absolute());
            assert_eq!(path.ends_with("node_modules"), command == "root");
        }
    }
}

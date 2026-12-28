//! Source policies from npm/cli test/lib/commands/install.js.
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn install(root: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{out:?}");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn git_shorthand_requires_permission() {
    for args in [vec!["npm/npm"], vec!["--allow-git=none", "npm/npm"]] {
        let temp = tempfile::tempdir().unwrap();
        let message = install(temp.path(), &args, false);
        assert!(
            message.contains("mod error code EALLOWGIT\nmod error Fetching packages of type \"git\" have been disabled\n"),
            "{message}"
        );
        assert!(
            message.contains("mod error Refusing to fetch \"github:npm/npm\"\n"),
            "{message}"
        );
        assert!(!temp.path().join("node_modules").exists());
    }
}

#[test]
fn git_root_only_on_directory_dependency() {
    for optional in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"@npmcli/test-package","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::create_dir(root.join("abbrev")).unwrap();
        let kind = if optional {
            "optionalDependencies"
        } else {
            "dependencies"
        };
        fs::write(
            root.join("abbrev/package.json"),
            json!({"name":"abbrev","version":"1.0.0",(kind):{"npm":"npm/npm"}}).to_string(),
        )
        .unwrap();
        let message = install(root, &["--allow-git=root", "./abbrev"], optional);
        if optional {
            assert!(root.join("node_modules/abbrev/package.json").is_file());
            assert!(!root.join("node_modules/npm").exists());
        } else {
            assert!(
                message.contains(r#"Fetching non-root packages of type "git" have been disabled"#),
                "{message}"
            );
        }
    }
}

#[test]
fn remote_spec_is_not_a_registry_request() {
    for args in [vec![], vec!["--allow-remote=none"]] {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("package.json"),json!({"name":"@npmcli/test-package","version":"1.0.0","dependencies":{"abbrev":"https://registry.npmjs.org/abbrev/-/abbrev-2.0.0.tgz"}}).to_string()).unwrap();
        let message = install(temp.path(), &args, false);
        assert!(message.contains("mod error code EALLOWREMOTE\nmod error Fetching packages of type \"remote\" have been disabled\nmod error Refusing to fetch \"abbrev@https://registry.npmjs.org/abbrev/-/abbrev-2.0.0.tgz\"\n"), "{message}");
    }
}

#[test]
fn blocked_urls_do_not_disclose_private_paths_or_parameters() {
    for (policy, source, code) in [
        (
            "--allow-remote=none",
            "https://registry.npmjs.org/demo/-/demo-1.0.0.tgz?private_marker=1",
            "EALLOWREMOTE",
        ),
        (
            "--allow-remote=none",
            "https://registry.npmjs.org/private_marker/demo/-/demo-1.0.0.tgz",
            "EALLOWREMOTE",
        ),
        (
            "--allow-git=none",
            "git+https://127.0.0.1:1/private_marker.git",
            "EALLOWGIT",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args([
                "install",
                "--offline",
                "--json",
                "--ignore-scripts",
                "--no-audit",
                policy,
                source,
            ])
            .output()
            .unwrap();
        assert!(!out.status.success());
        let error = &serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["error"];
        assert_eq!(error["code"], code);
        assert_eq!(error["detail"], "");
        for bytes in [&out.stdout, &out.stderr] {
            assert!(!String::from_utf8_lossy(bytes).contains("private_marker"));
        }
        assert!(!tmp.path().join("node_modules").exists());
    }
}

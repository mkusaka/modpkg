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

// npm/cli 7acc3775 test/lib/commands/install.js "allow-git=none" and
// "allow-remote=none still blocks a user-supplied remote URL". Bind the
// option before the command, including values that look like commands.
#[test]
fn source_policies_precede_the_install_alias_and_any_dependency_reads() {
    for (flag, value, spec, code) in [
        ("--allow-git", "none", "npm/npm", "EALLOWGIT"),
        ("--allow-file", "none", "./missing.tgz", "EALLOWFILE"),
        ("--allow-directory", "none", "./vendor", "EALLOWDIRECTORY"),
        (
            "--allow-remote",
            "none",
            "https://registry.invalid/example.tgz",
            "EALLOWREMOTE",
        ),
        ("--allow-scripts", "run", "./missing.tgz", "EALLOWSCRIPTS"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package.json");
        let original = r#"{"name":"root"}"#;
        fs::write(&file, original).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args([flag, value, "i", spec])
            .args(["--offline", "--ignore-scripts", "--no-audit"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(code), "{flag}: {stderr}");
        assert_eq!(fs::read_to_string(file).unwrap(), original);
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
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

// npm/cli 7acc3775 pacote checks allow-file before opening a local
// archive, including root manifest requests passed via update-workspaces.
#[test]
fn declared_tarballs_are_blocked_before_filesystem_validation() {
    for spec in ["file:missing.tgz", "./missing.tar.gz"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"root","dependencies":{"vendor":spec}}).to_string();
        fs::write(root.join("package.json"), &pkg).unwrap();
        let message = install(root, &["--allow-file=none"], false);
        assert!(message.contains("EALLOWFILE"), "{message}");
        assert!(!message.contains("EINVALIDLOCATION"), "{message}");
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), pkg);
        assert!(!root.join("node_modules/vendor").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

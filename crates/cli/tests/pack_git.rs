//! npm/cli pack.js and libnpmpack pass _isRoot only for the Git manifest.
use std::{
    fs,
    process::{Command, Output},
};

#[test]
fn git_pack_checks_tarball_policy_and_respects_explicit_script_settings() {
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(repo.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", repo.path().join("empty"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "--quiet", "--template="]);
    fs::write(
        repo.path().join("package.json"),
        r#"{"name":"git-pack","version":"1.0.0","scripts":{"prepare":"exit 92"}}"#,
    )
    .unwrap();
    git(&["add", "--", "package.json"]);
    git(&["commit", "-qm", "fixture"]);
    let sha = git(&["rev-parse", "HEAD"]);
    let url = url::Url::from_file_path(repo.path()).unwrap();
    let spec = format!("git+{url}#{sha}");
    let run = |mut command: Command, policy: &str, ignore: bool| -> Output {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        fs::create_dir(root.join("home")).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join(".npmrc"), format!("ignore-scripts={}\n", !ignore)).unwrap();
        command.env_clear();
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
            .current_dir(root)
            .env("HOME", root.join("home"))
            .env("USERPROFILE", root.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("empty"))
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args([
                "pack",
                "--dry-run",
                "--offline",
                "--loglevel=error",
                "--cache",
            ])
            .arg(root.join("cache"))
            .arg(format!("--allow-git={policy}"))
            .arg(if ignore {
                "--ignore-scripts"
            } else {
                "--no-ignore-scripts"
            })
            .arg(&spec)
            .output()
            .unwrap();
        assert!(!root.join("git-pack-1.0.0.tgz").exists());
        output
    };
    let native = || Command::new(env!("CARGO_BIN_EXE_mod"));
    for policy in ["none", "root", "all"] {
        let check = |out: Output| {
            if policy == "all" {
                assert!(out.status.success(), "{out:?}");
                assert_eq!(
                    String::from_utf8(out.stdout).unwrap().trim(),
                    "git-pack-1.0.0.tgz"
                );
            } else {
                assert_eq!(out.status.code(), Some(1), "{out:?}");
                let err = String::from_utf8(out.stderr).unwrap();
                let scope = if policy == "root" { "non-root " } else { "" };
                let message =
                    format!("Fetching {scope}packages of type \"git\" have been disabled");
                assert!(err.contains("EALLOWGIT") && err.contains(&message), "{err}");
            }
        };
        check(run(native(), policy, true));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            check(run(npm, policy, true));
        }
    }
    // The native path must still reject unapproved preparation.
    let out = run(native(), "all", false);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ENOTSUP"),
        "{out:?}"
    );
}

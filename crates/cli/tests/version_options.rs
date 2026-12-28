//! Compare version option precedence on fresh, offline, non-Git projects.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn check(args: &[&str], config: &str, expected: Result<&str, &str>) {
    let run = |mut command: Command| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let manifest = root.join("package.json");
        let lock = root.join("package-lock.json");
        let pkg = json!({"name":"fixture","version":"1.2.3","private":true});
        let tree = json!({
            "name":"fixture","version":"1.2.3","lockfileVersion":3,
            "packages":{"":{"name":"fixture","version":"1.2.3"}}
        });
        let pkg = format!("{pkg:#}\n");
        let tree = format!("{tree:#}\n");
        fs::write(&manifest, &pkg).unwrap();
        fs::write(&lock, &tree).unwrap();
        fs::write(root.join(".npmrc"), config).unwrap();
        let result = command
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .env("npm_config_cache", root.join("cache"))
            .env("GIT_CEILING_DIRECTORIES", root)
            .args(["version", "--no-git-tag-version", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(i32::from(expected.is_err())),
            "{args:?}: {result:?}"
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        let after = fs::read(manifest).unwrap();
        let saved = fs::read(lock).unwrap();
        match expected {
            Ok(version) => {
                let pkg: Value = serde_json::from_slice(&after).unwrap();
                let tree: Value = serde_json::from_slice(&saved).unwrap();
                assert_eq!(pkg["version"], version);
                assert_eq!(tree["version"], version);
                assert_eq!(tree["packages"][""]["version"], version);
                assert_eq!(stdout.trim(), format!("v{version}"));
            }
            Err(message) => {
                assert!(stderr.contains(message), "{args:?}: {stderr}");
                assert_eq!(after, pkg.as_bytes());
                assert_eq!(saved, tree.as_bytes());
            }
        }
        assert!(!root.join(".git").exists());
        (stdout, after, saved)
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(oracle);
        assert_eq!(actual, run(npm), "{args:?}");
    }
}

#[test]
fn same_version_overrides_in_command_order() {
    check(&["1.2.3"], "allow-same-version=true\n", Ok("1.2.3"));
    check(
        &["--allow-same-version", "true", "1.2.3"],
        "allow-same-version=false\n",
        Ok("1.2.3"),
    );
    for flag in ["--no-allow-same-version", "--allow-same-version=false"] {
        check(
            &["1.2.3", "--allow-same-version", flag],
            "allow-same-version=true\n",
            Err("Version not changed"),
        );
    }
}

#[test]
fn release_flags_leave_the_version_operand_intact() {
    check(
        &[
            "--commit-hooks=false",
            "--sign-git-tag",
            "false",
            "--workspaces-update=true",
            "--save=false",
            "--preid",
            "rc",
            "preminor",
        ],
        "preid=beta\n",
        Ok("1.3.0-rc.0"),
    );
    check(&["--git-tag-version", "false", "patch"], "", Ok("1.2.4"));
    check(&["--", "major"], "", Ok("2.0.0"));
}

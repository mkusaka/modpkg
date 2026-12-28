//! npm/cli workspaces/config pack-destination precedence through libnpmpack.
use std::{fs, process::Command};

fn isolated(manager: &mut Command, root: &std::path::Path) {
    manager.current_dir(root).env_clear();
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
            manager.env(key, value);
        }
    }
}

fn compare(mut manager: Command, project: bool, env: bool, args: &[&str], wanted: &str) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let root = dir.path().join("project");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(home.join(".npmrc"), "pack-destination=user\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"pack-config","version":"1.0.0","files":["index.js"]}"#,
    )
    .unwrap();
    fs::write(root.join("index.js"), "module.exports = 42\n").unwrap();
    if project {
        fs::write(root.join(".npmrc"), "pack-destination=project\n").unwrap();
    }
    let locations = ["user", "project", "environment", "cli path", "."];
    for location in &locations[..4] {
        fs::create_dir(root.join(location)).unwrap();
    }
    isolated(&mut manager, &root);
    if env {
        manager.env("npm_config_pack_destination", "environment");
    }
    let result = manager
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("npm_config_userconfig", home.join(".npmrc"))
        .args(["pack", "--offline", "--ignore-scripts", "--loglevel=error"])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{wanted}: {result:?}");
    let filename = "pack-config-1.0.0.tgz";
    assert_eq!(String::from_utf8(result.stdout).unwrap().trim(), filename);
    for location in locations {
        let archive = root.join(location).join(filename);
        assert_eq!(
            archive.is_file(),
            location == wanted,
            "{location} vs {wanted}"
        );
    }
}

#[test]
fn pack_destination_respects_user_project_environment_and_cli_precedence() {
    for (project, env, args, wanted) in [
        (false, false, &[][..], "user"),
        (true, false, &[], "project"),
        (true, true, &[], "environment"),
        (true, true, &["--pack-destination", "cli path"], "cli path"),
        (true, true, &["--pack-destination=."], "."),
        (true, true, &["--dry-run"], ""),
    ] {
        compare(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            project,
            env,
            args,
            wanted,
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            compare(npm, project, env, args, wanted);
        }
    }
}

fn check_group(mut manager: Command, flag: &str, fail: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let home = root.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"group","version":"1.0.0","workspaces":["one","two"]}"#,
    )
    .unwrap();
    for name in ["one", "two"] {
        let package = root.join(name);
        fs::create_dir(&package).unwrap();
        let mut pkg = serde_json::json!({"name":name,"version":"1.0.0"});
        if fail && name == "two" {
            pkg["scripts"] = serde_json::json!({"prepack":"exit 23"});
        }
        fs::write(package.join("package.json"), pkg.to_string()).unwrap();
    }
    isolated(&mut manager, root);
    manager.env("HOME", &home).env("USERPROFILE", &home).args([
        "pack",
        "--dry-run",
        "--offline",
        "--workspace=one",
        "--no-foreground-scripts",
    ]);
    if !flag.is_empty() {
        manager.arg(flag);
    }
    let out = manager.args(["./one", "./two"]).output().unwrap();
    assert_eq!(out.status.success(), !fail, "{flag} {out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let warning = "Ignoring workspaces for specified package(s)";
    assert_eq!(
        stderr.contains(warning),
        flag != "--silent",
        "{flag} {stderr}"
    );
    let reported = usize::from(!fail && flag.is_empty());
    assert_eq!(
        stderr.matches("Tarball Details").count(),
        reported,
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("notice filename: ").count(),
        reported * 2,
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("Tarball Contents").count(),
        reported,
        "{stderr}"
    );
    let filenames = ["one-1.0.0.tgz", "two-1.0.0.tgz"];
    if fail {
        assert!(
            !filenames.iter().any(|file| stdout.contains(*file)),
            "{stdout}"
        );
    } else if flag == "--json" {
        let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["one"]["filename"], filenames[0]);
        assert_eq!(report["two"]["filename"], filenames[1]);
    } else {
        assert_eq!(stdout.lines().collect::<Vec<_>>(), filenames);
    }
}

#[test]
fn defer_group_notices_until_every_package_succeeds() {
    for flag in ["", "--json", "--silent"] {
        for fail in [false, true] {
            check_group(Command::new(env!("CARGO_BIN_EXE_mod")), flag, fail);
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(fs::canonicalize(oracle).unwrap());
                check_group(npm, flag, fail);
            }
        }
    }
}

#[test]
fn explicit_package_skips_workspace_discovery_but_not_conflict_checks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("one")).unwrap();
    fs::create_dir(root.join("home")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"monorepo","version":"1.0.0","workspaces":["one"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("one/package.json"),
        r#"{"name":"one","version":"1.0.0"}"#,
    )
    .unwrap();
    for (args, succeeds) in [
        (&["./one"][..], true),
        (&["."], false),
        (&["./one", "."], false),
        (&["--no-workspaces", "./one"], false),
    ] {
        let check = |mut manager: Command| {
            isolated(&mut manager, root);
            let out = manager
                .env("HOME", root.join("home"))
                .env("USERPROFILE", root.join("home"))
                .args([
                    "pack",
                    "--offline",
                    "--dry-run",
                    "--ignore-scripts",
                    "--workspace=missing",
                ])
                .args(args)
                .output()
                .unwrap();
            assert_eq!(out.status.success(), succeeds, "{args:?} {out:?}");
            if succeeds {
                assert_eq!(
                    String::from_utf8(out.stdout).unwrap().trim(),
                    "one-1.0.0.tgz"
                );
                assert!(
                    String::from_utf8_lossy(&out.stderr)
                        .contains("Ignoring workspaces for specified package(s)")
                );
            } else {
                assert!(!String::from_utf8_lossy(&out.stdout).contains(".tgz"));
            }
        };
        check(Command::new(env!("CARGO_BIN_EXE_mod")));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            check(npm);
        }
    }
}

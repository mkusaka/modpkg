//! The workspace-local npmrc is ignored by root-scoped ls and explain.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let member = root.path().join("packages/lib");
    let demo = root.path().join("node_modules/demo");
    let link = root.path().join("node_modules/lib");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::create_dir_all(&demo).unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(root.path().join(".npmrc"), "json=true\ncolor=false\n").unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","dependencies":{"demo":"1"}}"#,
    )
    .unwrap();
    fs::write(member.join(".npmrc"), "json=false\nloglevel=silent\n").unwrap();
    fs::write(
        demo.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../packages/lib", link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(member, link).unwrap();
    root
}

fn run(mut cmd: Command, root: &Path, args: &[&str], tool: &str, warn: bool) -> Value {
    let home = tempfile::tempdir().unwrap();
    let member = root.join("packages").join("lib");
    cmd.current_dir(member.join("src")).env_clear();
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
            cmd.env(key, value);
        }
    }
    let output = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .env("npm_config_offline", "true")
        .env("npm_config_update_notifier", "false")
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{tool} {args:?}: {output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    if warn {
        #[cfg(unix)]
        let member = member.canonicalize().unwrap();
        // npm appends a literal slash before .npmrc even on Windows.
        let expected = format!(
            "{tool} warn config ignoring workspace config at {}/.npmrc\n",
            member.display()
        );
        assert_eq!(stderr.replace("\\.npmrc", "/.npmrc"), expected, "{args:?}");
    } else {
        assert!(stderr.is_empty(), "{args:?}: {stderr}");
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn root_config_controls_member_warnings_and_json_for_inspections() {
    let root = fixture();
    for command in ["ls", "why", "query"] {
        for (flags, warn) in [
            (&[][..], true),
            (&["--silent"][..], false),
            (&["--loglevel=error"][..], false),
            (&["--silent", "--loglevel", "warn"][..], true),
        ] {
            let operand = if command == "query" { "#demo" } else { "demo" };
            let mut args = vec![command, operand];
            args.extend_from_slice(flags);
            let actual = run(
                Command::new(env!("CARGO_BIN_EXE_mod")),
                root.path(),
                &args,
                "mod",
                warn,
            );
            let demo = if command == "ls" {
                &actual["dependencies"]["lib"]["dependencies"]["demo"]
            } else {
                &actual[0]
            };
            assert_eq!(demo["version"], "1.0.0", "{actual}");
            if command == "why" {
                let source = &demo["dependents"][0]["from"];
                let edge = &source["linksIn"][0]["dependents"][0];
                #[cfg(unix)]
                let base = root.path().canonicalize().unwrap();
                #[cfg(not(unix))]
                let base = root.path().to_owned();
                let member = base.join("packages").join("lib");
                assert_eq!(edge["type"], "workspace", "{actual}");
                assert_eq!(
                    edge["spec"],
                    format!("file:{}", member.display()),
                    "{actual}"
                );
            }
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(std::path::absolute(oracle).unwrap());
                assert_eq!(
                    actual,
                    run(npm, root.path(), &args, "npm", warn),
                    "{args:?}"
                );
            }
        }
    }
}

#[test]
fn inspecting_a_sibling_only_warns_about_the_invoking_member() {
    let root = fixture();
    let other = root.path().join("packages/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(
        other.join("package.json"),
        r#"{"name":"other","version":"2.0.0"}"#,
    )
    .unwrap();
    let link = root.path().join("node_modules/other");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../packages/other", link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(other, link).unwrap();
    for args in [
        &["ls", "--workspace=other"][..],
        &["why", "other", "--workspace=other"][..],
        &["query", ":scope", "--workspace=other"][..],
        &["query", ":scope", "--workspace=lib", "--prefix", "../../.."][..],
    ] {
        let warn = !args.contains(&"--prefix");
        let actual = run(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            root.path(),
            args,
            "mod",
            warn,
        );
        let member = if args[0] == "ls" {
            &actual["dependencies"]["other"]
        } else {
            &actual[0]
        };
        assert_eq!(
            member["version"],
            if warn { "2.0.0" } else { "1.0.0" },
            "{actual}"
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            assert_eq!(actual, run(npm, root.path(), args, "npm", warn), "{args:?}");
        }
    }
}

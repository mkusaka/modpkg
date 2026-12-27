//! Old lockfile warnings observed with npm/cli's old-lock-with-link fixture.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn run(args: &[&str], ancient: bool) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let manifest = json!({"name":"old-lock-with-link","version":"1.0.0","dependencies":{"link-dep":"file:./link-dep"}});
    let mut lock = json!({"name":"old-lock-with-link","version":"1.0.0","lockfileVersion":1,"dependencies":{"link-dep":{"version":"file:link-dep"}}});
    if !ancient {
        lock["requires"] = json!(true);
    }
    fs::create_dir(dir.join("link-dep")).unwrap();
    fs::write(
        dir.join("link-dep/package.json"),
        r#"{"name":"link-dep","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    let path = dir.join("package-lock.json");
    fs::write(&path, lock.to_string()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_")
        {
            cmd.env_remove(name);
        }
    }
    let out = cmd
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .args(args)
        .args([
            "--ignore-scripts",
            "--offline",
            "--no-fund",
            "--no-audit",
            "--cache",
        ])
        .arg(dir.join("cache"))
        .output()
        .unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{args:?}: {stderr}");
    if args[0] == "ci" {
        assert_eq!(fs::read_to_string(path).unwrap(), lock.to_string());
        assert!(dir.join("node_modules/link-dep").is_symlink());
    } else if !args.contains(&"--lockfile-version=1") {
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["lockfileVersion"], 3);
        assert_eq!(
            saved["packages"]["node_modules/link-dep"],
            json!({"resolved":"link-dep","link":true})
        );
        assert_eq!(saved["packages"]["link-dep"], json!({"version":"1.0.0"}));
    }
    stderr
}

#[test]
fn old_link_uses_local_metadata_for_install_and_ci() {
    for args in [&["install", "--package-lock-only"][..], &["ci"]] {
        let stderr = run(args, false);
        let lines = stderr
            .lines()
            .filter_map(|line| line.strip_prefix("mod warn old lockfile"))
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "",
                " The package-lock.json file was created with an old version of npm,",
                " so supplemental metadata must be fetched from the registry.",
                "",
                " This is a one-time fix-up, please be patient...",
                ""
            ],
            "{stderr}"
        );
    }
}

#[test]
fn warning_depends_on_destination_and_log_level() {
    let v1 = ["install", "--package-lock-only", "--lockfile-version=1"];
    assert!(!run(&v1, false).contains("old lockfile"));
    assert!(run(&v1, true).contains("ancient lockfile"));
    for level in ["--silent", "--loglevel=error"] {
        assert!(!run(&["install", "--package-lock-only", level], false).contains("old lockfile"));
    }
}

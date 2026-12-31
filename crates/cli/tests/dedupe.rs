//! Formatting and lock-free previews for npm dedupe.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, command: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([command, "--package-lock-only", "--json", "--offline"])
        .output()
        .unwrap()
}

#[test]
fn preserve_lock_format_and_extra_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"fixture","dependencies":{"x":"1","a":"1"}});
    let lock = json!({"lockfileVersion":3,"extra":{"retain":true},"packages":{
 "":pkg,"node_modules/x":{"version":"1.0.0"},"node_modules/a":{"version":"1.0.0","dependencies":{"x":"1"}},"node_modules/a/node_modules/x":{"version":"1.1.0"}}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let file = root.join("package-lock.json");
    let source = format!(
        "\u{feff}{}\r\n",
        serde_json::to_string_pretty(&lock)
            .unwrap()
            .replace("  ", "\t")
            .replace('\n', "\r\n")
    );
    fs::write(&file, &source).unwrap();
    let result = run(root, "dedupe");
    assert!(result.status.success(), "{result:?}");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("\u{feff}{\r\n\t\"name\":"));
    assert!(text.ends_with("\r\n"));
    assert!(!text.replace("\r\n", "").contains('\n'));
    let data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(data["extra"], lock["extra"]);
    assert!(
        data["packages"]
            .get("node_modules/a/node_modules/x")
            .is_none()
    );
    assert!(run(root, "dedupe").status.success());
    assert_eq!(text, fs::read_to_string(&file).unwrap());
}

#[test]
fn missing_lock_preview_does_not_invent_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("package-lock.json");
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","version":"1.0.0"}"#,
    )
    .unwrap();
    for command in ["dedupe", "find-dupes"] {
        let result = run(root, command);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&result.stdout).unwrap()["removed"],
            0
        );
        assert!(!path.exists());
    }
    let nested = root.join("node_modules/a/node_modules/x");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(root.join("node_modules/x")).unwrap();
    for (loc, pkg) in [
        (
            "",
            json!({"name":"project","dependencies":{"a":"1","x":"1"}}),
        ),
        (
            "node_modules/a",
            json!({"name":"a","version":"1.0.0","dependencies":{"x":"1"}}),
        ),
        ("node_modules/x", json!({"name":"x","version":"1.0.0"})),
        (
            "node_modules/a/node_modules/x",
            json!({"name":"x","version":"1.0.0"}),
        ),
    ] {
        fs::write(root.join(loc).join("package.json"), pkg.to_string()).unwrap();
    }
    let preview = run(root, "find-dupes");
    assert!(preview.status.success(), "{preview:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&preview.stdout).unwrap()["removed"],
        1
    );
    let result = run(root, "dedupe");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("ENOLOCK"));
    assert!(nested.exists() && !path.exists());
    fs::write(&path, "bad data").unwrap();
    assert!(!run(root, "find-dupes").status.success());
    assert_eq!(fs::read_to_string(path).unwrap(), "bad data");
}

#[test]
fn preview_reports_paths_without_modifying_disk() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for (loc, pkg) in [
        (
            "",
            json!({"name":"project","dependencies":{"a":"1","x":"1"}}),
        ),
        (
            "node_modules/a",
            json!({"name":"a","version":"1.0.0","dependencies":{"x":"1"}}),
        ),
        ("node_modules/x", json!({"name":"x","version":"1.0.0"})),
        (
            "node_modules/a/node_modules/x",
            json!({"name":"x","version":"1.1.0"}),
        ),
    ] {
        fs::create_dir_all(root.join(loc)).unwrap();
        fs::write(root.join(loc).join("package.json"), pkg.to_string()).unwrap();
    }
    for flags in [
        vec!["find-dupes"],
        vec!["dedupe", "--dry-run"],
        vec!["dedupe", "--dry-run", "--long"],
    ] {
        let invoke = |extra: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(&flags)
                .arg("--offline")
                .args(extra)
                .output()
                .unwrap()
        };
        let out = invoke(&[]);
        assert!(out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .starts_with("remove x 1.1.0\n\nremoved 1 package in "),
            "{out:?}"
        );
        let out = invoke(&["--json"]);
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["remove"][0]["name"], "x");
        assert_eq!(report["remove"][0]["version"], "1.1.0");
        assert!(
            Path::new(report["remove"][0]["path"].as_str().unwrap())
                .ends_with("node_modules/a/node_modules/x")
        );
        assert_eq!(
            report["remove"].as_array().unwrap().len(),
            report["removed"].as_u64().unwrap() as usize
        );
        assert!(invoke(&["--silent"]).stdout.is_empty());
        assert!(
            root.join("node_modules/a/node_modules/x/package.json")
                .is_file()
        );
        assert!(!root.join("package-lock.json").exists());
    }
}

#[test]
fn global_scope_fails_before_loading_the_tree() {
    let root = tempfile::tempdir().unwrap();
    let lock = root.path().join("package-lock.json");
    fs::write(&lock, "not a lockfile").unwrap();
    for args in [
        ["--global", "true", "ddp"],
        ["find-dupes", "--location", "global"],
        ["-L", "global", "dedupe"],
        ["dedupe", "--no-global", "false"],
        ["find-dupes", "--local", "--global"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .env("PREFIX", root.path())
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("EDEDUPEGLOBAL"));
        assert_eq!(fs::read_to_string(&lock).unwrap(), "not a lockfile");
    }
}

// npm/cli test/lib/commands/dedupe.js: should throw in global mode.
#[test]
fn should_throw_in_global_mode() {
    let dir = tempfile::tempdir().unwrap();
    for (key, value) in [
        ("npm_config_global", "true"),
        ("npm_config_location", "global"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("PREFIX", dir.path())
            .env(key, value)
            .arg("dedupe")
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("EDEDUPEGLOBAL"));
    }
}

#[test]
fn local_cli_overrides_the_corresponding_inherited_global_setting() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    for (key, value, flag) in [
        ("npm_config_global", "true", "--local"),
        ("npm_config_location", "global", "--location=project"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("PREFIX", dir.path())
            .env(key, value)
            .args(["find-dupes", flag, "--offline", "--json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

#[test]
fn hoisted_dedupe_reconciles_omission_without_any_logical_moves() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("package.json"),
        r#"{"name":"tool","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","devDependencies":{"tool":"file:tool-1.0.0.tgz"}}"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args([
                "--offline",
                "--no-audit",
                "--no-fund",
                "--ignore-scripts",
                "--cache",
            ])
            .arg(root.join("cache"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        out.stdout
    };
    invoke(&["pack", "./source"]);
    invoke(&["install"]);
    let path = root.join("node_modules/tool/package.json");
    let file = root.join("package-lock.json");
    let public = fs::read(&file).unwrap();
    for (flags, present, added, removed) in [
        (vec!["--omit=dev", "--dry-run"], true, 0, 1),
        (vec!["--omit=dev"], false, 0, 1),
        (vec!["--omit=dev"], false, 0, 0),
        (vec!["--include=dev"], true, 1, 0),
        (vec![], true, 0, 0),
    ] {
        let mut args = vec!["dedupe", "--json"];
        args.extend(flags);
        let result: Value = serde_json::from_slice(&invoke(&args)).unwrap();
        assert_eq!(
            (result["added"].as_u64(), result["removed"].as_u64()),
            (Some(added), Some(removed)),
            "{args:?}: {result}"
        );
        assert_eq!(path.is_file(), present, "{args:?}");
        assert_eq!(fs::read(&file).unwrap(), public);
    }
}

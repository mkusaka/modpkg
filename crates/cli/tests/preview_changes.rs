//! Offline CLI projections of npm/cli workspaces/arborist/lib/diff.js.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn preview(root: &Path, command: &str) -> Value {
    preview_with(root, command, &[])
}

fn preview_with(root: &Path, command: &str, flags: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            command,
            "--dry-run",
            "--json",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
        ])
        .args(flags)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn compare(mut locked: Value, installed: Value, expected: usize) {
    locked["resolved"] = json!("https://registry.npmjs.org/tool/-/tool-1.0.0.tgz");
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"project","version":"1.0.0","dependencies":{"tool":"1.0.0"}});
    let lock = json!({"name":"project","version":"1.0.0","lockfileVersion":3,
        "requires":true,"packages":{"":project,"node_modules/tool":locked}});
    let dep = root.join("node_modules/tool");
    fs::create_dir_all(&dep).unwrap();
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(dep.join("package.json"), installed.to_string()).unwrap();
    fs::write(dep.join("cli.js"), "untouched").unwrap();
    for command in ["install", "ci"] {
        let report = preview(root, command);
        assert_eq!(report["added"], 0, "{command}: {report}");
        assert_eq!(report["removed"], 0, "{command}: {report}");
        assert_eq!(report["changed"], expected, "{command}: {report}");
        if expected != 0 {
            let change = &report["change"][0];
            for side in ["from", "to"] {
                assert_eq!(change[side]["name"], "tool");
                assert_eq!(change[side]["version"], "1.0.0");
            }
        }
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
        assert_eq!(
            fs::read_to_string(dep.join("package.json")).unwrap(),
            installed.to_string()
        );
        assert_eq!(fs::read_to_string(dep.join("cli.js")).unwrap(), "untouched");
        assert!(!root.join("node_modules/.bin").exists());
        assert!(!root.join("node_modules/.package-lock.json").exists());
    }
}

#[test]
fn missing_executable_is_a_change_even_at_the_same_version() {
    compare(
        json!({"version":"1.0.0","bin":{"tool":"cli.js"}}),
        json!({"name":"tool","version":"1.0.0","bin":{"tool":"cli.js"}}),
        1,
    );
}

#[test]
fn same_version_checks_the_installed_digest() {
    let pin = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let stale = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE=";
    for (digest, count) in [(pin, 0), (stale, 1)] {
        compare(
            json!({"version":"1.0.0","integrity":pin}),
            json!({"name":"tool","version":"1.0.0","_integrity":digest}),
            count,
        );
    }
}

#[test]
fn unchanged_workspace_link_is_not_a_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/tool");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"tool","version":"1.0.0"}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["install", "--offline", "--ignore-scripts", "--no-audit"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let link = root.join("node_modules/tool");
    let target = fs::read_link(&link).unwrap();
    for command in ["install", "ci"] {
        let report = preview(root, command);
        for field in ["added", "removed", "changed"] {
            assert_eq!(report[field], 0, "{command}: {report}");
        }
        assert_eq!(fs::read_link(&link).unwrap(), target);
    }
}

fn empty_summary() -> Value {
    json!({"add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":0,
        "remove":[],"removed":0})
}

// npm/cli lib/utils/reify-output.js reports the actual entry and the ideal
// entry separately, using the installed name and the absolute path for both.
#[test]
fn scoped_change_and_stray_file_match_the_complete_json_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"app","version":"1.0.0","dependencies":{"@scope/tool":"2.0.0"}});
    let lock = json!({"name":"app","version":"1.0.0","lockfileVersion":3,
    "requires":true,"packages":{"":project,"node_modules/@scope/tool":{
        "version":"2.0.0","resolved":"https://registry.npmjs.org/@scope/tool/-/tool-2.0.0.tgz"
    }}});
    let dep = root.join("node_modules/@scope/tool");
    let stray = root.join("node_modules/stray");
    fs::create_dir_all(&dep).unwrap();
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"@scope/tool","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(&stray, "untouched").unwrap();
    for command in ["install", "ci"] {
        let mut summary = preview_with(root, command, &["--long"]);
        // macOS can expose a temporary directory under /private/var.
        let normalize = |entry: &mut Value, expected: &Path| {
            let path = Path::new(entry["path"].as_str().unwrap());
            assert!(path.is_absolute());
            assert_eq!(
                path.canonicalize().unwrap(),
                expected.canonicalize().unwrap()
            );
            entry["path"] = json!(expected);
        };
        normalize(&mut summary["change"][0]["from"], &dep);
        normalize(&mut summary["change"][0]["to"], &dep);
        normalize(&mut summary["remove"][0], &stray);
        assert_eq!(
            summary,
            json!({"add":[],"added":0,"audited":0,"change":[{
                "from":{"name":"@scope/tool","version":"1.0.0","path":dep},
                "to":{"name":"@scope/tool","version":"2.0.0","path":dep}
            }],"changed":1,"funding":0,"remove":[{"name":"stray","path":stray}],"removed":1})
        );
        assert_eq!(
            preview_with(root, command, &["--package-lock-only=true"]),
            empty_summary()
        );
        assert_eq!(fs::read(&stray).unwrap(), b"untouched");
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
        assert!(!root.join("node_modules/.package-lock.json").exists());
    }
}

#[test]
fn linked_preview_excludes_orphans_handled_by_the_disk_sweep() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"app","version":"1.0.0"});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        json!({"name":"app","version":"1.0.0","lockfileVersion":3,
            "requires":true,"packages":{"":project}})
        .to_string(),
    )
    .unwrap();
    let orphan = root.join("node_modules/old");
    fs::create_dir_all(&orphan).unwrap();
    let manifest = orphan.join("package.json");
    fs::write(&manifest, r#"{"name":"old","version":"1.0.0"}"#).unwrap();
    for command in ["install", "ci"] {
        assert_eq!(
            preview_with(root, command, &["--install-strategy=linked"]),
            empty_summary()
        );
        assert!(manifest.is_file());
    }
}

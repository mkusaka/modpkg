//! Exercise the rendered dependency report through the actual command.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/extra");
    fs::create_dir_all(&dep).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","optionalDependencies":{"extra":"^1"}}"#,
    )
    .unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"extra","version":"1.1.0"}"#,
    )
    .unwrap();
    tmp
}

fn invoke(root: &Path, args: &[&str], code: i32) -> (String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_offline", "true")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    (text(out.stdout), text(out.stderr))
}

#[test]
fn explain_uses_dependency_renderer() {
    let dir = fixture();
    let root = dir.path();
    let (plain, errors) = invoke(root, &["explain", "extra", "--no-color"], 0);
    assert_eq!(
        plain,
        "extra@1.1.0 optional\nnode_modules/extra\n  optional extra@\"^1\" from the root project\n"
    );
    assert!(errors.is_empty());
    let (colored, _) = invoke(root, &["why", "--color=always", "extra"], 0);
    assert!(colored.contains("extra@1.1.0 \x1b[35moptional\x1b[39m"));
    assert!(colored.contains("\x1b[2mnode_modules/extra\x1b[22m"));
    let (reset, _) = invoke(
        root,
        &["explain", "extra", "--json", "--no-json", "--no-color"],
        0,
    );
    assert_eq!(reset, plain);
}

#[test]
fn explain_json_matches_exit_selection() {
    let dir = fixture();
    let root = dir.path();
    let (text, errors) = invoke(
        root,
        &["explain", "extra", "--json=true", "--color=always"],
        0,
    );
    assert!(errors.is_empty());
    let node = &serde_json::from_str::<Value>(&text).unwrap()[0];
    assert_eq!(node["optional"], true);
    assert_eq!(node["dependents"][0]["spec"], "^1");
    let (text, errors) = invoke(root, &["--json", "why", "absent"], 1);
    let summary = "No dependencies found matching absent";
    assert!(errors.contains(summary));
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"error":{"summary":summary,"detail":""}})
    );
    let (text, errors) = invoke(root, &["explain", "--", "--json"], 1);
    assert!(text.is_empty());
    assert!(errors.contains("No dependencies found matching --json"));
}

// npm/cli 7acc3775 test/lib/commands/explain.js "no match throws not
// found". nopt preserves a single dash among the package selectors.
#[test]
fn lone_dash_is_a_selector_before_and_after_the_separator() {
    let tmp = fixture();
    let root = tmp.path();
    for args in [
        &["explain", "--json", "-"][..],
        &["why", "--json", "--", "-"],
    ] {
        let (text, _) = invoke(root, args, 1);
        let report: Value = serde_json::from_str(&text).unwrap();
        let summary = "No dependencies found matching -";
        assert_eq!(report, json!({"error":{"summary":summary,"detail":""}}));
    }
    let (text, _) = invoke(root, &["explain", "--json", "-", "extra", "extra"], 0);
    let nodes: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["name"], "extra");
}

// npm/cli 7acc3775 lib/npm.js execCommandClass runs checkDevEngines
// before Arborist command execution, including read-only and preview paths.
#[test]
fn developer_engines_precede_dependency_inspection_and_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let extra = root.join("node_modules/extra");
    fs::create_dir_all(&extra).unwrap();
    let marker = extra.join("package.json");
    let dep = r#"{"name":"extra","version":"1.0.0"}"#;
    fs::write(&marker, dep).unwrap();
    for command in [
        "ls",
        "ll",
        "explain",
        "outdated",
        "dedupe",
        "find-dupes",
        "prune",
    ] {
        let mut args = vec![command, "--json", "--silent"];
        if command == "explain" {
            args.push("extra");
        }
        let (stdout, stderr) = invoke(root, &args, 1);
        let data: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(data["error"]["code"], "EBADDEVENGINES", "{command}");
        assert!(stderr.is_empty(), "{command} {stderr}");
        assert_eq!(fs::read_to_string(&marker).unwrap(), dep);
        assert!(!root.join("package-lock.json").exists());
    }
}

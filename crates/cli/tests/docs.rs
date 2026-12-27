//! npm/cli test/lib/commands/docs.js. Capture target URLs without launching a browser.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["docs", "--no-browser", "--json"])
        .args(args)
        .output()
        .unwrap()
}

fn urls(root: &Path, args: &[&str]) -> Vec<String> {
    let out = run(root, args);
    assert!(out.status.success(), "{out:?}");
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    let records = match result {
        Value::Array(rows) => rows,
        row => vec![row],
    };
    records
        .iter()
        .map(|r| r["url"].as_str().unwrap().to_owned())
        .collect()
}

fn write(root: &Path, name: &str, mut pkg: Value) {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    pkg["name"] = if name == "." { "thispkg" } else { name }.into();
    pkg["version"] = "1.2.3".into();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

#[test]
fn open_docs_urls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = "https://example.com";
    write(root, ".", json!({"homepage":home}));
    write(root, "nodocs", json!({}));
    let url = "https://bugzilla.localhost/docsurl";
    write(root, "docsurl", json!({"homepage":url}));
    let source = "https://github.com/foo/repourl";
    write(root, "repourl", json!({"repository":source}));
    let object = "https://github.com/foo/repoobj";
    write(root, "repoobj", json!({"repository":{"url":object}}));
    let invalid = json!({"repository":{"url":{"works":false}}});
    write(root, "repourlobj", invalid);
    for (key, expected) in [
        ("nodocs", "https://www.npmjs.com/package/nodocs"),
        ("docsurl", url),
        ("repourl", "https://github.com/foo/repourl#readme"),
        ("repoobj", "https://github.com/foo/repoobj#readme"),
        ("repourlobj", "https://www.npmjs.com/package/repourlobj"),
        (".", home),
    ] {
        assert_eq!(urls(root, &[&format!("./{key}")]), [expected]);
    }
}

#[test]
fn workspace_urls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let members = ["workspace-a", "workspace-b", "workspace-c"];
    write(root, ".", json!({"workspaces":members}));
    let a = "http://docs.workspace-a/";
    let b = "https://github.com/npm/workspace-b#readme";
    write(root, members[0], json!({"homepage":a}));
    let source = "https://github.com/npm/workspace-b";
    write(root, members[1], json!({"repository":source}));
    fs::write(root.join(members[2]), "{}").unwrap();
    assert_eq!(urls(root, &["--workspaces"]), [a, b]);
    assert_eq!(urls(root, &["-w", "workspace-a"]), [a]);
    let error = run(root, &["--workspace=workspace-x"]);
    assert!(!error.status.success());
    let text = String::from_utf8(error.stdout).unwrap();
    assert!(text.contains("No workspaces found"), "{text}");
    assert!(text.contains("workspace-x"), "{text}");
    assert!(!text.contains(a) && !text.contains(b));
}

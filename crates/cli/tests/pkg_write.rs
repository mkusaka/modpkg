//! Translated npm/cli test/lib/commands/pkg.js set and delete cases.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn invoke(cwd: &Path, args: &[&str], success: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .arg("pkg")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
    serde_json::from_slice(&fs::read(cwd.join("package.json")).unwrap()).unwrap()
}

#[test]
fn set_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"foo","version":"1.1.1","keywords":["foo"]}"#,
    )
    .unwrap();
    let first = invoke(
        cwd,
        &[
            "set",
            "description=Awesome stuff",
            "keywords[]=bar",
            "keywords[]=baz",
            "bin.foo=foo.js",
            "scripts.test=node test.js",
            "tap[test-env][0]=LC_ALL=sk",
        ],
        true,
    );
    assert_eq!(
        first,
        json!({"name":"foo","version":"1.1.1","keywords":["foo","bar","baz"],"description":"Awesome stuff","bin":{"foo":"foo.js"},"scripts":{"test":"node test.js"},"tap":{"test-env":["LC_ALL=sk"]}})
    );
    let updated = invoke(
        cwd,
        &[
            "set",
            "--json",
            "private=true",
            "tap.timeout=60",
            r#"foo={"bar":{"baz":"BAZ"}}"#,
            r#"workspaces=["packages/*"]"#,
        ],
        true,
    );
    assert_eq!(updated["private"], true);
    assert_eq!(updated["tap"]["timeout"], 60);
    assert_eq!(updated["foo"]["bar"]["baz"], "BAZ");
    assert_eq!(updated["workspaces"], json!(["packages/*"]));
    let deleted = invoke(
        cwd,
        &["delete", "description", "keywords[1]", "tap.timeout"],
        true,
    );
    assert!(deleted.get("description").is_none());
    assert_eq!(deleted["keywords"], json!(["foo", "baz"]));
    assert!(deleted["tap"].get("timeout").is_none());
}

#[test]
fn failed_edits_never_partially_write() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let original = r#"{"name":"foo","keywords":["test"]}"#;
    let path = cwd.join("package.json");
    fs::write(&path, original).unwrap();
    for args in [
        &["set"][..],
        &["set", "=missing"],
        &["set", "missing="],
        &["delete"],
        &["delete", ""],
        &["set", "ok=yes", "name.bad=value"],
        &["set", "--json", "private=invalid"],
        &["set", "__proto__.name=x"],
        &["set", "keywords.prop=x"],
    ] {
        invoke(cwd, args, false);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}

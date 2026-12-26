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

#[test]
fn queryable_deep_arrays_and_top_level_brackets() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(cwd.join("package.json"), "{}").unwrap();
    let pkg = invoke(
        cwd,
        &[
            "set",
            "[iLoveBrackets]=seriously?",
            "[0]=-.-",
            "foo[0].bar[1].baz.bario[0][0][0]=one",
            "foo[0].bar[1].baz.bario[0][1][0]=two",
            "a.b[e][f.g][2.0.0].author[foo][bar].lorem.ipsum[dolor][sit][amet].omg=hi",
            "obj.bar.baz[].lorem.array[]=item",
            "obj.bar.baz[].lorem.array[]=last",
        ],
        true,
    );
    assert_eq!(pkg["[iLoveBrackets]"], "seriously?");
    assert_eq!(pkg["[0]"], "-.-");
    assert_eq!(
        pkg["foo"],
        json!([{"bar":[null,{"baz":{"bario":[[["one"],["two"]]]}}]}])
    );
    assert_eq!(
        pkg.pointer("/a/b/e/f.g/2.0.0/author/foo/bar/lorem/ipsum/dolor/sit/amet/omg"),
        Some(&json!("hi"))
    );
    assert_eq!(
        pkg["obj"]["bar"]["baz"],
        json!([{"lorem":{"array":["item"]}},{"lorem":{"array":["last"]}}])
    );
    let pkg = invoke(cwd, &["delete", "obj.bar.baz[-1]"], true);
    assert_eq!(
        pkg["obj"]["bar"]["baz"],
        json!([{"lorem":{"array":["item"]}}])
    );
}

#[test]
fn config_and_cli_flags_are_applied_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(cwd.join("package.json"), r#"{"property":["existing"]}"#).unwrap();
    fs::write(cwd.join(".npmrc"), "json=true\n").unwrap();
    let pkg = invoke(cwd, &["-f", "set", "property.fresh=true"], true);
    assert_eq!(pkg["property"], json!({"0":"existing","fresh":true}));
    let pkg = invoke(
        cwd,
        &["--json", "set", "--json=false", "private=true"],
        true,
    );
    assert_eq!(pkg["private"], "true");
    let pkg = invoke(cwd, &["--no-json", "set", "--json", "private=true"], true);
    assert_eq!(pkg["private"], true);
    for key in [
        "foo[__proto__]",
        "foo.constructor.bar",
        "prototype",
        "a[18446744073709551615]",
    ] {
        assert_eq!(invoke(cwd, &["set", &format!("{key}=true")], false), pkg);
    }
    assert_eq!(invoke(cwd, &["delete", "foo[__proto__]"], false), pkg);
}

// Translated pkg get scenarios from npm/cli test/lib/commands/pkg.js.
use std::process::Command;
fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture"))
        .args(args)
        .output()
        .unwrap()
}
fn get(args: &[&str]) -> String {
    let out = run(&[&["pkg", "get"][..], args].concat());
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}
#[test]
fn no_args() {
    assert!(get(&[]).starts_with("name = 'foo'\nversion = '1.1.1'"))
}
#[test]
fn single_arg() {
    assert_eq!(get(&["version"]), "1.1.1")
}
#[test]
fn non_string() {
    assert_eq!(get(&["dependencies"]), "{ '@npmcli/test': '*' }")
}
#[test]
fn nested() {
    assert_eq!(get(&["contributors[0].name"]), "Alice");
    assert_eq!(get(&["scripts[test.unit]"]), "test");
    assert_eq!(
        get(&["contributors.name"]),
        "contributors[0].name = 'Alice'"
    );
}
#[test]
fn invalid() {
    assert!(!run(&["pkg", "get", "contributors[]"]).status.success());
    assert!(!run(&["pkg", "get", "--bogus"]).status.success());
}

#[test]
fn string_indexes_and_json_flags() {
    let fields = get(&["--json=true", "name[1]", "name.length", "missing"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&fields).unwrap(),
        serde_json::json!({"name[1]":"o","name.length":3})
    );
    let out = run(&["-g", "pk", "get", "name"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("EPKGGLOBAL"));
}

#[test]
fn workspace_array_edits_preserve_crlf_tabs_and_compact_json() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg("pkg")
            .args(args)
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let original = r#"{"name":"app","workspaces":["packages/*"]}"#;
    fs::write(root.join("package.json"), original).unwrap();
    for dir in ["packages/a", "packages/b"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    let a = root.join("packages/a/package.json");
    let b = root.join("packages/b/package.json");
    fs::write(&a, "{\r\n\t\"name\": \"@scope/a\"\r\n}\r\n").unwrap();
    fs::write(&b, r#"{"name":"b"}"#).unwrap();
    run(&[
        "set",
        "people[].name=Ada",
        "people[].name=Bob",
        "--workspaces",
    ]);
    let tabbed = fs::read_to_string(&a).unwrap();
    assert!(tabbed.contains("\r\n\t\"people\": [\r\n\t\t{\r\n\t\t\t\"name\": \"Ada\""));
    assert!(!tabbed.replace("\r\n", "").contains('\n'));
    run(&["delete", "people[0]", "-w", "packages/b"]);
    assert_eq!(fs::read_to_string(&a).unwrap(), tabbed);
    assert_eq!(
        fs::read_to_string(&b).unwrap(),
        r#"{"name":"b","people":[{"name":"Bob"}]}"#
    );
    let output = run(&[
        "get",
        "people.name",
        "people[01].name",
        "people[+1].name",
        "name[01]",
        "--workspaces",
        "--json",
    ]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&output).unwrap(),
        serde_json::json!({
            "@scope/a":{"people[0].name":"Ada","people[1].name":"Bob"},
            "b":{"people[0].name":"Bob"}
        })
    );
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        original
    );
    assert!(!root.join("package-lock.json").exists());

    run(&[
        "set",
        r#"notes="one\r\ntwo\tend""#,
        r#"title="Ada's""#,
        "--json",
    ]);
    assert_eq!(
        run(&["get", "notes", "title"]),
        "notes = 'one\\r\\ntwo\\tend'\ntitle = \"Ada's\"\n"
    );
}

#[test]
fn pkg_boolean_operands_and_numeric_array_keys() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("package.json");
    std::fs::write(&path, r#"{"name":"p","arr":["a","b","c"]}"#).unwrap();
    let run = |args: &[&str], ok: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), ok, "{args:?}: {output:?}");
        output
    };

    run(&["--json", "false", "pkg", "set", "raw=plain"], true);
    let numbers = ["pkg", "--json", "true", "set", "data=[1.0,1e3,-0,2.5]"];
    run(&numbers, true);
    run(&["pkg", "set", "arr[1.0]=decimal"], true);
    run(&["pkg", "delete", "arr[0x02]"], true);
    let expected = r#"{"name":"p","arr":["a","decimal"],"raw":"plain","data":[1,1000,0,2.5]}"#;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    let fields = ["pkg", "get", "--json", "true", "arr[1.0]", "arr[1]"];
    let get = run(&fields, true);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&get.stdout).unwrap(),
        serde_json::json!({"arr[1]":"decimal"})
    );
    let error = run(&["pkg", "--force", "false", "set", "name.key=k"], false);
    assert!(String::from_utf8_lossy(&error.stderr).contains("EOVERRIDEVALUE"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
}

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

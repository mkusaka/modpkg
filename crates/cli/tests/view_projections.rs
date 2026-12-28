//! npm/cli lib/commands/view.js packageOutput, using loopback metadata only.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

fn run(mut command: Command, args: &[&str]) -> String {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("app");
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/", listener.local_addr().unwrap());
    let document = json!({
        "_id":"demo",
        "name":"demo",
        "dist-tags":{"latest":"1.1.0"},
        "versions":{
            "1.0.0":{"name":"demo","version":"1.0.0","deprecated":"old"},
            "1.1.0":{
                "name":"demo","version":"1.1.0",
                "emptyArray":[], "padded":" text ", "blank":"  ",
                "people":[{"name":""},{"name":"Ada","email":""},{"name":"Ada","trustedPublisher":false},{"name":"Lee","url":"https://example.test"}],
                "config":{"z":2.0,"10":"ten","2":"two","x-y":"Ada's"},
                "deep":{"a":{"b":{"c":{"d":{"e":{"f":{"g":true}}}}}}}
            }
        }
    });
    let server = registry::serve(listener, vec![("200 OK", document)]);
    command.env_clear();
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
            command.env(key, value);
        }
    }
    let output = command
        .current_dir(root)
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_registry", origin)
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .env("npm_config_update_notifier", "false")
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_cache", home.path().join("_cache"))
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
    assert_eq!(server.join().unwrap()[0].0, "GET /demo");
    String::from_utf8(output.stdout).unwrap()
}

fn compare(args: &[&str]) -> String {
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")), args);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm, args), "{args:?}");
    }
    actual
}

#[test]
fn aliases_inspect_and_serialize_numeric_keys_in_property_order() {
    assert_eq!(
        compare(&["info", "demo", "config"]),
        "{ '2': 'two', '10': 'ten', z: 2, 'x-y': \"Ada's\" }\n"
    );
    let output = compare(&["show", "demo", "config", "--json"]);
    let data: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(data, json!([{"2":"two","10":"ten","z":2,"x-y":"Ada's"}]));
    let keys = data[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>();
    assert_eq!(keys, ["2", "10", "z", "x-y"]);
}

#[test]
fn view_fields_use_depth_five_for_inspection_only() {
    let output = compare(&["v", "demo", "deep"]);
    assert!(output.contains("f: [Object]"), "{output}");
    assert!(!output.contains("g: true"));
    let raw = compare(&["v", "demo", "deep", "--json"]);
    let data: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(data.pointer("/0/a/b/c/d/e/f/g"), Some(&Value::Bool(true)));
}

#[test]
fn later_versions_keep_field_labels_for_partial_matches() {
    assert_eq!(
        compare(&["view", "demo@^1.0.0", "version", "deprecated"]),
        "demo@1.0.0 version = '1.0.0'\ndemo@1.0.0 deprecated = 'old'\ndemo@1.1.0 version = '1.1.0'\n"
    );
}

#[test]
fn empty_arrays_and_whitespace_depend_on_the_output_format() {
    assert_eq!(compare(&["view", "demo", "emptyArray"]), "undefined\n");
    assert_eq!(compare(&["view", "demo", "emptyArray", "--json"]), "[]\n");
    assert_eq!(compare(&["view", "demo", "padded"]), "text\n");
    assert_eq!(compare(&["view", "demo", "blank"]), "");
    let output = compare(&["view", "demo", "padded", "--json"]);
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap(),
        json!([" text "])
    );
}

#[test]
fn only_nonempty_person_fields_are_collapsed() {
    let output = compare(&["view", "demo", "people", "--json"]);
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap(),
        json!([{"name":""},{"name":"Ada","email":""},{"name":"Ada","trustedPublisher":false},"Lee (https://example.test)"])
    );
}

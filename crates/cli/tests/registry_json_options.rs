//! Keep the project JSON setting, explicit overrides and error handler in sync.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

fn invoke(mut program: Command, args: &[&str], status: i32) -> String {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("app");
    fs::create_dir(&root).unwrap();
    fs::write(root.join(".npmrc"), "json=true\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let registry = if args.contains(&"demo") {
        let (path, data) = if args.contains(&"find") {
            ("GET /-/v1/search?", json!({"objects":[],"total":0}))
        } else {
            (
                "GET /demo",
                json!({"_id":"demo","name":"demo","dist-tags":{"latest":"1.0.0"},
                "versions":{"1.0.0":{"name":"demo","version":"1.0.0","--json":"literal"}}}),
            )
        };
        Some((path, registry::serve(listener, vec![("200 OK", data)])))
    } else {
        None
    };
    program.current_dir(root).env_clear();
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
            program.env(key, value);
        }
    }
    let output = program
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_registry", url)
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .env("npm_config_update_notifier", "false")
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(status), "{args:?} {output:?}");
    if let Some((path, server)) = registry {
        let requests = server.join().unwrap();
        assert!(requests[0].0.starts_with(path), "{:?}", requests[0].0);
    }
    if status != 0 {
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("search must be called with arguments"),
            "{output:?}"
        );
    }
    String::from_utf8(output.stdout).unwrap()
}

fn compare(args: &[&str], status: i32) -> String {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), args, status);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, args, status), "{args:?}");
    }
    actual
}

#[test]
fn info_respects_boolean_operands_and_the_literal_separator() {
    assert_eq!(compare(&["info", "demo", "name"], 0), "[\n  \"demo\"\n]\n");
    assert_eq!(
        compare(&["--json=false", "info", "demo", "name"], 0),
        "demo\n"
    );
    assert_eq!(
        compare(&["info", "--json", "false", "demo", "name"], 0),
        "demo\n"
    );
    assert_eq!(
        compare(&["info", "demo", "--no-json", "--", "--json"], 0),
        "literal\n"
    );
}

#[test]
fn search_inherits_json_for_results_and_errors() {
    let response = compare(&["find", "demo"], 0);
    assert_eq!(serde_json::from_str::<Value>(&response).unwrap(), json!([]));
    let output = compare(&["search"], 1);
    let error: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(
        error["error"]["summary"],
        "search must be called with arguments"
    );
    assert_eq!(compare(&["search", "--json=false"], 1), "");
}

#[test]
fn outdated_preserves_the_final_explicit_boolean() {
    assert_eq!(compare(&["outdated"], 0), "{}\n");
    assert_eq!(compare(&["outdated", "--json", "--no-json"], 0), "");
    assert_eq!(
        compare(&["outdated", "--no-json", "--json=true"], 0),
        "{}\n"
    );
}

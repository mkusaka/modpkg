//! Offline CLI comparisons for npm/cli ls, explain and query.
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn tree_inspection_boolean_operands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (location, package) in [
        (
            "",
            json!({"name":"project","version":"1.0.0","dependencies":{"a":"^1.0.0"}}),
        ),
        (
            "node_modules/a",
            json!({"name":"a","version":"1.0.0","dependencies":{"b":"1.0.0"}}),
        ),
        ("node_modules/b", json!({"name":"b","version":"1.0.0"})),
    ] {
        let dir = root.join(location);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), package.to_string()).unwrap();
    }

    let run = |args: &[&str], status: i32| {
        let invoke = |mut command: Command| {
            let result = command
                .current_dir(root)
                .args(args)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("npm_config_offline", "true")
                .env("npm_config_update_notifier", "false")
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(status), "{args:?}: {result:?}");
            serde_json::from_slice::<Value>(&result.stdout).unwrap()
        };
        let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            let expected = invoke(npm);
            if actual.is_array() {
                let locations = |rows: &Value| {
                    rows.as_array()
                        .unwrap()
                        .iter()
                        .map(|row| row["location"].clone())
                        .collect::<Vec<_>>()
                };
                assert_eq!(locations(&actual), locations(&expected), "{args:?}");
            } else {
                assert_eq!(actual, expected, "{args:?}");
            }
        }
        actual
    };

    let shallow = run(&["list", "--all", "false", "--json", "true"], 0);
    assert_eq!(shallow["dependencies"]["a"]["version"], "1.0.0");
    assert!(shallow["dependencies"]["a"].get("dependencies").is_none());
    let deep = run(&["--depth", "1", "ls", "--no-json", "--json=true"], 0);
    assert_eq!(
        deep["dependencies"]["a"]["dependencies"]["b"]["version"],
        "1.0.0"
    );
    let why = run(&["--json", "true", "why", "--color", "false", "--", "a"], 0);
    assert_eq!(why[0]["location"], "node_modules/a");
    let matches = run(&["--expect-result-count", "1", "query", "--", "#a"], 0);
    assert_eq!(matches[0]["location"], "node_modules/a");
    let mismatch = run(&["query", "#a", "--expect-results", "false"], 1);
    assert_eq!(mismatch, matches);
    let empty = run(&["query", "#missing", "--no-expect-results", "true"], 0);
    assert_eq!(empty, json!([]));
}

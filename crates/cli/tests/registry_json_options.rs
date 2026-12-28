//! Keep the project JSON setting, explicit overrides and error handler in sync.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

fn invoke(mut program: Command, args: &[&str], status: i32, cwd: &str) -> String {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("app");
    fs::create_dir(&root).unwrap();
    fs::write(root.join(".npmrc"), "json=true\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    if cwd.starts_with("members/") {
        fs::write(
            root.join("package.json"),
            r#"{"name":"app","version":"1.0.0","workspaces":["members/*"]}"#,
        )
        .unwrap();
        let member = root.join("members/lib");
        fs::create_dir_all(&member).unwrap();
        fs::write(member.join(".npmrc"), "json=false\n").unwrap();
        fs::write(
            member.join("package.json"),
            r#"{"name":"lib","version":"1.0.0"}"#,
        )
        .unwrap();
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let registry = if args.contains(&"demo") {
        let (path, data) = if args.contains(&"find") {
            ("GET /-/v1/search?", json!({"objects":[],"total":0}))
        } else if args.contains(&"s") {
            (
                "GET /-/v1/search?",
                json!({"objects":[
                {"package":{"name":"demo","version":"1.0.0","maintainers":[],"date":1704067200123_i64,"keywords":["time"]}},
                {"package":{"name":"day","version":"2.0.0","maintainers":[],"date":"2024-02-29","keywords":["date"]}}
            ],"total":2}),
            )
        } else if args.contains(&"se") {
            (
                "GET /-/v1/search?",
                json!({"objects":[{"package":{
                "name":"demo","version":"1.0.0","maintainers":[{"username":"user"}],
                "keywords":"one,\ttwo,,three  four"
            }}],"total":1}),
            )
        } else {
            (
                "GET /demo",
                json!({"_id":"demo","name":"demo","dist-tags":{"latest":"1.0.0"},
                "versions":{"1.0.0":{"name":"demo","version":"1.0.0","--json":"literal"}}}),
            )
        };
        let mut replies = Vec::new();
        if args.contains(&"--fetch-retries=1") {
            replies.push(("503 Service Unavailable", json!({"error":"busy"})));
        }
        replies.push(("200 OK", data));
        Some((path, registry::serve(listener, replies)))
    } else {
        None
    };
    let cwd = root.join(cwd);
    fs::create_dir_all(&cwd).unwrap();
    program.current_dir(cwd).env_clear();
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
        assert_eq!(
            requests.len(),
            if args.contains(&"--fetch-retries=1") {
                2
            } else {
                1
            }
        );
        for (request, _) in requests {
            assert!(request.starts_with(path), "{request:?}");
        }
    }
    if status != 0 {
        let diagnostic = if args.contains(&"--workspace=lib") && args.contains(&"global") {
            "Workspaces not supported for global packages"
        } else if args.contains(&".") {
            "Cannot use view command in global mode."
        } else if args.contains(&"--workspace=lib") {
            "ENOWORKSPACES"
        } else {
            "search must be called with arguments"
        };
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(diagnostic),
            "{output:?}"
        );
    }
    String::from_utf8(output.stdout).unwrap()
}

fn compare(args: &[&str], status: i32) -> String {
    compare_at(args, status, ".")
}

fn compare_at(args: &[&str], status: i32, cwd: &str) -> String {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), args, status, cwd);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, args, status, cwd), "{args:?}");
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

#[test]
fn find_discovers_ancestor_config_unless_a_prefix_is_explicit() {
    for cwd in ["src", "members/lib/src"] {
        let output = compare_at(&["find", "demo"], 0, cwd);
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), json!([]));
    }
    assert_eq!(
        compare_at(&["--prefix", ".", "find", "demo"], 0, "src"),
        "No matches found for \"demo\"\n"
    );
}

#[test]
fn search_json_keeps_raw_keywords_while_text_replaces_only_the_first_separator() {
    let response = compare(&["se", "demo"], 0);
    let data: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(data[0]["keywords"], "one,\ttwo,,three  four");
    assert_eq!(
        compare(&["se", "demo", "--json=false", "--parseable"], 0),
        "demo\tprehistoric\t1.0.0\tone,two,,three,,four\n"
    );
    assert!(compare(&["se", "demo", "--no-json"], 0).contains("Keywords: one two,,three  four\n"));
}

#[test]
fn search_projects_epoch_milliseconds_and_iso_days_before_display() {
    let response = compare(&["s", "demo"], 0);
    let data: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(data[0]["date"], "2024-01-01T00:00:00.123Z");
    assert_eq!(data[1]["date"], "2024-02-29T00:00:00.000Z");
    assert_eq!(
        compare(&["s", "demo", "--no-json", "--parseable"], 0),
        "demo\t2024-01-01\t1.0.0\ttime\nday\t2024-02-29\t2.0.0\tdate\n"
    );
}

#[test]
fn search_distinguishes_explicit_disabled_and_implicit_workspaces() {
    let error = compare(&["search", "--offline", "--workspace=lib", "term"], 1);
    assert_eq!(
        serde_json::from_str::<Value>(&error).unwrap()["error"]["code"],
        "ENOWORKSPACES"
    );
    let member = "members/lib/src";
    let disabled = compare_at(&["find", "demo", "--no-workspaces"], 0, member);
    assert_eq!(disabled, "No matches found for \"demo\"\n");
    let literal = compare_at(&["find", "demo", "--", "--workspace=lib"], 0, member);
    assert_eq!(serde_json::from_str::<Value>(&literal).unwrap(), json!([]));
}

#[test]
fn read_switches_override_offline_without_consuming_unrelated_fields() {
    let args = [
        "--color",
        "false",
        "info",
        "demo",
        "--offline",
        "--no-offline",
        "name",
    ];
    assert_eq!(compare(&args, 0), "[\n  \"demo\"\n]\n");
    let output = compare(
        &["find", "demo", "--offline=true", "--no-offline", "true"],
        0,
    );
    assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), json!([]));
    assert_eq!(
        compare(&["info", "demo", "--color", "--", "--json"], 0),
        "[\n  \"literal\"\n]\n"
    );
}

#[test]
fn leading_numeric_fetch_preferences_are_not_command_names() {
    let output = compare(
        &[
            "--fetch-retries",
            "0",
            "--fetch-timeout",
            "3000",
            "show",
            "demo",
            "name",
        ],
        0,
    );
    assert_eq!(output, "[\n  \"demo\"\n]\n");
    assert_eq!(compare(&["--fetch-retries", "0", "outdated"], 0), "{}\n");
}

#[test]
fn transport_settings_reach_the_registry_and_retry_one_transient_failure() {
    // The environment disables retries. The CLI must override it and retry
    // promptly enough for the second request to reach the loopback fixture.
    let output = compare(
        &[
            "--fetch-retry-factor",
            "3",
            "--fetch-retry-maxtimeout",
            "25",
            "--maxsockets",
            "7",
            "show",
            "demo",
            "--fetch-retries=1",
            "--fetch-retry-mintimeout=5",
            "name",
        ],
        0,
    );
    assert_eq!(output, "[\n  \"demo\"\n]\n");
}

#[test]
fn local_view_rejects_global_scope_before_fetching() {
    for args in [
        &["--location", "global", "view", ".", "--json", "--offline"][..],
        &[
            "info",
            "--location=global",
            "--no-global",
            ".",
            "--json",
            "--offline",
        ][..],
        &["show", "-g", ".", "--json", "--offline"][..],
        &["--global", "true", "view", ".", "--json", "--offline"][..],
    ] {
        let error = compare(args, 1);
        let data: Value = serde_json::from_str(&error).unwrap();
        assert_eq!(
            data["error"]["summary"],
            "Cannot use view command in global mode."
        );
    }
}

#[test]
fn local_overrides_restore_project_json_after_global_aliases() {
    let output = compare(&["--local", "info", "demo", "name"], 0);
    assert_eq!(output, "[\n  \"demo\"\n]\n");
    let output = compare(&["find", "-g", "--no-global", "demo"], 0);
    assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), json!([]));
}

#[test]
fn separate_global_location_is_resolved_before_workspace_dispatch() {
    for name in ["view", "ping", "search", "outdated"] {
        let output = compare(
            &[
                name,
                "--location",
                "global",
                "--workspace=lib",
                "--offline",
                "--json",
            ],
            1,
        );
        let error: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(
            error["error"]["summary"],
            "Workspaces not supported for global packages"
        );
    }
}

#[test]
fn replaced_location_cannot_trigger_a_stale_global_conflict() {
    let output = compare(
        &[
            "ping",
            "--location=global",
            "--location",
            "project",
            "--workspace=lib",
            "--offline",
            "--json",
        ],
        1,
    );
    let error: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(error["error"]["code"], "ENOWORKSPACES");
}

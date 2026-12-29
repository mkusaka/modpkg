//! Port of npm/run-script test/validate-options.js.
use modpkg_run_script::{RunOptions, validate_options};
use serde_json::json;

#[test]
fn invalid_options() {
    for (name, options, message) in [
        (
            "no options",
            json!(false),
            "invalid options object provided to runScript",
        ),
        (
            "not an object",
            json!("xyz"),
            "invalid options object provided to runScript",
        ),
        (
            "no event",
            json!({}),
            "valid event not provided to runScript",
        ),
        (
            "invalid event",
            json!({ "event": false }),
            "valid event not provided to runScript",
        ),
        (
            "no path",
            json!({ "event": "x" }),
            "valid path not provided to runScript",
        ),
        (
            "invalid path",
            json!({ "event": "x", "path": true }),
            "valid path not provided to runScript",
        ),
        (
            "invalid scriptShell",
            json!({ "event": "x", "path": "x", "scriptShell": 1 }),
            "invalid scriptShell option provided to runScript",
        ),
        (
            "invalid env",
            json!({ "event": "x", "path": "x", "env": null }),
            "invalid env option provided to runScript",
        ),
        (
            "invalid stdio",
            json!({ "event": "x", "path": "x", "stdio": null }),
            "invalid stdio option provided to runScript",
        ),
        (
            "invalid args",
            json!({ "event": "x", "path": "x", "args": null }),
            "invalid args option provided to runScript",
        ),
        (
            "invalid single arg",
            json!({ "event": "x", "path": "x", "args": [null] }),
            "invalid args option provided to runScript",
        ),
        (
            "invalid cmd",
            json!({ "event": "x", "path": "x", "args": ["x"], "cmd": 7 }),
            "invalid cmd option provided to runScript",
        ),
    ] {
        let error = RunOptions::try_from(&options).unwrap_err();
        assert_eq!(error.name(), "TypeError", "{name}");
        assert_eq!(error.to_string(), message, "{name}");
    }
}

#[test]
fn validated_native_fields() {
    let input = json!({
        "event":"test", "path":".", "cmd":"local",
        "args":["a","--option"], "scriptShell":"shell",
        "env":{"FIXTURE":"test"}, "stdio":["inherit","inherit","inherit"]
    });
    let options = RunOptions::try_from(&input).unwrap();
    assert_eq!(options.cmd.as_deref(), Some("local"));
    assert_eq!(options.event, "test");
    assert_eq!(options.path, std::path::Path::new("."));
    assert_eq!(options.script_shell.unwrap(), std::path::Path::new("shell"));
    assert_eq!(options.args, ["a", "--option"]);
    assert_eq!(options.env["FIXTURE"], "test");
    assert!(options.inherit);

    let mixed = json!({"event":"x","path":".","stdio":["pipe","inherit","pipe"]});
    validate_options(&mixed).unwrap();
    assert!(RunOptions::try_from(&mixed).is_err());
}

// npm/run-script v11.0.0 test/make-spawn-args.js, "provided binPaths"
// and "provided options.nodeGyp", through the JSON options boundary.
#[test]
fn provided_tool_paths_reach_the_child_environment() {
    use std::ffi::OsStr;

    let dir = tempfile::tempdir().unwrap();
    let input = json!({
        "event":"test",
        "path":dir.path(),
        "args":["test arg"],
        "binPaths":["/tmp/test-fixture/binpath", "other"],
        "nodeGyp":"/test/path.js",
        "env":{"npm_config_node_gyp":"from-env.js"}
    });
    let options = RunOptions::try_from(&input).unwrap();
    let command = modpkg_run_script::make_spawn_args(&options, &json!({}), "echo test").unwrap();
    let env = |name: &str| {
        command
            .get_envs()
            .find(|(key, _)| key.eq_ignore_ascii_case(OsStr::new(name)))
            .and_then(|(_, value)| value)
            .unwrap()
    };
    let sep = if cfg!(windows) { ";" } else { ":" };
    let prefix = format!("/tmp/test-fixture/binpath{sep}other{sep}");
    assert!(env("PATH").to_string_lossy().starts_with(&prefix));
    assert_eq!(env("npm_config_node_gyp"), OsStr::new("/test/path.js"));
}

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

// npm/run-script v11.0.0 test/validate-options.js "invalid stdio":
// accepted arrays are passed through make-spawn-args to child_process.spawn.
#[test]
fn omitted_and_null_descriptors_default_to_pipes() {
    for stdio in [
        json!([]),
        json!([null]),
        json!(["pipe", null]),
        json!([null, "pipe", null]),
    ] {
        let input = json!({"event":"test","path":".","stdio":stdio});
        assert!(!RunOptions::try_from(&input).unwrap().inherit);
    }
    for stdio in [json!(["inherit"]), json!(["pipe", null, null, "pipe"])] {
        let input = json!({"event":"test","path":".","stdio":stdio});
        assert!(RunOptions::try_from(&input).is_err());
    }
}

// npm/run-script v11.0.0 lib/make-spawn-args.js forwards arrays to
// child_process.spawn. Only uniform pipe or inherit can be represented.
#[test]
fn numeric_stdio_descriptors_preserve_the_standard_streams() {
    for (stdio, inherit) in [
        (json!([0, 1, 2]), true),
        (json!(["inherit", 1, "inherit"]), true),
        (json!([-1, -2, -1]), false),
        (json!([null, -1, "pipe"]), false),
    ] {
        let input = json!({"event":"test","path":".","stdio":stdio});
        assert_eq!(RunOptions::try_from(&input).unwrap().inherit, inherit);
    }
    for stdio in [json!([0, 2, 1]), json!([0, 1]), json!([0, -1, 2])] {
        let input = json!({"event":"test","path":".","stdio":stdio});
        assert!(RunOptions::try_from(&input).is_err());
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

// npm/run-script v11.0.0 test/make-spawn-args.js, "provided env" and "defaults".
// Node stringifies plain env values after packageEnvs and lifecycle overrides.
#[test]
fn provided_env_keeps_node_stringification_and_package_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let input = json!({
        "event":"test", "path":dir.path(), "nodeGyp":"gyp.js",
        "env":{
            "test_fixture":"a string", "EMPTY":null, "OFF":false, "ON":true,
            "INT":9_007_199_254_740_993_u64, "DEC":1e-7, "OBJECT":{"x":1},
            "ARRAY":["a",false,null,["b",2]], "LIST":[],
            "npm_package_config_enabled":true, "npm_lifecycle_script":"ignored"
        }
    });
    let opts = RunOptions::try_from(&input).unwrap();
    let pkg = json!({"config":{"enabled":false}});
    let command = modpkg_run_script::make_spawn_args(&opts, &pkg, "echo test").unwrap();
    for (key, expected) in [
        ("test_fixture", "a string"),
        ("EMPTY", "null"),
        ("OFF", "false"),
        ("ON", "true"),
        ("INT", "9007199254740992"),
        ("DEC", "1e-7"),
        ("OBJECT", "[object Object]"),
        ("ARRAY", "a,false,,b,2"),
        ("LIST", ""),
        ("npm_package_config_enabled", ""),
        ("npm_lifecycle_script", "echo test"),
    ] {
        let actual = command
            .get_envs()
            .find(|(name, _)| name.eq_ignore_ascii_case(std::ffi::OsStr::new(key)))
            .and_then(|(_, value)| value)
            .and_then(std::ffi::OsStr::to_str);
        assert_eq!(actual, Some(expected), "{key}");
    }
}

// npm/run-script v11.0.0 test/make-spawn-args.js "provided env" and "defaults".
#[test]
fn falsy_node_gyp_env_does_not_turn_into_a_tool_name() {
    let mut input = json!({"event":"install","path":".","env":{}});
    for value in [json!(false), json!(null), json!(0), json!("")] {
        input["env"]["npm_config_node_gyp"] = value;
        let opts = RunOptions::try_from(&input).unwrap();
        assert_eq!(opts.env["npm_config_node_gyp"], "");
    }
    for value in [json!(true), json!(1), json!([]), json!({})] {
        input["env"]["npm_config_node_gyp"] = value;
        assert!(RunOptions::try_from(&input).is_err());
    }
}

// npm/run-script v11.0.0 lib/run-script-pkg.js spreads env before set-path.js.
#[test]
fn provided_env_arrays_and_path_aliases_are_handled_before_spawn() {
    let mut input = json!({"event":"test","path":".","env":["a",false]});
    let opts = RunOptions::try_from(&input).unwrap();
    assert_eq!(opts.env["0"], "a");
    assert_eq!(opts.env["1"], "false");
    for value in [json!(false), json!(null), json!(0), json!("")] {
        input["env"] = json!({"Path":value});
        let opts = RunOptions::try_from(&input).unwrap();
        assert_eq!(opts.env["Path"], "");
    }
    for value in [json!(true), json!(1), json!([]), json!({})] {
        input["env"] = json!({"PATH":value});
        assert!(RunOptions::try_from(&input).is_err());
    }
    input["env"] = json!({"BAD":{"toString":"not callable"}});
    assert!(RunOptions::try_from(&input).is_err());
}

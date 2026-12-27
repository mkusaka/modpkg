//! Translated assertions from test/make-spawn-args.js and test/run-script-pkg.js.
use modpkg_run_script::{RunOptions, make_spawn_args, run_script, run_script_pkg, script_command};
use serde_json::json;
use std::{fs, io, path::Path};

#[test]
fn spawn_defaults_and_overrides() {
    let pkg = json!({
        "name":"@npmcli/run-script-test-package","version":"1.0.0-test",
        "config":{"test_string":"a value","test_array":["a string","another string"],"test_null":null,"test_false":false},
        "engines":{"node":">0.10","npm":">1.2.3"},"bin":"index.js",
        "scripts":{"test":"echo test","weird<x>\u{4}":"echo weird"}
    });
    let cwd = tempfile::tempdir().unwrap();
    let mut opts = RunOptions::new(cwd.path(), "test");
    opts.bin_paths.push(cwd.path().join("fixture"));
    opts.env.insert("test_fixture".into(), "a string".into());
    opts.env
        .insert("npm_config_node_gyp".into(), "override.js".into());
    opts.node_gyp = Some("test/path.js".into());
    let cmd = make_spawn_args(&opts, &pkg, "echo test").unwrap();
    assert_eq!(cmd.get_current_dir(), Some(cwd.path()));
    let env: std::collections::BTreeMap<_, _> = cmd
        .get_envs()
        .map(|(k, v)| (k.to_str().unwrap(), v.unwrap().to_str().unwrap()))
        .collect();
    for (key, expected) in [
        ("npm_package_name", "@npmcli/run-script-test-package"),
        ("npm_package_version", "1.0.0-test"),
        ("npm_package_config_test_null", ""),
        ("npm_package_config_test_false", ""),
        ("npm_package_config_test_string", "a value"),
        ("npm_package_config_test_array_0", "a string"),
        ("npm_package_config_test_array_1", "another string"),
        ("npm_package_bin", "index.js"),
        ("npm_package_engines_npm", ">1.2.3"),
        ("npm_package_engines_node", ">0.10"),
        ("npm_lifecycle_event", "test"),
        ("npm_lifecycle_script", "echo test"),
        ("test_fixture", "a string"),
        ("npm_config_node_gyp", "test/path.js"),
    ] {
        assert_eq!(env[key], expected, "{key}");
    }
    assert_eq!(
        Path::new(env["npm_package_json"]),
        cwd.path().join("package.json")
    );
    let mut paths = std::env::split_paths(env["PATH"]);
    assert_eq!(paths.next(), Some(opts.bin_paths[0].clone()));
    assert_eq!(paths.next(), Some(cwd.path().join("node_modules/.bin")));
    opts.event = "weird<x>\u{4}".into();
    assert_eq!(script_command(&opts, &pkg), Some("echo weird"));
}

#[test]
fn gyp_install_defaults() {
    let cwd = tempfile::tempdir().unwrap();
    let opts = RunOptions::new(cwd.path(), "install");
    assert_eq!(run_script_pkg(&opts, &json!({})).unwrap().code, 0);
    fs::write(cwd.path().join("binding.gyp"), "{}").unwrap();
    assert_eq!(script_command(&opts, &json!({})), Some("node-gyp rebuild"));
    assert_eq!(script_command(&opts, &json!({"gypfile":false})), None);
    assert_eq!(
        script_command(&opts, &json!({"scripts":{"preinstall":"foo"}})),
        None
    );
}

#[test]
fn run_and_forward_arguments() {
    let cwd = tempfile::tempdir().unwrap();
    fs::write(
        cwd.path().join("package.json"),
        r#"{"scripts":{"foo":"node test.js"}}"#,
    )
    .unwrap();
    fs::write(
        cwd.path().join("test.js"),
        "process.stdout.write(JSON.stringify(process.argv.slice(2))); process.exitCode = 5",
    )
    .unwrap();
    let mut opts = RunOptions::new(cwd.path(), "foo");
    opts.args = vec![
        "arg test".into(),
        "a'b".into(),
        "x & y".into(),
        String::new(),
    ];
    let result = run_script(&opts).unwrap();
    assert_eq!(
        result.code,
        5,
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Vec<String>>(&result.stdout).unwrap(),
        opts.args
    );
}

#[test]
fn invalid_options() {
    for opts in [
        RunOptions::new(Path::new("."), ""),
        RunOptions::new(Path::new(""), "test"),
    ] {
        assert_eq!(
            run_script(&opts).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

#[cfg(unix)]
#[test]
fn signal_exit_status() {
    let opts = RunOptions::new(Path::new("."), "test");
    let output = run_script_pkg(&opts, &json!({"scripts":{"test":"kill -TERM $$"}})).unwrap();
    assert_eq!(output.signal, Some(15));
    assert_eq!(output.code, 143);
}

// test/run-script.js uses spawk to check the command. Execute only the
// synthetic echo command here so we can also check its result.
#[test]
fn local_package_or_supplied_package() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = json!({"name":"@npmcli/run-script-test-package","scripts":{"test":"echo test"}});
    let opts = RunOptions::new(dir.path(), "test");
    let supplied = run_script_pkg(&opts, &pkg).unwrap();
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    for out in [supplied, run_script(&opts).unwrap()] {
        assert_eq!((out.code, out.signal), (0, None));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "test");
    }
}

#[test]
fn missing_scripts_exit_early() {
    let dir = tempfile::tempdir().unwrap();
    for (event, pkg) in [
        ("foo", json!({})),
        ("foo", json!({"scripts":{}})),
        ("install", json!({})),
        ("start", json!({})),
        (
            "start",
            json!({"_id":"@npmcli/run-script-test@1.2.3","scripts":{}}),
        ),
    ] {
        if pkg["_id"].is_string() {
            fs::write(dir.path().join("server.js"), "process.exit(7)").unwrap();
        }
        let mut opts = RunOptions::new(dir.path(), event);
        opts.script_shell = Some(dir.path().join("must-not-spawn"));
        let out = run_script_pkg(&opts, &pkg).unwrap();
        assert_eq!((out.code, out.signal), (0, None));
    }
}

#[test]
fn missing_script_with_custom_cmd() {
    let dir = tempfile::tempdir().unwrap();
    let mut opts = RunOptions::new(dir.path(), "foo");
    opts.cmd = Some("node testcmd.cjs".into());
    fs::write(
        dir.path().join("testcmd.cjs"),
        "console.log(process.env.npm_lifecycle_event,process.env.npm_lifecycle_script)",
    )
    .unwrap();
    let out = run_script_pkg(&opts, &json!({"scripts":{}})).unwrap();
    assert_eq!((out.code, out.signal), (0, None));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "foo node testcmd.cjs"
    );
}

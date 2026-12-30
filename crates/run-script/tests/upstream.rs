//! Translated assertions from test/make-spawn-args.js and test/run-script-pkg.js.
use modpkg_run_script::{RunOptions, make_spawn_args, run_script, run_script_pkg, script_command};
use serde_json::json;
use std::{fs, io, path::Path};

// npm/run-script v11.0.0 test/make-spawn-args.js "defaults" and
// lib/set-path.js resolve each .bin separately from the spawn cwd.
#[cfg(unix)]
#[test]
fn spawn_metadata_resolves_each_path_without_requiring_the_project_to_exist() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("missing/../pkg");
    let opts = RunOptions::new(&cwd, "test");
    let cmd = make_spawn_args(&opts, &json!({}), "echo test").unwrap();
    assert_eq!(cmd.get_current_dir(), Some(cwd.as_path()));
    let env: std::collections::BTreeMap<_, _> = cmd
        .get_envs()
        .map(|(key, value)| (key.to_str().unwrap(), value.unwrap()))
        .collect();
    let manifest = root.path().join("pkg/package.json");
    assert_eq!(env["npm_package_json"], manifest.as_os_str());
    let mut paths = std::env::split_paths(env["PATH"]);
    for part in ["pkg", "", "missing", ""] {
        let bin = root.path().join(part).join("node_modules/.bin");
        assert_eq!(paths.next(), Some(bin));
    }
}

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
    let skipped = run_script_pkg(&opts, &json!({"gypfile":false})).unwrap();
    assert_eq!((skipped.code, skipped.signal), (0, None));
    assert!(skipped.stdout.is_empty() && skipped.stderr.is_empty());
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

// npm/run-script v11.0.0 test/run-script.js "no package provided,
// local package read" and "package provided, skip look up".
#[test]
fn local_package_normalization_precedes_environment_generation() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = json!({
        "name":"demo", "version":"1.0.0", "bin":"./cli.js",
        "scripts":{"test":"node print.cjs"}
    });
    let mut opts = RunOptions::new(dir.path(), "test");
    opts.env.insert("npm_package_bin".into(), "raw".into());
    opts.env
        .insert("npm_package_bin_demo".into(), "named".into());
    fs::write(
        dir.path().join("print.cjs"),
        concat!(
            "const e = process.env; ",
            "console.log(JSON.stringify([e.npm_package_bin,e.npm_package_bin_demo]))",
        ),
    )
    .unwrap();
    let file = dir.path().join("package.json");
    let error = run_script(&opts).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    let supplied = run_script_pkg(&opts, &pkg).unwrap();
    fs::write(&file, format!("\u{feff}{pkg}")).unwrap();
    let local = run_script(&opts).unwrap();
    for (result, expected) in [
        (supplied, json!(["./cli.js", "named"])),
        (local, json!(["raw", "cli.js"])),
    ] {
        assert_eq!((result.code, result.signal), (0, None));
        let output: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(output, expected);
    }
    fs::write(file, "{").unwrap();
    let error = run_script(&opts).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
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

#[test]
fn default_spawn_environment() {
    let root = tempfile::tempdir().unwrap();
    let bin = if cfg!(windows) {
        root.path().to_path_buf()
    } else {
        root.path().join("bin")
    };
    let modules = if cfg!(windows) {
        root.path().to_path_buf()
    } else {
        root.path().join("lib")
    };
    let gyp = modules.join("node_modules/npm/node_modules/node-gyp/bin/node-gyp.js");
    fs::create_dir_all(&bin).unwrap();
    fs::write(
        bin.join(if cfg!(windows) { "node.exe" } else { "node" }),
        "",
    )
    .unwrap();
    fs::create_dir_all(gyp.parent().unwrap()).unwrap();
    fs::write(&gyp, "").unwrap();
    let pkg = json!({
        "name":"@npmcli/run-script-test-package","version":"1.0.0-test",
        "config":{"test_string":"a value","test_array":["a string","another string"],"test_null":null,"test_false":false},
        "engines":{"node":">0.10","npm":">1.2.3"},"bin":"index.js","scripts":{"test":"echo test"}
    });
    let mut opts = RunOptions::new(root.path(), "test");
    opts.env
        .insert("PATH".into(), bin.to_string_lossy().into_owned());
    let cmd = make_spawn_args(&opts, &pkg, script_command(&opts, &pkg).unwrap()).unwrap();
    assert!(!opts.inherit);
    assert_eq!(cmd.get_current_dir(), Some(root.path()));
    let env: std::collections::BTreeMap<_, _> = cmd
        .get_envs()
        .map(|(k, v)| (k.to_str().unwrap(), v.unwrap().to_str().unwrap()))
        .collect();
    assert_eq!(
        Path::new(env["npm_package_json"]),
        root.path().join("package.json")
    );
    if std::env::var_os("npm_config_node_gyp").is_none() {
        assert_eq!(Path::new(env["npm_config_node_gyp"]), gyp);
    }
    for (key, value) in [
        ("npm_package_name", "@npmcli/run-script-test-package"),
        ("npm_package_version", "1.0.0-test"),
        ("npm_package_config_test_string", "a value"),
        ("npm_package_config_test_null", ""),
        ("npm_package_config_test_false", ""),
        ("npm_package_config_test_array_0", "a string"),
        ("npm_package_config_test_array_1", "another string"),
        ("npm_package_bin", "index.js"),
        ("npm_package_engines_node", ">0.10"),
        ("npm_package_engines_npm", ">1.2.3"),
        ("npm_lifecycle_event", "test"),
        ("npm_lifecycle_script", "echo test"),
    ] {
        assert_eq!(env[key], value, "{key}");
    }
}

#[test]
fn provided_env_and_unusual_event() {
    let dir = tempfile::tempdir().unwrap();
    let event = "weird<x>\u{4}";
    let pkg = json!({"scripts":{(event):"echo weird","test":"echo test"}});
    for (key, script) in [("test", "echo test"), (event, "echo weird")] {
        let mut opts = RunOptions::new(dir.path(), key);
        opts.env
            .insert("npm_config_node_gyp".into(), "/test/path.js".into());
        opts.env.insert("test_fixture".into(), "a string".into());
        let cmd = make_spawn_args(&opts, &pkg, script_command(&opts, &pkg).unwrap()).unwrap();
        let env: std::collections::BTreeMap<_, _> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_str().unwrap(), v.unwrap().to_str().unwrap()))
            .collect();
        assert_eq!(env["npm_config_node_gyp"], "/test/path.js");
        assert_eq!(env["test_fixture"], "a string");
        assert_eq!(env["npm_lifecycle_script"], script);
        assert_eq!(env["npm_lifecycle_event"], key);
    }
}

#[test]
fn inherited_notices() {
    use modpkg_run_script::script_banner;
    let dir = tempfile::tempdir().unwrap();
    let mut opts = RunOptions::new(dir.path(), "foo");
    opts.inherit = true;
    opts.cmd = Some("bar\nbaz\n".into());
    let pkg = json!({"_id":"foo@1.2.3","scripts":{}});
    assert_eq!(
        script_banner(&opts, &pkg).unwrap(),
        ["foo@1.2.3 foo", "bar\nbaz"]
    );
    opts.cmd = Some("bar".into());
    opts.args = vec!["baz".into(), "buzz".into()];
    assert_eq!(
        script_banner(&opts, &json!({"scripts":{}})).unwrap(),
        ["foo", "bar baz buzz"]
    );
    opts.args = vec!["baz\u{feff}".into()];
    opts.cmd = Some("\u{feff}bar\u{feff}".into());
    assert_eq!(
        script_banner(&opts, &json!({"name":"unversioned"})).unwrap(),
        ["foo", "bar baz"]
    );
}

#[test]
fn piped_script() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = json!({"_id":"foo@1.2.3","scripts":{"foo":"echo bar","test":"echo test"}});
    for (event, args, expected) in [
        ("foo", vec![], "bar"),
        ("foo", vec!["a", "b", "c"], "bar a b c"),
        ("test", vec!["argtest"], "test argtest"),
    ] {
        let mut opts = RunOptions::new(dir.path(), event);
        opts.args = args.into_iter().map(String::from).collect();
        assert!(modpkg_run_script::script_banner(&opts, &pkg).is_none());
        let output = run_script_pkg(&opts, &pkg).unwrap();
        assert_eq!((output.code, output.signal), (0, None));
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        #[cfg(windows)]
        let text = text.replace('"', "");
        assert_eq!(text.trim(), expected);
    }
}

#[test]
fn piped_stdin_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("read.cjs"),
        "process.stdin.on('end',()=>console.log('end')).resume()",
    )
    .unwrap();
    let opts = RunOptions::new(dir.path(), "cat");
    let result = run_script_pkg(&opts, &json!({"scripts":{"cat":"node read.cjs"}})).unwrap();
    assert_eq!((result.code, result.signal), (0, None));
    assert_eq!(String::from_utf8(result.stdout).unwrap().trim(), "end");
}

#[test]
fn implicit_gyp_script() {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(root.path().join("binding.gyp"), "{}").unwrap();
    #[cfg(windows)]
    fs::write(
        bin.join("node-gyp.cmd"),
        "@echo off\r\necho synthetic %1\r\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let stub = bin.join("node-gyp");
        fs::write(&stub, "#!/bin/sh\necho synthetic \"$1\"\n").unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let opts = RunOptions::new(root.path(), "install");
    let pkg = json!({"_id":"foo@1.2.3","scripts":{}});
    assert!(modpkg_run_script::script_banner(&opts, &pkg).is_none());
    let output = run_script_pkg(&opts, &pkg).unwrap();
    assert_eq!((output.code, output.signal), (0, None));
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "synthetic rebuild"
    );
}

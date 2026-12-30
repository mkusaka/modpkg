use super::{RunOptions, ScriptResult, make_spawn_args::prepare};
use serde_json::Value;
use std::{fs, io};

// Only expose a configured tool which resolves to a real file. The shim's
// package-relative fallback stays inside this private, disposable directory.
fn node_gyp_shims(opts: &RunOptions) -> io::Result<Option<tempfile::TempDir>> {
    // A discovered npm_config_node_gyp is spawn metadata only. Inserting
    // a shim for it would shadow a caller's node-gyp earlier on PATH.
    let Some(tool) = opts.explicit_node_gyp() else {
        return Ok(None);
    };
    if !opts.path.join(tool).is_file() {
        return Ok(None);
    }
    let root = tempfile::tempdir()?;
    let bin = root.path().join("bin/node-gyp-bin");
    fs::create_dir_all(&bin)?;
    fs::write(
        bin.join("node-gyp"),
        include_bytes!("../../../npm/cli/bin/node-gyp-bin/node-gyp"),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(bin.join("node-gyp"), fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    fs::write(
        bin.join("node-gyp.cmd"),
        include_bytes!("../../../npm/cli/bin/node-gyp-bin/node-gyp.cmd"),
    )?;
    Ok(Some(root))
}

pub fn script_command<'a>(opts: &'a RunOptions, pkg: &'a Value) -> Option<&'a str> {
    opts.cmd
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| package_script(&opts.path, &opts.event, pkg))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Resolve a manifest event without constructing a child environment.
/// The implicit install command follows the same rules as execution.
pub fn package_script<'a>(path: &std::path::Path, event: &str, pkg: &'a Value) -> Option<&'a str> {
    let scripts = &pkg["scripts"];
    if let Some(cmd) = scripts[event].as_str().filter(|s| !s.is_empty()) {
        return Some(cmd);
    }
    // npm checks the raw fields before defaulting to node-gyp.
    let absent = |name: &str| !truthy(&scripts[name]);
    if event == "install"
        && absent("install")
        && absent("preinstall")
        && pkg["gypfile"] != false
        && path.join("binding.gyp").is_file()
    {
        return Some("node-gyp rebuild");
    }
    None
}

pub fn run_script_pkg(opts: &RunOptions, pkg: &Value) -> io::Result<ScriptResult> {
    opts.validate()?;
    let Some(cmd) = script_command(opts, pkg) else {
        return Ok(ScriptResult::default());
    };
    let shims = node_gyp_shims(opts)?;
    let bin = shims
        .as_ref()
        .map(|dir| dir.path().join("bin/node-gyp-bin"));
    let mut command = prepare(opts, pkg, cmd, bin.as_deref())?;
    let (status, stdout, stderr) = if opts.inherit {
        #[cfg(unix)]
        let status = super::signal_manager::status(&mut command)?;
        #[cfg(not(unix))]
        let status = command.status()?;
        (status, Vec::new(), Vec::new())
    } else {
        let output = command.output()?;
        (output.status, output.stdout, output.stderr)
    };
    #[cfg(unix)]
    let signal = {
        use std::os::unix::process::ExitStatusExt;
        status.signal()
    };
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    #[cfg(unix)]
    let code = status
        .code()
        .unwrap_or_else(|| 128 + signal.unwrap_or_default());
    #[cfg(not(unix))]
    let code = status.code().unwrap_or(1);
    Ok(ScriptResult {
        code,
        stdout,
        stderr,
        signal,
    })
}

/// npm's two notice lines for inherited stdio, without terminal decoration.
pub fn script_banner(opts: &RunOptions, pkg: &Value) -> Option<[String; 2]> {
    if !opts.inherit {
        return None;
    }
    let cmd = script_command(opts, pkg)?;
    Some(command_banner(pkg, &opts.event, cmd, &opts.args))
}

/// Render a lifecycle notice without creating a child process. The CLI also
/// uses this for built-in actions that never pass a command to a shell.
pub fn command_banner(pkg: &Value, event: &str, cmd: &str, args: &[String]) -> [String; 2] {
    // A name alone is not a package ID. npm logs only the event when
    // normalization could not produce a name@version identifier.
    let title = if truthy(&pkg["_id"])
        && let Ok(id) = super::validate_options::js_text(&pkg["_id"])
    {
        format!("{id} {event}")
    } else {
        event.to_owned()
    };
    // String.trim includes a byte-order mark and excludes NEXT LINE.
    let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
    let cmd = cmd.trim_matches(space);
    let extra: usize = args.iter().map(|arg| arg.len() + 1).sum();
    let mut line = String::with_capacity(cmd.len() + extra);
    line.push_str(cmd);
    for arg in args {
        line.push(' ');
        line.push_str(arg);
    }
    // The final trim also applies to arguments when the command is blank.
    if cmd.is_empty() {
        let skip = line.len() - line.trim_start_matches(space).len();
        line.drain(..skip);
    }
    line.truncate(line.trim_end_matches(space).len());
    [title, line]
}

// npm/cli 7acc3775 @npmcli/run-script/lib/run-script-pkg.js uses
// cmd.trim() and args.join(' ') before trimming the complete notice.
#[test]
fn lifecycle_notices_trim_the_edges_but_keep_empty_arguments() {
    let args = ["", "  arg", "", "more\u{85}\u{feff}"].map(String::from);
    for (cmd, expected) in [
        ("\u{feff} run  ", "run    arg  more\u{85}"),
        (" \t", "arg  more\u{85}"),
    ] {
        let lines = command_banner(&Value::Null, "test", cmd, &args);
        assert_eq!(lines, ["test", expected]);
    }
}

/// Execute a top-level command whose process should exit like its foreground
/// child on SIGINT or SIGTERM. Install transactions must use run_script_pkg
/// instead so the caller can roll back and report a failed script.
pub fn run_foreground_pkg(opts: &RunOptions, pkg: &Value) -> io::Result<ScriptResult> {
    let result = run_script_pkg(opts, pkg)?;
    #[cfg(unix)]
    if opts.inherit
        && let Some(signal) = result.signal
    {
        super::signal_manager::propagate(signal)?;
    }
    Ok(result)
}

// npm/run-script v11.0.0 test/make-spawn-args.js,
// "provided env" and "provided options.nodeGyp".
#[test]
fn empty_node_gyp_override_keeps_the_environment_tool() {
    use std::ffi::OsStr;

    let dir = tempfile::tempdir().unwrap();
    let mut opts = RunOptions::new(dir.path(), "test");
    opts.env
        .insert("npm_config_node_gyp".into(), "from-env.js".into());
    fs::write(dir.path().join("from-env.js"), "").unwrap();
    for (provided, expected) in [("", "from-env.js"), ("explicit.js", "explicit.js")] {
        opts.node_gyp = Some(provided.into());
        let shims = node_gyp_shims(&opts).unwrap();
        assert_eq!(shims.is_some(), provided.is_empty());
        let command = prepare(&opts, &Value::Null, "echo test", None).unwrap();
        let actual = command
            .get_envs()
            .find(|(key, _)| *key == OsStr::new("npm_config_node_gyp"))
            .and_then(|(_, value)| value);
        assert_eq!(actual, Some(OsStr::new(expected)));
    }
}

// npm/run-script v11.0.0 test/make-spawn-args.js, "defaults" and "provided env".
// The bundled default supplies spawn metadata without shadowing PATH.
#[test]
fn empty_node_gyp_env_keeps_path_precedence_over_the_bundled_tool() {
    use std::ffi::OsStr;

    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let node = if cfg!(windows) { "node.exe" } else { "node" };
    fs::write(bin.join(node), "").unwrap();
    let modules = if cfg!(windows) {
        bin.join("node_modules")
    } else {
        dir.path().join("lib/node_modules")
    };
    let tool = modules.join("npm/node_modules/node-gyp/bin/node-gyp.js");
    fs::create_dir_all(tool.parent().unwrap()).unwrap();
    fs::write(&tool, "").unwrap();

    let mut opts = RunOptions::new(dir.path(), "test");
    opts.env.insert("PATH".into(), bin.display().to_string());
    opts.env.insert("npm_config_node_gyp".into(), String::new());
    assert!(node_gyp_shims(&opts).unwrap().is_none());
    let command = prepare(&opts, &Value::Null, "echo test", None).unwrap();
    let actual = command
        .get_envs()
        .find(|(key, _)| *key == OsStr::new("npm_config_node_gyp"))
        .and_then(|(_, value)| value);
    assert_eq!(actual.map(std::path::Path::new), Some(tool.as_path()));
}

#[test]
fn package_event_lookup_preserves_native_defaults_and_execution_overrides() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut opts = RunOptions::new(path, "install");
    assert_eq!(package_script(path, "install", &json!({})), None);
    fs::write(path.join("binding.gyp"), "{}").unwrap();
    for (pkg, expected) in [
        (json!({}), Some("node-gyp rebuild")),
        (json!({"scripts":{"install":""}}), Some("node-gyp rebuild")),
        // npm/run-script v11.0.0 test/run-script-pkg.js: no install or
        // preinstall script, node-gyp files present, stdio pipe.
        (
            json!({"scripts":{"preinstall":0}}),
            Some("node-gyp rebuild"),
        ),
        (json!({"scripts":{"preinstall":[]}}), None),
        (json!({"scripts":{"preinstall":{}}}), None),
        (json!({"scripts":{"preinstall":true}}), None),
        (json!({"scripts":{"preinstall":1}}), None),
        (json!({"scripts":{"install":[]}}), None),
        (json!({"scripts":{"preinstall":"prepare"}}), None),
        (json!({"gypfile":false}), None),
        (json!({"scripts":{"install":"custom"}}), Some("custom")),
    ] {
        assert_eq!(package_script(path, "install", &pkg), expected);
        assert_eq!(script_command(&opts, &pkg), expected);
        assert_eq!(package_script(path, "postinstall", &pkg), None);
    }
    opts.cmd = Some("override".into());
    let pkg = json!({"scripts":{"install":"custom"}});
    assert_eq!(script_command(&opts, &pkg), Some("override"));
    assert_eq!(package_script(path, "install", &pkg), Some("custom"));
}

// npm/run-script v11.0.0 test/run-script-pkg.js, "stdio inherit no args and a pkgid",
// "stdio inherit args and no pkgid" and "pkg has foo script, with stdio pipe".
#[test]
fn notice_lines_follow_manifest_id_truthiness_before_interpolation() {
    use serde_json::json;

    let mut opts = RunOptions::new(std::path::Path::new("."), "foo");
    opts.cmd = Some("bar\nbaz\n".into());
    opts.inherit = true;
    let pkg = json!({"_id": "foo@1.2.3"});
    assert_eq!(
        script_banner(&opts, &pkg).unwrap(),
        ["foo@1.2.3 foo", "bar\nbaz"]
    );
    opts.cmd = Some("bar".into());
    opts.args = vec!["baz".into(), "buzz".into()];
    for (pkg, title) in [
        (json!({}), "foo"),
        (json!({"_id": false}), "foo"),
        (json!({"_id": 0}), "foo"),
        (json!({"_id": ""}), "foo"),
        (json!({"_id": 42}), "42 foo"),
        (json!({"_id": true}), "true foo"),
        (json!({"_id": []}), " foo"),
        (json!({"_id": ["a", null, 2]}), "a,,2 foo"),
        (json!({"_id": {}}), "[object Object] foo"),
    ] {
        assert_eq!(script_banner(&opts, &pkg).unwrap(), [title, "bar baz buzz"]);
    }
    opts.inherit = false;
    opts.cmd = None;
    let pkg = json!({"scripts": {"foo": "bar"}});
    assert_eq!(script_banner(&opts, &pkg), None);
}

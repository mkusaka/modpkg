use super::{RunOptions, ScriptResult, make_spawn_args::prepare};
use serde_json::Value;
use std::{fs, io, path::PathBuf};

// Only expose a configured tool which resolves to a real file. The shim's
// package-relative fallback stays inside this private, disposable directory.
fn node_gyp_shims(opts: &RunOptions) -> io::Result<Option<tempfile::TempDir>> {
    let configured = opts
        .node_gyp
        .clone()
        .or_else(|| opts.env.get("npm_config_node_gyp").map(PathBuf::from))
        .or_else(|| std::env::var_os("npm_config_node_gyp").map(PathBuf::from));
    let Some(tool) = configured else {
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
    let scripts = &pkg["scripts"];
    let script = |event: &str| scripts[event].as_str().filter(|s| !s.is_empty());
    if let Some(cmd) = opts
        .cmd
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| script(&opts.event))
    {
        return Some(cmd);
    }
    if opts.event == "install"
        && script("preinstall").is_none()
        && pkg["gypfile"] != false
        && opts.path.join("binding.gyp").is_file()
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
    let title = match pkg["_id"].as_str().or_else(|| pkg["name"].as_str()) {
        Some(id) if !id.is_empty() => format!("{id} {}", opts.event),
        _ => opts.event.clone(),
    };
    let line = format!("{} {}", cmd.trim(), opts.args.join(" "));
    Some([title, line.trim().to_owned()])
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

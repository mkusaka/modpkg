use super::{RunOptions, package_envs, set_path::set_path};
use serde_json::Value;
use std::{
    io,
    path::{PathBuf, absolute},
    process::Command,
};

fn sh_command(cmd: &str, args: &[String]) -> String {
    let mut command = cmd.to_owned();
    for arg in args {
        command.push_str(" '");
        command.push_str(&arg.replace('\'', "'\\''"));
        command.push('\'');
    }
    command
}

#[cfg(windows)]
fn shell_command(shell: PathBuf, cmd: &str, args: &[String]) -> io::Result<Command> {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new(&shell);
    let name = shell.file_stem().unwrap_or_default().to_string_lossy();
    if !name.eq_ignore_ascii_case("cmd") {
        command.arg("-c").arg(sh_command(cmd, args));
        return Ok(command);
    }
    let mut line = cmd.to_owned();
    for arg in args {
        if arg.contains(['\n', '\r', '%', '!', '"']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported cmd.exe argument",
            ));
        }
        line.push_str(" \"");
        line.push_str(arg);
        for _ in arg.chars().rev().take_while(|&c| c == '\\') {
            line.push('\\');
        }
        line.push('"');
    }
    command
        .args(["/d", "/s", "/c"])
        .raw_arg(format!("\"{line}\""));
    Ok(command)
}

pub fn make_spawn_args(opts: &RunOptions, pkg: &Value, cmd: &str) -> io::Result<Command> {
    prepare(opts, pkg, cmd, None)
}

pub(super) fn prepare(
    opts: &RunOptions,
    pkg: &Value,
    cmd: &str,
    shim: Option<&std::path::Path>,
) -> io::Result<Command> {
    let shell = opts
        .script_shell
        .clone()
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "cmd.exe" } else { "sh" }));
    #[cfg(windows)]
    let command = shell_command(shell, cmd, &opts.args)?;
    #[cfg(not(windows))]
    let command = {
        let mut command = Command::new(shell);
        command.arg("-c").arg(sh_command(cmd, &opts.args));
        command
    };
    configure(command, opts, pkg, cmd, shim)
}

/// Invoke a JavaScript bin without interpreting its arguments as shell text.
/// The caller has already resolved the package entry point.
#[cfg(windows)]
pub fn node_bin(opts: &RunOptions, pkg: &Value, path: &std::path::Path) -> io::Result<i32> {
    opts.validate()?;
    let mut command = Command::new("node.exe");
    command.arg("--").arg(path).args(&opts.args);
    let script = format!("node \"{}\"", path.display());
    let status = configure(command, opts, pkg, &script, None)?.status()?;
    Ok(status.code().unwrap_or(1))
}

fn configure(
    mut command: Command,
    opts: &RunOptions,
    pkg: &Value,
    cmd: &str,
    shim: Option<&std::path::Path>,
) -> io::Result<Command> {
    let cwd = absolute(&opts.path)?;
    // The launching directory can differ from the package directory.
    command.env("INIT_CWD", std::env::current_dir()?);
    if let Ok(exe) = std::env::current_exe() {
        command.env("npm_execpath", exe);
    }
    let node = if cfg!(windows) { "node.exe" } else { "node" };
    if let Some(path) = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(node))
            .find(|path| path.is_absolute() && path.is_file())
    }) {
        command.env("NODE", &path).env("npm_node_execpath", path);
    }
    let path = set_path(opts, &cwd, shim)?;
    command
        .current_dir(&cwd)
        .envs(&opts.env)
        .envs(package_envs(pkg))
        .env("npm_package_json", cwd.join("package.json"))
        .env("npm_lifecycle_event", &opts.event)
        .env("npm_lifecycle_script", cmd)
        .env("PATH", &path);
    for key in opts.env.keys().filter(|k| k.eq_ignore_ascii_case("path")) {
        command.env(key, &path);
    }
    if let Some(node_gyp) = &opts.node_gyp {
        command.env("npm_config_node_gyp", node_gyp);
    } else if !opts.env.contains_key("npm_config_node_gyp")
        && std::env::var_os("npm_config_node_gyp").is_none()
        && let Some(search) = opts
            .env
            .get("PATH")
            .map(std::ffi::OsString::from)
            .or_else(|| std::env::var_os("PATH"))
        && let Some(gyp) = modpkg_config::node_gyp(&search)
    {
        command.env("npm_config_node_gyp", gyp);
    }
    Ok(command)
}

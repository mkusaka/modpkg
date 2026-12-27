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

/// Find node-gyp without invoking npm. Prefer npm's bundled dependency
/// next to the configured Node installation, then a standalone install.
fn node_gyp(path: &std::ffi::OsStr) -> Option<PathBuf> {
    let relative = "node-gyp/bin/node-gyp.js";
    let node = if cfg!(windows) { "node.exe" } else { "node" };
    if let Some(bin) =
        std::env::split_paths(path).find(|dir| dir.is_absolute() && dir.join(node).is_file())
    {
        let modules = if cfg!(windows) {
            bin.join("node_modules")
        } else {
            bin.parent().unwrap_or(&bin).join("lib/node_modules")
        };
        for candidate in [
            modules.join("npm/node_modules").join(relative),
            modules.join(relative),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        #[cfg(unix)]
        if let Ok(target) = bin.join("node-gyp").canonicalize()
            && target.ends_with("node-gyp.js")
            && target.is_file()
        {
            return Some(target);
        }
    }
    None
}

pub fn make_spawn_args(opts: &RunOptions, pkg: &Value, cmd: &str) -> io::Result<Command> {
    let cwd = absolute(&opts.path)?;
    let shell = opts
        .script_shell
        .clone()
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "cmd.exe" } else { "sh" }));
    #[cfg(windows)]
    let mut command = shell_command(shell, cmd, &opts.args)?;
    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new(shell);
        command.arg("-c").arg(sh_command(cmd, &opts.args));
        command
    };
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
    let path = set_path(opts, &cwd)?;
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
        && let Some(gyp) = node_gyp(&search)
    {
        command.env("npm_config_node_gyp", gyp);
    }
    Ok(command)
}

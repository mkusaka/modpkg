use super::{RunOptions, package_envs, set_path::spawn_path};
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

/// The shell comes from the launching process, not from package data or
/// a child environment override. Match @npmcli/promise-spawn's default.
pub fn default_shell() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("ComSpec")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| "cmd.exe".into())
    }
    #[cfg(not(windows))]
    {
        "sh".into()
    }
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
    let shell = opts.script_shell.clone().unwrap_or_else(default_shell);
    // An explicitly empty scriptShell is falsy in promise-spawn. On Unix
    // that means a direct exec with the original argv, without a shell.
    #[cfg(unix)]
    if shell.as_os_str().is_empty() {
        let mut command = Command::new(cmd);
        command.args(&opts.args);
        return configure(command, opts, pkg, cmd, shim);
    }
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

// Canonical package directories on Windows often carry a verbatim prefix.
// Node's path.dirname and realpath preserve that prefix even when the
// child process sees an ordinary drive path. Only shorten a drive path
// if the ordinary spelling resolves back to the same file.
#[cfg(windows)]
fn manifest_path(path: PathBuf) -> PathBuf {
    if let Some(plain) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && std::path::Path::new(plain).is_absolute()
        && std::fs::canonicalize(plain).is_ok_and(|resolved| resolved == path)
    {
        return PathBuf::from(plain);
    }
    path
}

fn node_executable(search: &std::ffi::OsStr) -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    for dir in std::env::split_paths(search) {
        let path = dir.join(name);
        if !path.is_absolute() || !path.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::{ffi::CString, os::unix::ffi::OsStrExt};
            let Ok(raw) = CString::new(path.as_os_str().as_bytes()) else {
                continue;
            };
            // SAFETY: raw owns a NUL-terminated path for the duration of access.
            if unsafe { libc::access(raw.as_ptr(), libc::X_OK) } != 0 {
                continue;
            }
            // Node exposes the resolved process.execPath, even when it was
            // selected through a symlink. Do not rewrite the search path.
            return path.canonicalize().ok();
        }
        #[cfg(not(unix))]
        return Some(path);
    }
    None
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
    if let Some(path) = std::env::var_os("PATH")
        .as_deref()
        .and_then(node_executable)
    {
        command.env("NODE", &path).env("npm_node_execpath", path);
    }
    let (path, aliases) = spawn_path(opts, &cwd, shim)?;
    // npm resolves the manifest lexically but passes the original path to spawn.
    let manifest = modpkg_npm_package_arg::node_resolve(&cwd)?.join("package.json");
    #[cfg(windows)]
    let manifest = manifest_path(manifest);
    command
        .current_dir(&cwd)
        .envs(&opts.env)
        .envs(package_envs(pkg))
        .env("npm_package_json", manifest)
        .env("npm_lifecycle_event", &opts.event)
        .env("npm_lifecycle_script", cmd)
        .env("PATH", &path);
    for key in aliases {
        command.env(key, &path);
    }
    for key in opts.env.keys().filter(|k| k.eq_ignore_ascii_case("path")) {
        command.env(key, &path);
    }
    if let Some(node_gyp) = opts.configured_node_gyp() {
        command.env("npm_config_node_gyp", node_gyp);
    }
    Ok(command)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn comspec_selects_the_process_shell_unless_explicitly_overridden() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = RunOptions::new(dir.path(), "test");
        opts.env.insert("ComSpec".into(), "ignored.exe".into());
        let command = make_spawn_args(&opts, &Value::Null, "echo ok").unwrap();
        let expected = std::env::var_os("ComSpec")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "cmd.exe".into());
        assert_eq!(command.get_program(), expected.as_os_str());

        opts.script_shell = Some(r"C:\tools\cmd.exe".into());
        let explicit = make_spawn_args(&opts, &Value::Null, "echo ok").unwrap();
        assert_eq!(
            explicit.get_program(),
            std::ffi::OsStr::new(r"C:\tools\cmd.exe")
        );
        opts.args.push("%PATH%".into());
        assert!(make_spawn_args(&opts, &Value::Null, "echo ok").is_err());
    }

    #[test]
    fn manifest_env_uses_a_node_drive_path_for_canonical_roots() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("package.json");
        std::fs::write(&file, "{}").unwrap();
        let full = file.canonicalize().unwrap();
        let exposed = manifest_path(full.clone());
        assert!(!exposed.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(exposed.canonicalize().unwrap(), full);
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    // npm/run-script v11.0.0 test/make-spawn-args.js "provided args",
    // and npm/cli 7acc3775 @npmcli/promise-spawn/lib/index.js.
    #[test]
    fn empty_script_shell_keeps_direct_argv() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = RunOptions::new(dir.path(), "test");
        opts.script_shell = Some(PathBuf::new());
        opts.args = vec!["one two".into(), String::new(), "a'b".into()];
        let command = make_spawn_args(&opts, &Value::Null, "tool name").unwrap();
        assert_eq!(command.get_program(), std::ffi::OsStr::new("tool name"));
        let expected = opts.args.iter().map(std::ffi::OsStr::new);
        assert!(command.get_args().eq(expected));
    }

    #[test]
    fn node_lookup_skips_nonexecutables_and_resolves_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let blocked = root.path().join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("node"), b"").unwrap();
        symlink("/bin/sh", root.path().join("node")).unwrap();
        let search = std::env::join_paths([blocked.as_path(), root.path()]).unwrap();
        let actual = node_executable(&search).unwrap();
        assert_eq!(actual, std::fs::canonicalize("/bin/sh").unwrap());
    }
}

//! npm/cli lib/commands/explore.js for local installed packages.
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, ScriptResult, run_script_pkg};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug)]
struct Failure {
    message: String,
    code: Value,
    signal: Option<String>,
}

impl Failure {
    fn status(&self) -> i32 {
        self.code
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| *n != 0)
            .unwrap_or(1)
    }

    fn process_exit(&self) -> bool {
        let signal = self.signal.as_deref().is_some_and(|s| s.starts_with("SIG"));
        self.message == "command failed" && (self.code.is_number() || signal)
    }
}

fn finish(interactive: bool, outcome: Result<(), Failure>) -> Result<i32, Failure> {
    match outcome {
        Ok(()) => Ok(0),
        Err(error) if interactive && error.process_exit() => Ok(error.status()),
        Err(error) => Err(error),
    }
}

fn outcome(result: std::io::Result<ScriptResult>) -> Result<(), Failure> {
    match result {
        Ok(out) if out.code == 0 && out.signal.is_none() => Ok(()),
        Ok(out) => Err(Failure {
            message: "command failed".into(),
            code: if out.signal.is_some() {
                Value::Null
            } else {
                out.code.into()
            },
            signal: out.signal.map(|n| format!("SIG{n}")),
        }),
        Err(error) => Err(Failure {
            message: error.to_string(),
            code: format!("{:?}", error.kind()).into(),
            signal: None,
        }),
    }
}

fn manifest(
    dir: &Path,
    load: impl FnOnce(&Path) -> Result<PackageJson, String>,
) -> Result<PackageJson, String> {
    let mut pkg = load(dir)?;
    pkg.normalize()?;
    Ok(pkg)
}

pub fn explore(args: &[String]) -> Result<i32, String> {
    const USAGE: &str = "EUSAGE: mod explore <package> [-- <command>]";
    let prefix = super::prefix::local_prefix()?;
    let args = super::workspaces::local_package_args(args, &prefix)?;
    let mut cli = BTreeMap::new();
    let mut shell = None;
    let mut name = None;
    let mut command = vec![];
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--" => {
                command.extend(iter.cloned());
                break;
            }
            "--silent" | "-s" => {
                cli.insert("loglevel".into(), "silent".into());
            }
            "--quiet" | "-q" => {
                cli.insert("loglevel".into(), "warn".into());
            }
            "--loglevel" => {
                cli.insert("loglevel".into(), iter.next().ok_or(USAGE)?.clone());
            }
            "--json" | "--color" => {
                cli.insert(arg[2..].into(), "true".into());
            }
            "--no-json" | "--no-color" => {
                cli.insert(arg[5..].into(), "false".into());
            }
            s if s.starts_with("--loglevel=")
                || s.starts_with("--json=")
                || s.starts_with("--color=") =>
            {
                let (key, value) = s[2..].split_once('=').unwrap();
                cli.insert(key.into(), value.into());
            }
            "--shell" => shell = Some(iter.next().ok_or(USAGE)?.to_owned()),
            s if s.starts_with("--shell=") => shell = Some(s["--shell=".len()..].to_owned()),
            s if s.starts_with('-') => return Err(USAGE.into()),
            s if name.is_none() => name = Some(s),
            _ => {
                command.push(arg.clone());
                command.extend(iter.cloned());
                break;
            }
        }
    }
    let name = name.ok_or(USAGE)?;
    let root = prefix.canonicalize().map_err(|e| e.to_string())?;
    modpkg_npm_package_arg::resolve(Some(name), "*", &root).map_err(|_| USAGE)?;
    let dir = root.join("node_modules").join(name);
    let cfg = modpkg_config::Config::load_with_cli(&prefix, &cli).map_err(|e| e.to_string())?;
    let report = || {
        if cfg.get("loglevel") != Some("silent") {
            let name = crate::utils::error_message::terminal(name);
            eprintln!("mod error explore It doesn't look like {name} is installed.");
        }
    };
    let missing = || crate::utils::error_message::missing_manifest(&dir.join("package.json"));
    let actual = dir.canonicalize().map_err(|error| {
        report();
        if error.kind() == std::io::ErrorKind::NotFound {
            missing()
        } else {
            error.to_string()
        }
    })?;
    if !actual.starts_with(&root)
        || actual == root
        || actual == root.join("node_modules")
        || actual.join("package.json").is_symlink()
    {
        return Err("EINVALIDLOCATION: expected a package inside this project".into());
    }
    let pkg = manifest(&actual, PackageJson::load).map_err(|error| {
        report();
        if matches!(actual.join("package.json").try_exists(), Ok(false)) {
            missing()
        } else {
            error
        }
    })?;
    let mut opts = RunOptions::new(&dir, "_explore");
    opts.inherit = true;
    opts.env = super::script_env::script_env(&cfg, &prefix, "explore");
    let script = command.join(" ");
    if command.is_empty() {
        println!(
            "\nExploring {}\nType 'exit' or ^D when finished\n",
            dir.display()
        );
    }
    opts.cmd = Some(if script.trim().is_empty() {
        shell
            .or_else(|| std::env::var(if cfg!(windows) { "ComSpec" } else { "SHELL" }).ok())
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    "cmd.exe".into()
                } else {
                    "sh".into()
                }
            })
    } else {
        script.trim().into()
    });
    let mut notice = super::run_script::run_notices(&cfg);
    if let Some([title, line]) = modpkg_run_script::script_banner(&opts, &pkg.content) {
        notice(&title);
        notice(super::exec::notice_script(&line));
    }
    let result = run_script_pkg(&opts, &pkg.content);
    let status = result.as_ref().map_or(1, |out| out.code);
    match finish(command.is_empty(), outcome(result)) {
        Ok(code) => Ok(code),
        Err(error) if error.process_exit() && status > 0 => {
            // Only the masked command enters diagnostics. Never use this
            // representation to run a process or re-read package scripts.
            if let Some(script) = &mut opts.cmd {
                *script = super::exec::notice_script(script).to_owned();
            }
            let command = super::run_script::owner_diagnostic(&opts, &pkg.content);
            let path: String = dir
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            let path = crate::utils::error_message::redact(&path);
            Err(format!(
                "ELIFECYCLE: command failed\ncode {status}\ncommand {command}\npath {path}"
            ))
        }
        Err(error) if error.process_exit() => Ok(status),
        Err(error) if error.status() == 1 => Err(error.message),
        Err(error) => {
            eprintln!("{}", error.message);
            Ok(error.status())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected(code: Value, message: &str, expected: i32) {
        let failure = Failure {
            message: message.into(),
            code: code.clone(),
            signal: None,
        };
        let err = finish(true, Err(failure)).unwrap_err();
        assert_eq!(err.message, message);
        assert_eq!(err.code, code);
        assert_eq!(err.status(), expected);
    }

    #[test]
    fn spawn_failure() {
        rejected(33.into(), "glorb", 33);
    }

    #[test]
    fn spawn_failure_zero() {
        rejected(0.into(), "glorb", 1);
    }

    #[test]
    fn spawn_failure_named_code() {
        rejected("EPROBLEM".into(), "command failed", 1);
    }

    #[test]
    fn non_interactive_signal() {
        let failure = Failure {
            message: "command failed".into(),
            code: 0.into(),
            signal: Some("SIGPROBLEM".into()),
        };
        let err = finish(false, Err(failure)).unwrap_err();
        assert_eq!(err.message, "command failed");
        assert_eq!(err.signal.as_deref(), Some("SIGPROBLEM"));
        assert_eq!(finish(true, Err(err)).unwrap(), 1);
    }

    #[test]
    fn package_lookup_failure_preserves_message() {
        let dir = Path::new("node_modules/pkg");
        let error = manifest(dir, |_| Err("plurple".into()));
        assert_eq!(error.err().as_deref(), Some("plurple"));
    }
}

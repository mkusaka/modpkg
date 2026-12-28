//! npm/cli lib/base-cmd.js checkDevEngines for run and lifecycle commands.
use modpkg_npm_install_checks::{Environment, check_dev_engines};
use serde_json::{Value, json};
use std::process::Command;

fn version(tool: &str, arg: &str) -> Option<String> {
    Command::new(tool)
        .arg(arg)
        .env_remove("NODE_OPTIONS")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

pub(crate) fn check(pkg: &Value, force: bool, silent: bool) -> Result<(), String> {
    check_with_launcher(pkg, force, silent, None)
}

pub(super) fn check_with_launcher(
    pkg: &Value,
    force: bool,
    silent: bool,
    launcher: Option<&str>,
) -> Result<(), String> {
    let Some(wanted) = pkg.get("devEngines") else {
        return Ok(());
    };
    let env = Environment::current();
    let mut current = json!({
        "os":{"name":env.os},
        "libc":{"name":env.libc},
        "cpu":{"name":env.cpu},
        "packageManager":{"name":"npm","version":super::super::script_env::NPM_VERSION},
        "runtime":{"name":"node"}
    });
    let needs_version = |key: &str| {
        let spec = &wanted[key];
        spec.get("version").is_some()
            || spec
                .as_array()
                .is_some_and(|a| a.iter().any(|e| e.get("version").is_some()))
    };
    // npm-install-checks reads process.version. A different Node executable
    // on PATH should not replace the runtime that launched this command.
    if needs_version("runtime")
        && let Some(node) = launcher
            .filter(|v| modpkg_node_semver::clean(v).is_some())
            .map(str::to_owned)
            .or_else(|| version("node", "--version"))
    {
        current["runtime"]["version"] = node.into();
    }
    #[cfg(unix)]
    if needs_version("os")
        && let Some(release) = version("uname", "-r")
    {
        current["os"]["version"] = release.into();
    }
    let issues = check_dev_engines(wanted, &current, Default::default())?;
    let mut error = None;
    for issue in issues {
        let message = format!("EBADDEVENGINES: {issue}\n{}", issue.errors.join("\n"));
        if issue.is_error && !force {
            error.get_or_insert(message);
        } else if (issue.is_warn || issue.is_error) && !silent {
            eprintln!("mod warn {message}");
        }
    }
    error.map_or(Ok(()), Err)
}

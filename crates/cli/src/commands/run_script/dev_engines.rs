//! npm/cli lib/base-cmd.js checkDevEngines for run and lifecycle commands.
use modpkg_npm_install_checks::{DevEngineIssue, Environment, check_dev_engines};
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

// npm-install-checks reads process.version. A different Node executable
// on PATH should not replace the runtime that launched this command.
fn current_version(engine: &str, launcher: Option<&str>) -> Option<String> {
    match engine {
        "runtime" => launcher
            .filter(|v| modpkg_node_semver::clean(v).is_some())
            .map(str::to_owned)
            .or_else(|| version("node", "--version")),
        #[cfg(unix)]
        "os" => version("uname", "-r"),
        _ => None,
    }
}

pub(super) fn check(pkg: &Value, cfg: &modpkg_config::Config) -> Result<(), String> {
    check_command(pkg, cfg, false, None)
}

pub(super) fn check_command(
    pkg: &Value,
    cfg: &modpkg_config::Config,
    lifecycle: bool,
    nested_log: Option<(Option<&str>, bool)>,
) -> Result<(), String> {
    let Some(wanted) = pkg.get("devEngines") else {
        return Ok(());
    };
    let force = cfg.get("force") == Some("true");
    let configured = || (cfg.get("loglevel"), super::log_color(cfg));
    let (level, color) = nested_log.unwrap_or_else(configured);
    let suppress_warnings = matches!(level, Some("silent" | "error"));
    let launcher = cfg.launcher_node();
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
    for engine in ["runtime", "os"] {
        if needs_version(engine)
            && let Some(version) = current_version(engine, launcher)
        {
            current[engine]["version"] = version.into();
        }
    }
    let issues = check_dev_engines(wanted, &current, Default::default())?;
    // LifecycleCmd.exec delegates to npm.exec('run'), so a successful
    // first check reports its warnings again. Reuse the runtime probes.
    let failure = issues.iter().find(|issue| !force && issue.is_error);
    if !suppress_warnings && !issues.is_empty() {
        let prefix = modpkg_cli::display::log_prefix("mod", "warn", "EBADDEVENGINES", color);
        let warnings = issues.iter().filter(|issue| issue.is_warn);
        let forced = issues.iter().filter(|issue| force && issue.is_error);
        let messages = warnings
            .chain(forced)
            .enumerate()
            .map(|(index, issue)| {
                let message = diagnostic(issue, index == 0, launcher, color);
                crate::utils::error_message::terminal(&message).into_owned()
            })
            .collect::<Vec<_>>();
        let passes = 1 + usize::from(lifecycle && failure.is_none());
        for _ in 0..passes {
            for message in &messages {
                for line in message.lines() {
                    eprintln!("{prefix} {line}");
                }
            }
        }
    }
    if let Some(issue) = failure {
        let message = diagnostic(issue, true, launcher, false);
        return Err(format!("EBADDEVENGINES: {message}"));
    }
    Ok(())
}

fn diagnostic(issue: &DevEngineIssue, first: bool, launcher: Option<&str>, color: bool) -> String {
    let intro = if first {
        "The developer of this package has specified the following through devEngines\n"
    } else {
        ""
    };
    let mut detail = json!({"current": issue.current, "required": issue.required});
    // A name-only mismatch still prints the current runtime version. Avoid
    // this lookup for valid names and suppressed warnings.
    if detail["current"].get("version").is_none()
        && let Some(version) = current_version(&issue.engine, launcher)
    {
        detail["current"]["version"] = version.into();
    }
    let detail = super::super::pkg::inspect_default(&detail, color);
    format!("{intro}{issue}\n{}\n{detail}", issue.errors.join("\n"))
}

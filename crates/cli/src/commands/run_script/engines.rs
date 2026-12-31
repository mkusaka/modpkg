//! npm/cli base-cmd and Arborist build-ideal-tree engine checks.
use modpkg_config::Config;
use serde_json::Value;
use std::sync::OnceLock;

pub(crate) fn node_runtime() -> Option<&'static str> {
    static VERSION: OnceLock<Option<String>> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            // npm/cli lib/npm.js sets flat.nodeVersion to process.version.
            // The deferred Arborist callback runs without a Config reference.
            std::env::var("MODPKG_LAUNCHER_NODE_VERSION")
                .ok()
                .filter(|v| modpkg_config::valid_launcher_node(v))
                .and_then(|v| modpkg_node_semver::clean(&v))
                .or_else(|| node_runtime_at(std::path::Path::new("node")))
        })
        .as_deref()
}

pub(crate) fn node_runtime_at(node: &std::path::Path) -> Option<String> {
    std::process::Command::new(node)
        .arg("--version")
        .env_remove("NODE_OPTIONS")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| modpkg_node_semver::clean(s.trim()))
}

// npm/cli lib/npm.js checks the local prefix before command execution.
// A selected workspace never supplies the owner's developer requirements.
pub(crate) fn check_project_developer(cfg: &Config) -> Result<(), String> {
    if let Some(root) = cfg
        .path(modpkg_config::Source::Project)
        .and_then(std::path::Path::parent)
    {
        check_developer(root, cfg)?;
    }
    Ok(())
}

// npm/cli lib/base-cmd.js ignores read and normalization failures in checkDevEngines.
// Commands that need a manifest handle those errors during their own load.
pub(crate) fn check_developer(root: &std::path::Path, cfg: &Config) -> Result<(), String> {
    if cfg.get("global") != Some("true")
        && cfg.get("location") != Some("global")
        && let Ok(mut pkg) = modpkg_package_json::PackageJson::load_for_normalize(root)
        && pkg.content.get("devEngines").is_some()
        && pkg.normalize().is_ok()
    {
        super::dev_engines::check(&pkg.content, cfg)?;
    }
    Ok(())
}

pub(crate) fn check(
    pkg: &Value,
    cfg: &Config,
    project: bool,
    updating_npm: bool,
) -> Result<(), String> {
    check_with_precedence(pkg, cfg, project, updating_npm, || Ok(()))
}

pub(crate) fn check_with_precedence(
    pkg: &Value,
    cfg: &Config,
    project: bool,
    updating_npm: bool,
    before_diagnostic: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let force = cfg.get("force") == Some("true");
    let quiet = matches!(cfg.get("loglevel"), Some("silent" | "error"));
    if project && pkg.get("devEngines").is_some() {
        return super::dev_engines::check(pkg, cfg);
    }
    if !pkg["engines"].is_object() {
        return Ok(());
    }
    // npm-install-checks skips only the Node range under --force.
    // A global npm request has a separate, unconditional preflight.
    let skip_node = force && !updating_npm;
    let node = if !skip_node && (updating_npm || pkg["engines"]["node"].is_string()) {
        match cfg.launcher_node() {
            Some(v) if modpkg_node_semver::clean(v).is_some() => Some(v),
            _ => node_runtime(),
        }
    } else {
        None
    };
    let npm = if updating_npm {
        pkg["version"].as_str()
    } else {
        Some(super::super::script_env::NPM_VERSION)
    };
    if let Err(error) = modpkg_npm_install_checks::check_engine(pkg, npm, node, skip_node) {
        before_diagnostic()?;
        let name = pkg["name"].as_str().unwrap_or("package");
        let message = format!("{error} for {name}, required {}", error.required);
        let reject = if updating_npm {
            !force
        } else {
            cfg.get("engine-strict") == Some("true")
        };
        if reject {
            let Some(runtime) = node_runtime() else {
                return Err(message);
            };
            let detail = error.engine_message(
                pkg["name"].as_str().unwrap_or_default(),
                pkg["version"].as_str().unwrap_or_default(),
                runtime,
                super::super::script_env::NPM_VERSION,
            );
            return Err(format!("{}: {detail}", error.code));
        }
        if updating_npm && !quiet {
            let version = npm.and_then(modpkg_node_semver::clean).unwrap_or_default();
            let runtime = node.and_then(modpkg_node_semver::clean).unwrap_or_default();
            eprintln!(
                "mod warn install Forcing global npm install with incompatible version {version} into node v{runtime}"
            );
        } else if !quiet {
            eprintln!("mod warn {message}");
        }
    }
    Ok(())
}

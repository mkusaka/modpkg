//! npm/cli base-cmd and Arborist build-ideal-tree engine checks.
use modpkg_config::Config;
use serde_json::Value;
use std::sync::OnceLock;

pub(crate) fn node_runtime() -> Option<&'static str> {
    static VERSION: OnceLock<Option<String>> = OnceLock::new();
    VERSION
        .get_or_init(|| node_runtime_at(std::path::Path::new("node")))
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

pub(crate) fn check(
    pkg: &Value,
    cfg: &Config,
    project: bool,
    updating_npm: bool,
) -> Result<(), String> {
    let force = cfg.get("force") == Some("true");
    let silent = cfg.get("loglevel") == Some("silent");
    if project && pkg.get("devEngines").is_some() {
        return super::check_dev_engines(pkg, force, silent);
    }
    if !pkg["engines"].is_object() {
        return Ok(());
    }
    let node = if pkg["engines"]["node"].is_string() {
        node_runtime()
    } else {
        None
    };
    if let Err(error) = modpkg_npm_install_checks::check_engine(
        pkg,
        Some(super::super::script_env::NPM_VERSION),
        node,
        false,
    ) {
        let name = pkg["name"].as_str().unwrap_or("package");
        let message = format!("{error} for {name}, required {}", error.required);
        if !force && (updating_npm || cfg.get("engine-strict") == Some("true")) {
            return Err(message);
        }
        if !silent {
            eprintln!("mod warn {message}");
        }
    }
    Ok(())
}

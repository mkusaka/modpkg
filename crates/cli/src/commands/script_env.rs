//! Child environment from @npmcli/config/lib/set-envs.js. Export script
//! settings by name, never arbitrary project or credential configuration.
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, io::IsTerminal, path::Path};

// npm compatibility level of the pinned upstream revision.
pub const NPM_VERSION: &str = "12.2.3";

pub fn script_env(cfg: &Config, prefix: &Path, command: &str) -> BTreeMap<String, String> {
    // Match npm's COLOR setting without mutating the parent process.
    let color = match cfg.get("color") {
        Some("always") => true,
        Some("false") => false,
        _ => std::io::stdout().is_terminal(),
    };
    let mut env = BTreeMap::from([
        ("COLOR".into(), if color { "1" } else { "0" }.into()),
        ("npm_command".into(), command.into()),
        (
            "npm_config_local_prefix".into(),
            prefix.to_string_lossy().into_owned(),
        ),
        ("npm_config_npm_version".into(), NPM_VERSION.into()),
    ]);
    if let Some(dir) = crate::utils::cmd_list::invocation_directory() {
        env.insert("INIT_CWD".into(), dir.to_string_lossy().into_owned());
    }
    if let Some(p) = cfg.get("prefix") {
        env.insert("npm_config_global_prefix".into(), p.into());
    }
    for key in [
        "cache",
        "userconfig",
        "globalconfig",
        "ignore-scripts",
        "if-present",
        "foreground-scripts",
        "node-gyp",
        "script-shell",
        "offline",
        "prefer-offline",
        "omit",
        "include",
        "loglevel",
        "json",
        "parseable",
        "dry-run",
        "tag",
        "save-exact",
        "save-prefix",
        "legacy-peer-deps",
        "install-strategy",
    ] {
        if cfg.source(key) == Some(Source::Default) || cfg.interpolated(key) {
            continue;
        }
        if cfg.get(key).is_some() {
            let values = cfg
                .get_all(key)
                .iter()
                .map(|s| if s == "false" { "" } else { s.as_str() })
                .collect::<Vec<_>>()
                .join("\n\n");
            env.insert(format!("npm_config_{}", key.replace('-', "_")), values);
        }
    }
    env
}

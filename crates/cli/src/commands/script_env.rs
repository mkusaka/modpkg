//! Child environment from @npmcli/config/lib/set-envs.js. Export script
//! settings by name, never arbitrary project or credential configuration.
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, io::IsTerminal, path::Path};

// npm compatibility level of the pinned upstream revision.
pub const NPM_VERSION: &str = "12.2.3";

pub fn script_env(cfg: &Config, prefix: &Path, command: &str) -> BTreeMap<String, String> {
    // Match npm's COLOR setting without mutating the parent process.
    let color = cfg.color_for_tty(std::io::stdout().is_terminal());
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
    if !cfg.interpolated("prefix")
        && let Some(p) = cfg.get("prefix")
    {
        env.insert("npm_config_global_prefix".into(), p.into());
    }
    // buildOmitList can set NODE_ENV in a lower layer before --include
    // changes the final dependency plan. Keep this child-only for all hooks.
    if cfg.lifecycle_production() {
        env.insert("NODE_ENV".into(), "production".into());
    }
    cfg.set_script_config(&mut env);
    if !cfg.interpolated("node-gyp")
        && cfg.source("node-gyp") != Some(Source::Default)
        && let Some(path) = cfg.get("node-gyp")
    {
        env.insert("npm_config_node_gyp".into(), path.into());
    }
    env
}

// Match the CLI array representation consumed by Config::load_with_cli.
pub(super) fn push_kind(cli: &mut BTreeMap<String, String>, key: &str, kind: &str) {
    let list = cli.entry(key.into()).or_default();
    if !list.is_empty() {
        list.push_str("\n\n");
    }
    list.push_str(kind);
}

// Report each key once per config source, in the order it was supplied.
// Install-test delegates to install and must not repeat diagnostics at test.
pub(super) fn report_legacy(cfg: &Config, args: &[String]) {
    if matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        return;
    }
    let mut order = Vec::new();
    for arg in args.iter().take_while(|s| *s != "--") {
        let Some(flag) = arg.strip_prefix("--") else {
            continue;
        };
        let name = flag.split_once('=').map_or(flag, |(name, _)| name);
        let key = name.strip_prefix("no-").unwrap_or(name);
        if matches!(
            key,
            "production"
                | "dev"
                | "optional"
                | "only"
                | "also"
                | "global-style"
                | "legacy-bundling"
                | "cache-min"
                | "cache-max"
        ) && !order.iter().any(|seen| seen == key)
        {
            order.push(key.to_owned());
        }
    }
    super::config::report_deprecated(cfg, &order);
}

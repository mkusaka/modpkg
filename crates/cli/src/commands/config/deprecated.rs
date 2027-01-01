//! npm/cli workspaces/config/lib/index.js #checkDeprecated and log prefixes.
//! Only keys and upstream descriptions are logged, never config values.
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, sync::LazyLock};

static MESSAGES: LazyLock<BTreeMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("deprecated.json")).unwrap());

// config set uses the raw Definition.deprecated string, including its
// whitespace. Only regular config-load warnings normalize the description.
pub(super) fn check_set(key: &str) -> Result<(), String> {
    if let Some(message) = MESSAGES.get(key) {
        return Err(format!(
            "The `{key}` option is deprecated, and cannot be set in this way{message}"
        ));
    }
    Ok(())
}

pub(super) fn report(cfg: &Config, order: &[String]) {
    report_matching(cfg, order, |_| true);
}

pub(super) fn report_matching(cfg: &Config, order: &[String], include: impl Fn(&str) -> bool) {
    if matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        return;
    }
    for source in [
        Source::Builtin,
        Source::Cli,
        Source::Environment,
        Source::Project,
        Source::User,
        Source::Global,
    ] {
        if source == Source::Environment
            && MESSAGES
                .keys()
                .all(|key| cfg.get_all_at(source, key).is_empty())
        {
            continue;
        }
        super::visit_loaded_keys(cfg, source, order, |key| {
            if !include(key) {
                return;
            }
            let Some(message) = MESSAGES.get(key) else {
                return;
            };
            if cfg.get_all_at(source, key).is_empty() {
                return;
            }
            let message = message.trim().replacen("\n      ", "\n", 1);
            let mut lines = message.lines();
            eprintln!("mod warn config {key} {}", lines.next().unwrap_or_default());
            for line in lines {
                if line.is_empty() {
                    eprintln!("mod warn config");
                } else {
                    eprintln!("mod warn config {line}");
                }
            }
        });
    }
}

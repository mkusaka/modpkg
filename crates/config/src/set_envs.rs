//! Port of @npmcli/config/lib/set-envs.js. Apply to an explicit child
//! environment only. Never change process-global variables.
use super::{Config, Env, Source};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy)]
pub struct Executables<'a> {
    pub npm: &'a str,
    pub node: &'a str,
    pub node_gyp: &'a str,
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null | Value::Bool(false) => Some(String::new()),
        Value::Bool(true) | Value::Number(_) => Some(value.to_string()),
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => Some(
            items
                .iter()
                .filter_map(text)
                .collect::<Vec<_>>()
                .join("\n\n"),
        ),
        Value::Object(_) => None,
    }
}

// Export only supported non-sensitive options, excluding envExport:false
// fields, credentials, registry-specific keys and deprecated options.
fn exportable(key: &str) -> bool {
    matches!(
        key,
        "all"
            | "audit"
            | "audit-level"
            | "bin-links"
            | "cache"
            | "call"
            | "color"
            | "dry-run"
            | "engine-strict"
            | "fetch-retries"
            | "fetch-retry-factor"
            | "fetch-retry-maxtimeout"
            | "fetch-retry-mintimeout"
            | "fetch-timeout"
            | "force"
            | "foreground-scripts"
            | "format-package-lock"
            | "fund"
            | "global"
            | "globalconfig"
            | "ignore-scripts"
            | "include"
            | "install-links"
            | "install-strategy"
            | "json"
            | "legacy-peer-deps"
            | "location"
            | "loglevel"
            | "long"
            | "maxsockets"
            | "node-options"
            | "offline"
            | "omit"
            | "omit-lockfile-registry-resolved"
            | "package-lock"
            | "package-lock-only"
            | "parseable"
            | "prefer-dedupe"
            | "prefer-offline"
            | "prefer-online"
            | "progress"
            | "save"
            | "save-bundle"
            | "save-dev"
            | "save-exact"
            | "save-optional"
            | "save-peer"
            | "save-prefix"
            | "save-prod"
            | "script-shell"
            | "strict-peer-deps"
            | "tag"
            | "unicode"
            | "userconfig"
            | "yes"
    )
}
impl Config {
    /// Export only configuration intended for lifecycle children. Keep shell
    /// commands and Node startup options out of the child configuration.
    pub fn set_script_config(&self, env: &mut Env) {
        self.export_config(env, &self.display_layers(), true);
    }

    fn export_config(
        &self,
        env: &mut Env,
        layers: &BTreeMap<Source, BTreeMap<String, Value>>,
        lifecycle: bool,
    ) {
        let defaults = &layers[&Source::Default];
        for key in self.keys() {
            let Some(source) = self.source(key) else {
                continue;
            };
            if !exportable(key)
                || lifecycle && matches!(key, "call" | "node-options")
                || self.interpolated(key)
                || matches!(source, Source::Environment | Source::Default)
            {
                continue;
            }
            // Only a trusted caller can opt into changing Node or shell startup.
            if matches!(key, "node-options" | "script-shell") && source != Source::Cli {
                continue;
            }
            let value = &layers[&source][key];
            let inherited = layers.get(&Source::Environment).and_then(|l| l.get(key));
            if Some(value) == defaults.get(key) && inherited.is_none_or(|v| v == value) {
                continue;
            }
            if let Some(value) = text(value) {
                if key == "node-options" && !value.is_empty() {
                    env.insert("NODE_OPTIONS".into(), value.clone());
                }
                env.insert(format!("npm_config_{}", key.replace('-', "_")), value);
            }
        }
    }

    pub fn set_envs(&self, env: &mut Env, init_cwd: &Path, exe: Executables<'_>) {
        let layers = self.display_layers();
        self.export_config(env, &layers, false);
        let defaults = &layers[&Source::Default];
        if let Some(home) = defaults
            .get("userconfig")
            .and_then(Value::as_str)
            .and_then(|s| Path::new(s).parent())
        {
            env.insert("HOME".into(), home.display().to_string());
        }
        env.insert("INIT_CWD".into(), init_cwd.display().to_string());
        if !self.interpolated("prefix")
            && let Some(prefix) = self.get("prefix")
        {
            env.insert("npm_config_global_prefix".into(), prefix.into());
        }
        if let Some(local) = self.path(Source::Project).and_then(Path::parent) {
            env.insert(
                "npm_config_local_prefix".into(),
                local.display().to_string(),
            );
        }
        if let Some(editor) = defaults["editor"].as_str() {
            env.insert("EDITOR".into(), editor.into());
        }
        for (key, val) in [
            ("npm_config_node_gyp", exe.node_gyp),
            (
                "npm_config_npm_version",
                match self.source("npm-version") {
                    Some(Source::Cli | Source::Environment)
                        if !self.interpolated("npm-version") =>
                    {
                        self.get("npm-version").unwrap_or("unknown")
                    }
                    _ => "unknown",
                },
            ),
            ("npm_execpath", exe.npm),
            ("NODE", exe.node),
            ("npm_node_execpath", exe.node),
        ] {
            env.insert(key.into(), val.into());
        }
    }
}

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

// set-envs.js sameConfigValue uses strict equality. JavaScript numbers
// have just one representation, even if the config was written as 2e0.
fn same_value(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        _ => left == right,
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null | Value::Bool(false) => Some(String::new()),
        Value::Bool(true) => Some(value.to_string()),
        Value::Number(n) => n
            .as_f64()
            .map(|v| ryu_js::Buffer::new().format_finite(v).to_owned()),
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
        "access"
            | "all"
            | "allow-same-version"
            | "audit"
            | "audit-level"
            | "bin-links"
            | "cache"
            | "call"
            | "color"
            | "commit-hooks"
            | "cpu"
            | "depth"
            | "description"
            | "diff-ignore-all-space"
            | "diff-name-only"
            | "diff-no-prefix"
            | "diff-text"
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
            | "git-tag-version"
            | "global"
            | "globalconfig"
            | "ignore-scripts"
            | "include"
            | "init-license"
            | "init-private"
            | "init-type"
            | "init-version"
            | "install-links"
            | "install-strategy"
            | "json"
            | "legacy-peer-deps"
            | "libc"
            | "link"
            | "location"
            | "lockfile-version"
            | "loglevel"
            | "logs-max"
            | "long"
            | "maxsockets"
            | "message"
            | "node-options"
            | "offline"
            | "omit"
            | "omit-lockfile-registry-resolved"
            | "os"
            | "pack-destination"
            | "package-lock"
            | "package-lock-only"
            | "parseable"
            | "prefer-dedupe"
            | "prefer-offline"
            | "prefer-online"
            | "preid"
            | "progress"
            | "rebuild-bundle"
            | "save"
            | "save-bundle"
            | "save-dev"
            | "save-exact"
            | "save-optional"
            | "save-peer"
            | "save-prefix"
            | "save-prod"
            | "scope"
            | "script-shell"
            | "sign-git-commit"
            | "sign-git-tag"
            | "strict-allow-scripts"
            | "strict-npmrc"
            | "strict-peer-deps"
            | "tag"
            | "tag-version-prefix"
            | "timing"
            | "unicode"
            | "update-notifier"
            | "userconfig"
            | "workspaces-update"
            | "yes"
    )
}
// Exporting the literal input requires an exact origin match. Parsing only
// the normalized path could leak credentials or path segments removed by URL
// canonicalization. Loopback origins with explicit ports remain supported.
fn registry_origin(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && value.strip_suffix('/').unwrap_or(value) == url.origin().ascii_serialization()
}

impl Config {
    /// Boolean options a lifecycle command can consume. The export allowlist
    /// excludes credentials, command strings and unhandled npm options. Some
    /// local switches affect policy or diagnostics without a child variable.
    pub fn script_boolean(key: &str) -> bool {
        crate::typed_field::npm_boolean(key)
            && (exportable(key)
                || matches!(
                    key,
                    "production"
                        | "dev"
                        | "optional"
                        | "if-present"
                        | "global-style"
                        | "legacy-bundling"
                ))
    }

    /// Parse obsolete cache limits for diagnostics without exporting them.
    pub fn script_number(key: &str) -> bool {
        crate::typed_field::npm_number(key)
            && (exportable(key) || matches!(key, "cache-min" | "cache-max"))
    }

    /// The implicit restart script invokes start without the caller's CLI
    /// flags. npm marks if-present as envExport: false, so the environment
    /// and npmrc layers determine whether a missing start script is allowed.
    pub fn restart_if_present(&self) -> bool {
        self.layers
            .range(..Source::Cli)
            .rev()
            .find_map(|(_, layer)| layer.get("if-present"))
            .and_then(|values| values.last())
            .is_some_and(|value| value == "true")
    }

    /// Reload only the policy used by implicit stop and start. The caller
    /// retains its validated shell and environment. Only trusted CLI paths
    /// are forwarded to the loader, never values from a changed project file.
    pub fn restart_policy(&self, root: &Path, child: &mut Env) -> std::io::Result<(bool, bool)> {
        let (mut raw, mut order) = super::loader::process_env();
        let key = "npm_config_ignore_scripts";
        if let Some(value) = child.get(key)
            && raw.insert(key.into(), value.clone()).is_none()
        {
            order.push(key.into());
        }
        let mut cli = Env::new();
        for name in ["userconfig", "globalconfig"] {
            if self.source(name) == Some(Source::Cli)
                && let Some(path) = self.get(name)
            {
                cli.insert(name.into(), path.into());
            }
        }
        let input = super::Environment {
            raw: &raw,
            order: &order,
        };
        let config = Self::load_inner(root, input, &cli, None, None)?;
        let ignore = config.get("ignore-scripts") == Some("true");
        if ignore
            && config.source("ignore-scripts") != Some(Source::Environment)
            && !config.interpolated("ignore-scripts")
        {
            child.insert(key.into(), "true".into());
        }
        Ok((ignore, config.restart_if_present()))
    }

    /// Export only configuration intended for lifecycle children. Keep shell
    /// commands and Node startup options out of the child configuration.
    pub fn set_script_config(&self, env: &mut Env) {
        self.export_config(env, &self.display_layers(), true);
    }

    /// Format the launcher user agent from the same layers as the child
    /// config. Do not flatten registry options or copy credentials.
    pub fn set_script_runtime(&self, env: &mut Env, runtime: crate::Runtime<'_>, workspace: bool) {
        let layers = self.display_layers();
        self.export_config(env, &layers, true);
        if self.interpolated("user-agent") {
            return;
        }
        let Some(template) = layers
            .values()
            .rev()
            .find_map(|layer| layer.get("user-agent"))
            .and_then(Value::as_str)
        else {
            return;
        };
        let agent = crate::user_agent::render(template, workspace, runtime, env);
        env.insert("npm_config_user_agent".into(), agent);
    }

    fn export_config(
        &self,
        env: &mut Env,
        layers: &BTreeMap<Source, BTreeMap<String, Value>>,
        lifecycle: bool,
    ) {
        let defaults = &layers[&Source::Default];
        // Use only EDITOR, VISUAL or the platform default. A project cannot
        // choose an editor command for a child that might execute it.
        if let Some(editor) = defaults["editor"].as_str() {
            env.insert("EDITOR".into(), editor.into());
        }
        for key in self.keys() {
            let Some(source) = self.source(key) else {
                continue;
            };
            let cli_origin = lifecycle
                && key == "registry"
                && source == Source::Cli
                && self.get(key).is_some_and(registry_origin);
            if !(exportable(key) || cli_origin)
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
            // npm's envConf inherits project, user and global configuration.
            // A CLI reset must be exported even when the caller did not set
            // a matching process variable directly.
            if defaults.get(key).is_some_and(|d| same_value(d, value))
                && layers
                    .range(..=Source::Environment)
                    .rev()
                    .find_map(|(_, layer)| layer.get(key))
                    .is_none_or(|inherited| same_value(inherited, value))
            {
                continue;
            }
            let export = if crate::typed_field::npm_number(key)
                && let Some(n) = value.as_str().and_then(crate::typed_field::infinite_number)
            {
                Some(n.to_owned())
            } else {
                text(value)
            };
            if let Some(value) = export {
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

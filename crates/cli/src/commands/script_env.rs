//! Child environment from @npmcli/config/lib/set-envs.js. Export script
//! settings by name, never arbitrary project or credential configuration.
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, io::IsTerminal, path::Path};

// npm compatibility level of the pinned upstream revision.
pub const NPM_VERSION: &str = "12.2.3";

pub fn script_env(cfg: &Config, prefix: &Path, command: &str) -> BTreeMap<String, String> {
    build_script_env(cfg, prefix, command, false, None)
}

pub fn script_env_for_selection(
    cfg: &Config,
    prefix: &Path,
    command: &str,
    selected_workspace: bool,
) -> BTreeMap<String, String> {
    // Direct invocations have no JS launcher. Reuse the version cached by
    // the engine checks, without probing Node during unrelated installs.
    let detected = if cfg.launcher_node().is_none() {
        super::run_script::engines::node_runtime().map(|version| format!("v{version}"))
    } else {
        None
    };
    build_script_env(
        cfg,
        prefix,
        command,
        selected_workspace,
        detected.as_deref(),
    )
}

fn build_script_env(
    cfg: &Config,
    prefix: &Path,
    command: &str,
    selected_workspace: bool,
    detected: Option<&str>,
) -> BTreeMap<String, String> {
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
    if let Some(node_version) = cfg
        .launcher_node()
        .or(detected)
        .filter(|v| modpkg_node_semver::clean(v).is_some())
    {
        let runtime = runtime_context(node_version, &mut env);
        let workspace = selected_workspace
            || cfg.get("workspaces") == Some("true")
            || !cfg.get_all("workspace").is_empty();
        cfg.set_script_runtime(&mut env, runtime, workspace);
    } else {
        cfg.set_script_config(&mut env);
    }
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

// nopt validates keys in declaration order. Repeated scalar operands
// replace the previous value, while list options keep every member.
#[derive(Default)]
pub(super) struct TypedOptions<'a> {
    save_flag: Option<&'static str>,
    values: Vec<(&'a str, Vec<Option<&'a str>>)>,
}

impl<'a> TypedOptions<'a> {
    pub(super) fn check_save_type(&mut self, option: &str) -> Result<(), String> {
        let flag = option.split('=').next().unwrap();
        super::install::checked_save_type(flag, &mut self.save_flag).map(drop)
    }

    pub(super) fn record(&mut self, key: &'a str, value: Option<&'a str>) {
        // @npmcli/config parseField trims ECMAScript whitespace before
        // validating choices: BOM is whitespace but NEXT LINE is not.
        let value = value.map(|v| v.trim_matches(modpkg_config::typed_field::js_space));
        // nopt maps false to null for nullable choices, cutoffs and depth.
        // Other numbers and lists still validate the literal input.
        let value = if value == Some("false")
            && (matches!(
                key,
                "lockfile-version" | "before" | "min-release-age" | "depth"
            ) || modpkg_config::typed_field::npm_choices(key)
                .is_some_and(|choices| choices.contains(&"null")))
        {
            Some("null")
        } else {
            value
        };
        if let Some((_, values)) = self.values.iter_mut().find(|(name, _)| *name == key) {
            if !matches!(key, "omit" | "include") {
                values.clear();
            }
            values.push(value);
        } else {
            self.values.push((key, vec![value]));
        }
    }

    pub(super) fn apply(
        self,
        cli: &mut BTreeMap<String, String>,
    ) -> Vec<(&'a str, Option<&'a str>, String)> {
        let mut invalid_types = Vec::new();
        for (key, values) in self.values {
            let list = matches!(key, "omit" | "include");
            if list {
                cli.entry(key.into()).or_default();
            }
            for value in values {
                let raw = value.unwrap_or("true");
                if let Some(reason) = super::config::invalid_requirement(key, raw) {
                    invalid_types.push((key, value, reason));
                } else if list {
                    push_kind(cli, key, raw);
                } else {
                    cli.insert(key.into(), raw.into());
                }
            }
        }
        invalid_types
    }

    pub(super) fn load(
        self,
        prefix: &Path,
        cli: &mut BTreeMap<String, String>,
        selection: &super::workspaces::Selection,
    ) -> Result<Config, String> {
        let save_flag = self.save_flag;
        let invalid = self.apply(cli);
        let cfg = Config::load_with_cli(prefix, cli).map_err(|e| e.to_string())?;
        super::install::validate_save_types(&cfg, save_flag)?;
        selection.warn_ignored_config(&cfg);
        if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
            report_invalid(&cfg, invalid);
            super::config::report_dependency_sources(&cfg);
        }
        Ok(cfg)
    }
}

pub(super) fn report_invalid(cfg: &Config, invalid_types: Vec<(&str, Option<&str>, String)>) {
    let color = cfg.color_for_tty(std::io::stderr().is_terminal());
    report_invalid_with_switches(invalid_types, &[], color);
}

pub(super) fn report_invalid_with_switches(
    invalid_types: Vec<(&str, Option<&str>, String)>,
    switches: &[&str],
    color: bool,
) {
    if invalid_types.is_empty() {
        return;
    }
    let prefix = modpkg_cli::display::log_prefix("mod", "warn", "invalid config", color);
    for (key, value, reason) in invalid_types {
        let display = match value {
            None => "true".into(),
            Some(v @ ("true" | "false")) if switches.contains(&key) => v.into(),
            Some(v) => super::config::invalid_display(key, v),
        };
        eprintln!("{prefix} {key}={display} set in command line options");
        eprintln!("{prefix} Must be {reason}");
    }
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

pub(super) fn runtime_context<'a>(
    node_version: &'a str,
    env: &mut BTreeMap<String, String>,
) -> modpkg_config::Runtime<'a> {
    let host = modpkg_npm_install_checks::Environment::current();
    let ci_name = crate::utils::ci_info::current().name;
    if ci_name.is_some() && std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| !v.is_empty()) {
        for key in ["GITHUB_ACTIONS", "GITHUB_SERVER_URL", "RUNNER_ENVIRONMENT"] {
            if let Ok(value) = std::env::var(key) {
                env.insert(key.into(), value);
            }
        }
    }
    modpkg_config::Runtime {
        node_version,
        npm_version: NPM_VERSION,
        platform: host.os,
        arch: host.cpu,
        ci_name,
    }
}

/// The native command has no launcher to supply process.version. Cache
/// the default child value separately for workspace and root invocations.
pub(super) fn native_user_agent<const WORKSPACE: bool>() -> Option<&'static str> {
    use std::sync::OnceLock;
    static ROOT: OnceLock<Option<String>> = OnceLock::new();
    static MEMBER: OnceLock<Option<String>> = OnceLock::new();
    let cache = if WORKSPACE { &MEMBER } else { &ROOT };
    cache
        .get_or_init(|| {
            let version = format!("v{}", super::run_script::engines::node_runtime()?);
            let mut env = BTreeMap::new();
            let runtime = runtime_context(&version, &mut env);
            Config::default().set_script_runtime(&mut env, runtime, WORKSPACE);
            env.remove("npm_config_user_agent")
        })
        .as_deref()
}

// npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
// "user-agent": obj.workspace.length counts a supplied empty element.
#[test]
fn script_user_agent_uses_the_workspace_list_length() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = root.to_string_lossy().into_owned();
    let mut env = BTreeMap::new();
    env.insert("HOME".into(), home.clone());
    env.insert("USERPROFILE".into(), home);
    let mut cli = BTreeMap::from([("user-agent".into(), "scope/{workspaces}".into())]);
    for (filter, selected, expected) in [
        (None, false, "scope/false"),
        (None, true, "scope/true"),
        (Some(""), false, "scope/true"),
        (Some("app"), false, "scope/true"),
    ] {
        if let Some(value) = filter {
            cli.insert("workspace".into(), value.into());
        }
        let cfg = Config::load_from(root, &env, &cli, None).unwrap();
        let child = build_script_env(&cfg, root, "run", selected, Some("v24.4.0"));
        assert_eq!(child["npm_config_user_agent"], expected);
    }
}

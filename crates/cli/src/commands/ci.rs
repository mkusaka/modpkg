//! Initial frozen install path for npm/cli lib/commands/ci.js.
mod archive_warnings;
#[cfg(unix)]
mod interrupt;
#[cfg(windows)]
#[path = "ci/interrupt_windows.rs"]
mod interrupt;
use crate::utils::exit_handler::ExitHandler;
use crate::utils::validate_lockfile::extension_state;
use modpkg_arborist::{Arborist, Error};
use modpkg_config::typed_field::{js_space, max_sockets};
use std::{collections::BTreeMap, path::Path};
// Split separate operands before collecting package specifications. Both
// install strategies and ci must agree about which flags consume a value.
pub(super) fn takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "--save-prefix"
            | "--access"
            | "--audit-level"
            | "--lockfile-version"
            | "--extension-file"
            | "--userconfig"
            | "--globalconfig"
            | "--loglevel"
            | "--logs-max"
            | "--os"
            | "--cpu"
            | "--libc"
            | "--tag"
            | "--scope"
            | "--init-version"
            | "--init-license"
            | "--init-type"
            | "--user-agent"
            | "--pack-destination"
            | "--depth"
            | "--script-shell"
            | "--node-gyp"
            | "--install-strategy"
            | "--fetch-timeout"
            | "--fetch-retries"
            | "--fetch-retry-factor"
            | "--fetch-retry-mintimeout"
            | "--fetch-retry-maxtimeout"
            | "--cafile"
            | "--proxy"
            | "--https-proxy"
            | "--noproxy"
            | "--cache-min"
            | "--cache-max"
            | "--maxsockets"
            | "--allow-remote"
            | "--allow-git"
            | "--allow-directory"
            | "--allow-file"
            | "--allow-scripts"
            | "--only"
            | "--also"
            | "--omit"
            | "--include"
            | "--cache"
            | "--registry"
            | "--replace-registry-host"
            | "--min-release-age"
            | "--min-release-age-exclude"
            | "--before"
    )
}

// workspaces/config/lib/definitions/definitions.js flattens the loaded
// value with parseInt(v, 10). Arborist accepts only null or versions 1–3.
// TypedOptions already removed invalid CLI choices.
pub(super) fn lockfile_version(cfg: &modpkg_config::Config) -> Result<Option<u64>, String> {
    let Some(value) = cfg.get("lockfile-version").filter(|v| *v != "null") else {
        return Ok(None);
    };
    let raw = value.trim_matches(js_space);
    let digits = raw.trim_start_matches(['+', '-']);
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    let prefix = &raw[..raw.len() - digits.len() + end];
    let number = prefix.parse::<i64>().ok();
    if let Some(version @ 1..=3) = number {
        return Ok(Some(version as u64));
    }
    let display = if cfg.interpolated("lockfile-version") {
        "(protected)".to_owned()
    } else if matches!(raw, "false" | "") {
        raw.to_owned()
    } else {
        number.map_or_else(|| "NaN".into(), |value| value.to_string())
    };
    Err(format!("Invalid lockfileVersion config: {display}"))
}

pub fn config(args: &[String]) -> Result<modpkg_config::Config, String> {
    config_at(args, Path::new("."))
}

pub(super) fn config_at(args: &[String], root: &Path) -> Result<modpkg_config::Config, String> {
    config_for_install(args, root, BTreeMap::new(), true)
}

// init.js invokes update-workspaces.js directly, without dispatching a
// second command. Revalidate the effective config but only warn once.
pub(super) fn workspace_update_config(
    args: &[String],
    root: &Path,
) -> Result<modpkg_config::Config, String> {
    config_for_install(args, root, BTreeMap::new(), false)
}

fn config_for_install(
    args: &[String],
    root: &Path,
    cli: BTreeMap<String, String>,
    report_unknown: bool,
) -> Result<modpkg_config::Config, String> {
    let cfg = load_flags(args, root, cli, report_unknown)?;
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        super::config::report_dependency_sources(&cfg);
    }
    Ok(cfg)
}

pub(super) fn global_config(
    args: &[String],
    prefix: Option<&str>,
    mut cli: BTreeMap<String, String>,
) -> Result<modpkg_config::Config, String> {
    if let Some(path) = prefix {
        cli.insert("prefix".into(), path.to_owned());
    }
    config_for_install(args, Path::new("."), cli, true)
}

pub(super) fn config_from_flags(
    args: &[String],
    root: &Path,
    cli: BTreeMap<String, String>,
) -> Result<modpkg_config::Config, String> {
    load_flags(args, root, cli, true)
}

fn load_flags(
    args: &[String],
    root: &Path,
    mut cli: BTreeMap<String, String>,
    report_unknown: bool,
) -> Result<modpkg_config::Config, String> {
    let mut unknown = vec![];
    let mut typed = super::script_env::TypedOptions::default();
    let mut save_flag = None;
    let mut strategy_aliases = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if let Some((name, _)) = super::install::checked_save_type(key, &mut save_flag)? {
            let enabled = (value != Some("false")) != key.starts_with("--no-");
            cli.insert(name.into(), enabled.to_string());
            continue;
        }
        let key = match key {
            "-p" => "--parseable",
            "-c" => "--call",
            "-m" => "--message",
            "-l" => "--long",
            "-y" => "--yes",
            "-n" | "--no" => "--no-yes",
            "-S" => "--save",
            "-E" => "--save-exact",
            "-B" => "--save-bundle",
            _ => key,
        };
        if key == "--package" {
            let list = cli.entry("package".into()).or_default();
            if !list.is_empty() {
                list.push_str("\n\n");
            }
            list.push_str(value.unwrap_or("true"));
            continue;
        }
        if key == "--call" || crate::utils::cmd_list::version_operand(key) {
            cli.insert(key[2..].into(), value.unwrap_or_default().into());
            continue;
        }
        if key == "--depth" {
            let raw = value.or_else(|| iter.next().map(String::as_str));
            let depth = match raw.map(|v| v.trim_matches(js_space)) {
                None => "1",
                Some("") => "0",
                Some("false") => "null",
                Some(raw) => raw,
            };
            typed.record("depth", Some(depth));
            continue;
        }
        if crate::utils::cmd_list::reset_install_choice(arg) {
            typed.record(&arg[5..], Some("null"));
            continue;
        }
        if crate::utils::cmd_list::install_choice(key) {
            let choice = value.or_else(|| iter.next().map(String::as_str));
            typed.record(&key[2..], choice);
            continue;
        }
        if arg == "--no-extension-file" {
            cli.insert("extension-file".into(), "null".into());
            continue;
        }
        if arg == "--no-script-shell" {
            cli.insert("script-shell".into(), "null".into());
            continue;
        }
        if matches!(arg.as_str(), "-s" | "--silent") {
            cli.insert("loglevel".into(), "silent".into());
            continue;
        }
        if arg == "-f" {
            cli.insert("force".into(), "true".into());
            continue;
        }
        if arg == "--global=false" {
            cli.insert("global".into(), "false".into());
            continue;
        }
        if arg == "--no-fund" {
            cli.insert("fund".into(), "false".into());
            continue;
        }
        if matches!(arg.as_str(), "--color=always" | "--no-color=always") {
            cli.insert("color".into(), "always".into());
            continue;
        }
        if let Some(flag) = key.strip_prefix("--") {
            let positive = flag.strip_prefix("no-").unwrap_or(flag);
            if matches!(
                positive,
                "legacy-peer-deps"
                    | "allow-same-version"
                    | "commit-hooks"
                    | "git-tag-version"
                    | "sign-git-commit"
                    | "sign-git-tag"
                    | "legacy-bundling"
                    | "global-style"
                    | "strict-peer-deps"
                    | "strict-npmrc"
                    | "dry-run"
                    | "json"
                    | "long"
                    | "all"
                    | "parseable"
                    | "color"
                    | "progress"
                    | "unicode"
                    | "yes"
                    | "strict-allow-scripts"
                    | "package-lock"
                    | "package-lock-only"
                    | "save"
                    | "save-exact"
                    | "save-bundle"
                    | "allow-unused-patches"
                    | "ignore-patch-failures"
                    | "dangerously-allow-all-scripts"
                    | "format-package-lock"
                    | "omit-lockfile-registry-resolved"
                    | "description"
                    | "diff-ignore-all-space"
                    | "diff-name-only"
                    | "diff-no-prefix"
                    | "diff-text"
                    | "link"
                    | "bin-links"
                    | "rebuild-bundle"
                    | "install-links"
                    | "foreground-scripts"
                    | "timing"
                    | "workspaces-update"
                    | "update-notifier"
                    | "engine-strict"
                    | "force"
                    | "ignore-scripts"
                    | "if-present"
                    | "init-private"
                    | "offline"
                    | "prefer-dedupe"
                    | "prefer-offline"
                    | "prefer-online"
                    | "dev"
                    | "production"
                    | "optional"
                    | "fund"
                    | "audit"
            ) {
                if value == Some("null") && matches!(positive, "production" | "optional" | "yes") {
                    cli.insert(positive.into(), "null".into());
                    continue;
                }
                let value = match value {
                    None | Some("true") => true,
                    Some("false") => false,
                    _ => return Err(format!("EUSAGE: invalid boolean for {key}")),
                };
                if matches!(positive, "global-style" | "legacy-bundling") {
                    strategy_aliases.push(positive);
                }
                cli.insert(positive.into(), (value == (positive == flag)).to_string());
                continue;
            }
        }
        let value = match key {
            "--script-shell" | "--os" | "--cpu" | "--libc" => {
                match value.or_else(|| iter.next().map(String::as_str)) {
                    Some("false") => "null",
                    Some(value) => value,
                    None => return Err("EUSAGE: missing value".into()),
                }
            }
            flag if crate::utils::cmd_list::template_operand(flag) => value
                .or_else(|| iter.next().map(String::as_str))
                .unwrap_or_default()
                .trim_matches(js_space),
            "--save-prefix" | "--scope" | "--tag" | "--user-agent" | "--pack-destination" => value
                .or_else(|| iter.next().map(String::as_str))
                .ok_or("EUSAGE: missing value")?,
            "--location" if value == Some("user") => "user",
            "--location" if value == Some("project") => "project",
            _ if takes_value(key) => value
                .or_else(|| iter.next().map(String::as_str))
                .filter(|v| !v.is_empty())
                .ok_or("EUSAGE: missing value")?,
            _ if key.starts_with("--") => {
                unknown.push(&key[2..]);
                continue;
            }
            _ => return Err(format!("EUSAGE: unsupported ci argument {arg}")),
        };
        let key = &key[2..];
        if modpkg_config::Config::script_number(key)
            || matches!(key, "before" | "min-release-age" | "init-version")
        {
            typed.record(key, Some(value));
        } else if matches!(key, "min-release-age-exclude" | "allow-scripts") {
            let list = cli.entry(key.to_string()).or_default();
            if !list.is_empty() {
                list.push(',');
            }
            list.push_str(value);
        } else {
            cli.insert(key.to_owned(), value.to_owned());
        }
    }
    let invalid = typed.apply(&mut cli);
    let mut cfg = modpkg_config::Config::load_with_cli_order(root, &cli, &strategy_aliases)
        .map_err(|e| {
            let message = e.to_string();
            if e.kind() == std::io::ErrorKind::InvalidInput
                && message.starts_with("--")
                && message.contains(" cannot be provided when using --")
            {
                format!("Exit prior to config file resolving\ncause\n{message}")
            } else {
                message
            }
        })?;
    super::install::validate_save_types(&cfg, save_flag)?;
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        super::script_env::report_invalid(&cfg, invalid);
    }
    cfg.arborist_defaults(root.join("package.json").is_file(), |msg| {
        eprintln!("mod warn {msg}");
    });
    crate::base_cmd::validate_cli(&cfg, &unknown, |message| {
        if report_unknown {
            eprintln!("mod warn {message}");
        }
    })?;
    if !matches!(
        cfg.get("allow-directory"),
        None | Some("all" | "root" | "none")
    ) {
        return Err("EUSAGE: --allow-directory expects all, root or none".into());
    }
    strategy(&cfg)?;
    Ok(cfg)
}
pub(super) fn strategy(
    cfg: &modpkg_config::Config,
) -> Result<modpkg_arborist::InstallStrategy, String> {
    use modpkg_config::Source::{Builtin, Cli, Default, Environment, Global, Project, User};

    // npm derives installStrategy while flattening each layer, after
    // constructing the lifecycle environment. A false alias does not
    // reset a strategy selected by an earlier layer.
    for source in [Cli, Environment, Project, User, Global, Builtin, Default] {
        let last = |key| cfg.get_all_at(source, key).last().map(String::as_str);
        let strategy = cfg
            .install_strategy_alias(source)
            .or_else(|| last("install-strategy"));
        if let Some(value) = strategy {
            return value.parse().map_err(|e: Error| e.to_string());
        }
    }
    "hoisted".parse().map_err(|e: Error| e.to_string())
}

// npm/cli 7acc3775 node_modules/npm-install-checks/lib/index.js
// checkPlatform falls back to currentEnv for falsy overrides.
#[test]
fn platform_choice_resets_prefer_the_host_over_project_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let settings = "os=other-os\ncpu=other-cpu\nlibc=other-libc\n";
    std::fs::write(root.join(".npmrc"), settings).unwrap();
    let host = modpkg_npm_install_checks::Environment::current();
    for flags in [
        ["--os=null", "--cpu=false", "--libc="],
        ["--os=", "--cpu=null", "--libc=false"],
    ] {
        let args = flags.map(String::from);
        let cfg = config_at(&args, root).unwrap();
        let actual = options(&cfg, false).platform.unwrap();
        assert_eq!(actual.os, host.os);
        assert_eq!(actual.cpu, host.cpu);
        assert_eq!(actual.libc, host.libc);
    }
}

#[test]
fn strategy_aliases_flatten_in_layer_order_without_exporting_an_explicit_strategy() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::write(root.join(".npmrc"), "install-strategy=hoisted\n").unwrap();
    for (flags, expected) in [
        (&["--legacy-bundling=true"][..], "nested"),
        (&["--global-style=true"], "shallow"),
        (&["--no-global-style=false"], "shallow"),
        (&["--legacy-bundling", "--no-legacy-bundling"], "hoisted"),
        (&["--global-style", "--legacy-bundling"], "nested"),
        (&["--legacy-bundling", "--global-style"], "shallow"),
    ] {
        let args: Vec<_> = flags.iter().map(|s| (*s).to_owned()).collect();
        let cfg = config_at(&args, root).unwrap();
        assert_eq!(cfg.get("install-strategy"), Some("hoisted"));
        assert_eq!(cfg.flat_at(0)["installStrategy"], expected);
        if flags.len() == 2 && flags[1] != "--no-legacy-bundling" {
            assert_eq!(cfg.get("global-style"), Some("true"));
            assert_eq!(cfg.get("legacy-bundling"), Some("true"));
        }
        assert_eq!(
            strategy(&cfg).unwrap(),
            expected
                .parse::<modpkg_arborist::InstallStrategy>()
                .unwrap()
        );
    }
}

// npm/cli lib/commands/ci.js reports a failed virtual tree load as a
// command usage error before removing anything from node_modules.
pub(crate) fn missing_lock_error() -> String {
    super::help::usage_error(
        "ci",
        "The `mod ci` command can only install with an existing\npackage-lock.json with lockfileVersion >= 1. Run an install with npm@5\nor later to generate a package-lock.json file, then try again.",
    )
}

pub(crate) fn stale_lock_error(errors: &[String]) -> String {
    let detail = errors.join("\n");
    super::help::usage_error(
        "ci",
        &format!(
            "`mod ci` can only install packages when your package.json and package-lock.json are in sync. Please update your lock file with `mod install` before continuing.\n\n{detail}"
        ),
    )
}

pub fn ci(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    ci_with_config(clean_options(args), "ci", None, exit).map(drop)
}

// CI.exec() takes no positional arguments. Neither the install nor the
// composite test receives options from the literal tail.
pub(super) fn clean_options(args: &[String]) -> &[String] {
    args.split(|arg| arg == "--").next().unwrap_or_default()
}

pub(super) const GLOBAL_ERROR: &str = "ECIGLOBAL: `mod ci` does not work for global packages";

fn ci_config_checks(cfg: &modpkg_config::Config) -> Result<(), String> {
    // npm checks the CLI source, even for negated or explicit false values,
    // in a fixed order. An option's operand is not a separate patch flag.
    for flag in ["allow-unused-patches", "ignore-patch-failures"] {
        if cfg.source(flag) == Some(modpkg_config::Source::Cli) {
            return Err(format!(
                "ECIPATCHFLAG: The --{flag} flag is not allowed with `mod ci`."
            ));
        }
    }
    // CI.exec resolves the project policy before constructing Arborist,
    // even for an absent prefix or when --ignore-scripts is in effect.
    crate::utils::resolve_allow_scripts::check_project(cfg)?;
    lockfile_version(cfg)?;
    Ok(())
}

pub(super) fn ci_with_config(
    args: &[String],
    script_command: &str,
    history: Option<&super::run_script::NoticeHistory>,
    exit: &mut ExitHandler,
) -> Result<modpkg_config::Config, String> {
    // Ordinary and composite clean installs reject global mode before reify.
    if crate::utils::cmd_list::global_requested(args) {
        super::global::configure_rejection(args, exit)?;
        return Err(GLOBAL_ERROR.into());
    }
    // Resolve command-level errors before probing the lockfile, including
    // for an absent --prefix. Never load the caller's project in its place.
    let missing = crate::utils::cmd_list::missing_project_prefix();
    let mut selection = if let Some(path) = missing {
        super::workspaces::select_at(args, false, path.to_owned(), path)?
    } else {
        super::workspaces::select_implicit(args)?
    };
    // Keep separate operands of typed options, but never resolve bare
    // package names or forward them to test as script arguments.
    let mut operand = false;
    selection.args.retain(|arg| {
        if std::mem::take(&mut operand) {
            return true;
        }
        operand = takes_value(arg);
        arg.starts_with('-') && arg != "-"
    });
    let ignored_config = selection.ignored_config();
    if missing.is_none() {
        selection.enter_install_root()?;
    }
    let cfg = if let Some(root) = missing {
        config_at(&selection.args, root)?
    } else {
        config(&selection.args)?
    };
    exit.configure_output(&cfg);
    super::workspaces::report_ignored_config(&cfg, ignored_config);
    crate::base_cmd::warn_force(&cfg);
    super::script_env::report_legacy(&cfg, &selection.args);
    // Environment and npmrc layers can select global mode without any CLI
    // switch. Never clean a local node_modules tree for a global invocation.
    if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
        return Err(GLOBAL_ERROR.into());
    }
    if let Err(error) = ci_config_checks(&cfg) {
        // npm.js checks devEngines before CI.exec. Read the owner here only
        // on failure, otherwise reuse the normal reify_selected check.
        if missing.is_none()
            && let Ok(pkg) = modpkg_package_json::PackageJson::load(Path::new("."))
        {
            super::run_script::check_script_developer(&pkg.content, &cfg, script_command)?;
        }
        return Err(error);
    }
    if missing.is_some() {
        return Err(missing_lock_error());
    }
    let scope = selection.effective_scope(args, &cfg)?;
    reify_selected(
        &cfg,
        None,
        RootScripts::Reify(history),
        false,
        script_command,
        Some(scope),
        None,
    )
    .map(|_| cfg)
}
/// Return the effective URL alongside the bytes for the npm cache index.
pub(super) fn registry_download(
    cfg: &modpkg_config::Config,
    name: &str,
    url: &str,
    sri: &str,
) -> std::io::Result<(String, Vec<u8>)> {
    modpkg_pacote::remote::registry_download(cfg, cfg.registry_for(name), url, sri)
}
pub(super) fn archive_error(error: std::io::Error) -> Error {
    let code = modpkg_pacote::archive_error_code(&error);
    Error::new(code, error.to_string())
}

pub(super) fn blocked_file(cfg: &modpkg_config::Config) -> Error {
    Error::new(
        "EALLOWFILE",
        if cfg.get("allow-file") == Some("root") {
            r#"Fetching non-root packages of type "file" have been disabled"#
        } else {
            r#"Fetching packages of type "file" have been disabled"#
        },
    )
}

pub(super) fn extract_node(
    cfg: &modpkg_config::Config,
    root: &serde_json::Value,
    node: &modpkg_arborist::Node,
    dest: &Path,
) -> Result<(), Error> {
    extract_with_cache(cfg, root, node, dest, None, &Arborist::new(".")).map(drop)
}

// Git tracks files that npm excludes. Apply the same native packlist and
// portable tar writer as pack, without authorizing any lifecycle hooks.
fn pack_directory(dir: &Path) -> std::io::Result<Vec<u8>> {
    modpkg_libnpmpack::Package::archive_for_install(dir, None)
}

fn extract_with_cache(
    cfg: &modpkg_config::Config,
    root: &serde_json::Value,
    node: &modpkg_arborist::Node,
    dest: &Path,
    cache: Option<&modpkg_pacote::extracted::ExtractionCache>,
    directories: &Arborist,
) -> Result<Vec<modpkg_pacote::ArchiveConflict>, Error> {
    let unpack = |content, pin: &str| {
        modpkg_pacote::extracted::extract_verified_with_conflicts(content, pin, dest, cache)
            .map_err(archive_error)
    };
    // Derive the registry from a validated incoming edge. A missing URL
    // never authorizes replacing a digest already pinned in the lock.
    if node.package.get("resolved").is_none() {
        let [name] = node.registry_names.as_slice() else {
            return Err(Error::new(
                "ERESOLVED",
                "Expected a single trusted registry identity",
            ));
        };
        let version = node
            .version
            .as_deref()
            .ok_or_else(|| Error::new("ERESOLVED", &node.name))?;
        let locked = node.package.get("integrity");
        if let Some(sri) = locked {
            let pin = sri.as_str().ok_or_else(|| Error::new("EINTEGRITY", name))?;
            let key =
                modpkg_ssri::Integrity::parse(pin).map_err(|_| Error::new("EINTEGRITY", name))?;
            // npm's content cache can contain a verified tarball without
            // any corresponding packument. This also supports offline ci.
            match modpkg_cacache::read_verified_archive(&cfg.cache(), &key) {
                Ok(content) => return unpack(content, pin),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData && !cfg.offline() => {}
                Err(e) => return Err(Error::new("EFETCH", e.to_string())),
            }
        }
        let pkg = modpkg_pacote::registry::manifest(cfg, name, version)
            .map_err(|e| Error::new("EFETCH", e))?;
        if pkg["name"] != *name || pkg["version"] != version {
            return Err(Error::new("EMANIFESTMISMATCH", &node.name));
        }
        let mut hydrated = node.clone();
        hydrated.package["resolved"] = pkg["resolved"].clone();
        if locked.is_none() {
            hydrated.package["integrity"] = pkg["integrity"].clone();
            let registry = cfg.registry_for(name);
            let replacement = cfg.get("replace-registry-host").unwrap_or("npmjs");
            // Preserve the identity selected by the incoming registry edge,
            // even when the physical node is an alias.
            return hydrated
                .dispatch_extraction(
                    registry,
                    replacement,
                    |message| eprintln!("mod warn reify {message}"),
                    |_, url| {
                        if !modpkg_npm_registry_fetch::in_registry(registry, url) {
                            return extract_with_cache(
                                cfg,
                                root,
                                &hydrated,
                                dest,
                                cache,
                                directories,
                            );
                        }
                        let sri = pkg["integrity"]
                            .as_str()
                            .ok_or_else(|| Error::new("EINTEGRITY", name))?;
                        let content = modpkg_pacote::remote::verified_version(cfg, url, sri)
                            .map_err(|e| Error::new("EFETCH", format!("{name}: {e}")))?;
                        unpack(content, sri)
                    },
                )
                .unwrap_or_else(|| Err(Error::new("ERESOLVED", name)));
        }
        return extract_with_cache(cfg, root, &hydrated, dest, cache, directories);
    }
    let url = node.package["resolved"]
        .as_str()
        .ok_or_else(|| Error::new("ERESOLVED", &node.name))?;
    if cfg.get("install-links") == Some("true")
        && url.starts_with("file:")
        && !modpkg_pacote::file::archive_suffix(url)
    {
        // Revalidate the declared source after root lifecycle hooks. Never
        // pack an arbitrary directory supplied only by lockfile metadata.
        let declared = [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ]
        .iter()
        .filter_map(|key| root[*key][&node.name].as_str())
        .find(|spec| spec.starts_with("file:") || spec.starts_with("./"))
        .ok_or_else(|| Error::new("EINVALIDLOCATION", &node.name))?;
        let (source, _) = directories.local_package(declared)?;
        if url.strip_prefix("file:") != Some(source.as_str())
            || node.location != format!("node_modules/{}", node.name)
        {
            return Err(Error::new("EINVALIDLOCATION", url));
        }
        let data =
            modpkg_libnpmpack::Package::archive_for_install(Path::new(&source), Some(&node.name))
                .map_err(|e| Error::new("EPACK", e.to_string()))?;
        return modpkg_pacote::extract_with_conflicts(&data, dest).map_err(archive_error);
    }
    let workspace = node
        .workspace_source()
        .and_then(|s| modpkg_npm_package_arg::resolve(Some(&node.name), s, Path::new(".")).ok());
    if url.starts_with("git+") {
        if !matches!(cfg.get("allow-git"), Some("root" | "all")) {
            return Err(Error::new("EALLOWGIT", &node.name));
        }
        let declared = ["dependencies", "devDependencies", "optionalDependencies"]
            .iter()
            .filter_map(|k| root[*k][&node.name].as_str())
            .any(|s| {
                modpkg_npm_package_arg::resolve(Some(&node.name), s, Path::new("."))
                    .is_ok_and(|spec| modpkg_pacote::git::matches_origin(&spec, url))
            });
        if !(declared && node.location == format!("node_modules/{}", node.name))
            && !workspace
                .as_ref()
                .is_some_and(|s| modpkg_pacote::git::matches_origin(s, url))
        {
            return Err(Error::new(
                "EALLOWGIT",
                "Only directly declared Git sources are supported",
            ));
        }
        let data = modpkg_pacote::git::tarball_with_pack(cfg, url, pack_directory)
            .map_err(|e| Error::new("EGITCHECKOUT", e.to_string()))?;
        return modpkg_pacote::extract_with_conflicts(&data, dest).map_err(archive_error);
    }
    let sri = node.package["integrity"]
        .as_str()
        .ok_or_else(|| Error::new("EINTEGRITY", &node.name))?;
    let remote = ["dependencies", "devDependencies", "optionalDependencies"]
        .iter()
        .filter_map(|k| root[*k][&node.name].as_str())
        .filter_map(|s| modpkg_npm_package_arg::resolve(Some(&node.name), s, Path::new(".")).ok())
        .find(|spec| spec.kind == modpkg_npm_package_arg::Kind::Remote);
    let data = if let Some(spec) = workspace
        .filter(|s| s.kind == modpkg_npm_package_arg::Kind::Remote)
        .or_else(|| remote.filter(|_| node.location == format!("node_modules/{}", node.name)))
    {
        if !modpkg_pacote::remote::matches_origin(&spec, url) {
            return Err(Error::new("EALLOWREMOTE", "Remote source mismatch"));
        }
        if !matches!(cfg.get("allow-remote"), Some("root" | "all")) {
            return Err(Error::new(
                "EALLOWREMOTE",
                "Direct remote dependencies are disabled",
            ));
        }
        modpkg_pacote::remote::verified_remote(cfg, url, sri)
    } else if url.starts_with("file:") {
        if cfg.get("allow-file") == Some("none")
            || (cfg.get("allow-file").unwrap_or("all") != "all"
                && !node.edges_in.iter().any(|(from, _)| from.is_empty()))
        {
            return Err(blocked_file(cfg));
        }
        let bytes = modpkg_pacote::file::tarball(Path::new("."), url, sri)
            .map_err(|e| Error::new("EFETCH", format!("{}: {e}", node.name)))?;
        return modpkg_pacote::file::extract_with_conflicts(&bytes, dest).map_err(archive_error);
    } else {
        let registry = shared_registry(cfg, &node.registry_names)?;
        modpkg_pacote::remote::verified_registry(cfg, registry, url, sri)
    }
    .map_err(|e| Error::new("EFETCH", format!("{}: {e}", node.name)))?;
    unpack(data, sri)
}

// Keep custom shell diagnostics limited to explicit, non-interpolated
// CLI arguments. A project or environment value may contain sensitive data.
pub(super) fn owner_script_arborist(cfg: &modpkg_config::Config, project: &Path) -> Arborist {
    let mut arb = Arborist::new(project).with_cli_root_scripts(super::run_script::owner_diagnostic);
    if cfg.source("script-shell") == Some(modpkg_config::Source::Cli)
        && !cfg.interpolated("script-shell")
    {
        arb = arb.with_missing_root_shell(|shell, root| {
            let absolute = std::path::absolute(root);
            let cwd = absolute.as_deref().unwrap_or(root);
            crate::utils::error_message::missing_shell(shell, cwd)
                .trim_start_matches("ENOENT: ")
                .to_owned()
        });
    }
    arb
}

pub(super) fn script_arborist_with_history(
    cfg: &modpkg_config::Config,
    command: &str,
    history: Option<&super::run_script::NoticeHistory>,
) -> Result<Arborist, String> {
    script_arborist_for_selection(cfg, command, history, false)
}

pub(super) fn script_arborist_for_selection(
    cfg: &modpkg_config::Config,
    command: &str,
    history: Option<&super::run_script::NoticeHistory>,
    selected: bool,
) -> Result<Arborist, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let custom_user_agent = cfg
        .source("user-agent")
        .is_some_and(|source| source != modpkg_config::Source::Default);
    // Workspaces selected by the CLI or cwd have already been removed
    // from the config arguments. Preserve them for {workspaces} expansion.
    let render = custom_user_agent || (selected && cfg.launcher_node().is_some());
    let env = if render && cfg.get("ignore-scripts") != Some("true") {
        super::script_env::script_env_for_selection(cfg, &cwd, command, selected)
    } else {
        super::script_env::script_env(cfg, &cwd, command)
    };
    let shell = cfg.script_shell().map(Into::into);
    let bypass = cfg.source("dangerously-allow-all-scripts") == Some(modpkg_config::Source::Cli)
        && cfg.get("dangerously-allow-all-scripts") == Some("true");
    use crate::utils::resolve_allow_scripts::{Mode, patch_policy, policy};
    let scripts = if command == "patch" {
        patch_policy(cfg, &cwd)?
    } else {
        policy(cfg, &cwd, Mode::Project)?
    };
    let mut arb = owner_script_arborist(cfg, Path::new("."));
    if !custom_user_agent
        && cfg.launcher_node().is_none()
        && cfg.get("ignore-scripts") != Some("true")
    {
        let workspace = selected
            || cfg.get("workspaces") == Some("true")
            || cfg.get_all("workspace").iter().any(|v| !v.is_empty());
        arb = arb.with_script_user_agent(if workspace {
            super::script_env::native_user_agent::<true>
        } else {
            super::script_env::native_user_agent::<false>
        });
    }
    if !matches!(cfg.get("loglevel"), Some("silent" | "error" | "warn"))
        && cfg.get("ignore-scripts") != Some("true")
        && matches!(
            command,
            "install" | "ci" | "install-test" | "install-ci-test"
        )
    {
        arb = arb.with_root_script_notices(super::run_script::owner_notices(cfg, history.cloned()));
    }
    Ok(arb
        .with_script_policy(scripts)
        .with_allow_unused_patches(
            modpkg_cli::cli_only_flag::patch_relax_opts(cfg).allow_unused_patches == Some(true),
        )
        .with_allow_all_scripts(bypass)
        .with_rebuild_bundle(cfg.get("rebuild-bundle") != Some("false"))
        .with_script_options(env, shell, cfg.get("foreground-scripts") == Some("true")))
}

pub fn reify_quiet(
    cfg: &modpkg_config::Config,
    ideal: Option<modpkg_arborist::Tree>,
    run_root_scripts: bool,
    quiet: bool,
    command: &str,
) -> Result<(), String> {
    let hooks = if run_root_scripts {
        RootScripts::Reify(None)
    } else {
        RootScripts::Disabled
    };
    reify_selected(cfg, ideal, hooks, quiet, command, None, None).map(drop)
}

// npm emits the warning after a successful extraction. Never print control
// characters from registry metadata or warn for an unchanged package.
fn warn_if_deprecated(node: &modpkg_arborist::Node) {
    let message = match &node.package["deprecated"] {
        serde_json::Value::String(text) if !text.is_empty() => text.as_str(),
        serde_json::Value::Bool(true) => "true",
        _ => return,
    };
    let mut line = format!("{}@{}: {message}", node.package_name(), node.version());
    line.retain(|c| !c.is_control());
    let clean = crate::utils::error_message::redact(&line);
    eprintln!("mod warn deprecated {clean}");
}

#[derive(Default)]
pub(super) struct InstallReport {
    pub stdout: String,
    pub script_warnings: Vec<String>,
}

pub(super) enum RootScripts<'a> {
    Disabled,
    Reify(Option<&'a super::run_script::NoticeHistory>),
    // The install command schedules hooks around resolution and lock publication.
    Install(&'a mut InstallReport),
}

impl RootScripts<'_> {
    fn script_warning(&mut self, message: String) {
        if let Self::Install(buffer) = self {
            buffer.script_warnings.push(message);
        } else {
            eprintln!("mod warn install-scripts {message}");
        }
    }

    // reifyFinish runs after the owner's post hooks. A failed hook must
    // not leave a successful report before the error on stdout.
    fn report(&mut self, line: std::fmt::Arguments<'_>) {
        if let Self::Install(buffer) = self {
            use std::fmt::Write;
            writeln!(buffer.stdout, "{line}").expect("formatting into a string cannot fail");
        } else {
            println!("{line}");
        }
    }
}

// npm's depth traversal visits the last sibling first. json_summary
// already reverses each action list. Walk the same inventory backwards
// only when printing the action lines, without buffering the whole diff.
fn diff_entries(
    tree: &modpkg_arborist::Tree,
    show_diff: bool,
) -> impl Iterator<Item = (&str, &modpkg_arborist::Node)> {
    let mut entries = tree.inventory.iter();
    std::iter::from_fn(move || {
        if show_diff {
            entries.next_back()
        } else {
            entries.next()
        }
    })
}

pub(super) fn reify_selected(
    cfg: &modpkg_config::Config,
    mut ideal: Option<modpkg_arborist::Tree>,
    mut hooks: RootScripts<'_>,
    quiet: bool,
    command: &str,
    scope: Option<super::workspaces::Scope>,
    reference: Option<&modpkg_arborist::shrinkwrap::InstallReference<'_>>,
) -> Result<Option<serde_json::Value>, String> {
    // npm.command stays on the outer command for every lifecycle hook.
    // Cleanup, verification and reporting still use the inner operation.
    let script_command = command;
    let command = match script_command {
        "install-ci-test" => "ci",
        "install-test" => "install",
        other => other,
    };
    let started = std::time::Instant::now();
    let options = options(cfg, matches!(hooks, RootScripts::Reify(_)));
    let root = if let Some(tree) = &ideal {
        tree.root().ok_or("Missing project root")?.package.clone()
    } else {
        use modpkg_package_json::{NO_CONTENT, PackageJson};
        let package = if command == "ci" {
            PackageJson::load_for_normalize(Path::new("."))
        } else {
            PackageJson::load(Path::new("."))
        };
        match package {
            Ok(package) => package.content,
            Err(error) if command == "ci" => {
                // npm checks the virtual root against an empty ideal manifest
                // before workspace cleanup or owner hooks read package.json.
                let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
                let client = Arborist::new(&cwd);
                let locked = client
                    .load_virtual_for_install()
                    .map_err(|e| crate::utils::validate_lockfile::explain(&client, e, cfg))?;
                // loadVirtual can fall back to the locked root for broken
                // JSON. buildIdealTree must still report the parse error.
                if error != NO_CONTENT && !error.starts_with("ENOENT:") {
                    return Err(error);
                }
                if let Some(root) = locked.root().filter(|n| !n.version().is_empty()) {
                    let name = modpkg_arborist::node::detached::folder_name(&cwd)
                        .unwrap_or_else(|| root.name.clone());
                    return Err(stale_lock_error(&[format!(
                        "Invalid: lock file's {name}@{} does not satisfy {name}@",
                        root.version()
                    )]));
                }
                if cfg.get("dry-run") != Some("true") || !options.ignore_scripts {
                    if error == NO_CONTENT {
                        return Err(error);
                    }
                    return Err(crate::utils::error_message::missing_manifest(
                        &cwd.join("package.json"),
                    ));
                }
                // A read-only preview has no owner dependencies or scripts.
                // Do not use package metadata from the lock as a manifest.
                let empty = serde_json::json!({});
                ideal = Some(
                    client
                        .build_ideal_tree_at(empty.clone(), None, &[], |edge| {
                            Err(Error::new("EFETCH", &edge.name))
                        })
                        .map_err(|e| e.to_string())?,
                );
                empty
            }
            Err(error) => return Err(error),
        }
    };
    if command == "ci" {
        // CI.exec calls loadVirtual before buildIdealTree checks ordinary
        // engines. Only probe the lock early if a diagnostic would mask
        // a virtual-tree failure. devEngines still runs before CI.exec.
        if root.get("devEngines").is_some() {
            super::run_script::check_script_developer(&root, cfg, script_command)?;
        } else {
            super::run_script::engines::check_with_precedence(&root, cfg, true, false, || {
                let client = Arborist::new(".");
                client
                    .load_virtual_for_install()
                    .map(drop)
                    .map_err(|e| crate::utils::validate_lockfile::explain(&client, e, cfg))
            })?;
        }
        extension_state(&root, cfg, false)?;
    }
    let cache = modpkg_pacote::extracted::ExtractionCache::default();
    let warn = !quiet && !matches!(cfg.get("loglevel"), Some("silent" | "error"));
    let archive_warnings = archive_warnings::Pending::default();
    let directories = Arborist::new(".").with_ideal_directories(ideal.as_ref());
    let extract = |node: &modpkg_arborist::Node, dest: &Path, reuse: bool| {
        let result = extract_with_cache(
            cfg,
            &root,
            node,
            dest,
            reuse.then_some(&cache),
            &directories,
        );
        if !warn {
            return result.map(drop);
        }
        match result {
            Ok(conflicts) => {
                archive_warnings.record(&node.location, conflicts);
                warn_if_deprecated(node);
                Ok(())
            }
            Err(error) => {
                archive_warnings.record(&node.location, Vec::new());
                Err(error)
            }
        }
    };
    let install_strategy = strategy(cfg)?;
    let history = match hooks {
        RootScripts::Reify(history) => history,
        _ => None,
    };
    let selected = scope.as_ref().is_some_and(|s| s.selects_members());
    let mut arb = script_arborist_for_selection(cfg, script_command, history, selected)?
        .with_ideal_directories(ideal.as_ref())
        .with_install_links(cfg.get("install-links") == Some("true"))
        .with_install_strategy(install_strategy)
        .with_omit_registry_resolved(cfg.get("omit-lockfile-registry-resolved") == Some("true"))
        .with_strict_peer_deps(strict_peers(cfg))
        .with_force_peer_deps(cfg.get("force") == Some("true"))
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"));
    if matches!(hooks, RootScripts::Install(_)) {
        arb = arb.with_linked_owner_rebuild();
    }
    if command == "ci" {
        if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
            let version = lockfile_version(cfg)?;
            arb = arb.with_legacy_warnings(version, warn_legacy_lock);
        }
        arb = arb.with_clean_before_scripts();
    }
    if ideal.is_some() && cfg.get("allow-directory") == Some("none") {
        arb = arb.with_locked_directories(ideal.as_ref());
    } else if ideal.is_some() && cfg.get("allow-directory") == Some("root") {
        arb = arb.with_root_directories(ideal.as_ref());
    }
    let dry = cfg.get("dry-run") == Some("true");
    // npm's packageLockOnly path validates the ideal graph but skips
    // loadActual and diffTrees. Do not report physical actions for it.
    let lock_only = (dry || command == "ci") && cfg.get("package-lock-only") == Some("true");
    let actual = if lock_only {
        None
    } else if dry {
        arb.load_actual_for_diff()
            .map(Some)
            .map_err(|e| e.to_string())?
    } else if ideal.is_some() {
        arb.load_actual_with_reference(reference).ok()
    } else {
        None
    };
    if let Some(scope) = scope.as_ref().filter(|scope| scope.filtered()) {
        let frozen;
        let tree = if let Some(tree) = &ideal {
            tree
        } else {
            frozen = arb.load_virtual_for_install().map_err(|e| {
                if command == "ci" {
                    crate::utils::validate_lockfile::explain(&arb, e, cfg)
                } else {
                    e.to_string()
                }
            })?;
            &frozen
        };
        let linked = install_strategy == modpkg_arborist::InstallStrategy::Linked;
        let omit = if linked {
            options.omit
        } else {
            modpkg_arborist::Flags::default()
        };
        if let Some(paths) = scope.install_dependencies(tree, omit, linked) {
            let mut selected: std::collections::HashSet<String> = tree
                .inventory
                .iter()
                .filter(|(loc, node)| {
                    paths.contains(*loc)
                        || node
                            .target
                            .as_deref()
                            .is_some_and(|target| paths.contains(target))
                })
                .map(|(loc, _)| loc.to_owned())
                .collect();
            // A removed requirement is no longer reachable in the new
            // graph. Include the old closure's vanished locations in the
            // diff, but leave any surviving unselected consumers alone.
            if ideal.is_some()
                && let Some(previous) = &actual
                && let Some(old) = scope.install_dependencies(previous, omit, linked)
            {
                if command == "install" {
                    selected.extend(tree.removed_workspace_packages(previous, &scope.requested));
                }
                selected.extend(
                    old.into_iter()
                        .filter(|loc| tree.inventory.get(loc).is_none())
                        .map(str::to_owned),
                );
            }
            if scope.includes_root() {
                selected.insert(String::new());
            }
            arb = arb.with_frozen_locations(selected);
        }
    }
    if !matches!(hooks, RootScripts::Disabled)
        && command == "install"
        && cfg.get("package-lock") == Some("false")
        && !matches!(cfg.get("allow-directory"), Some("none" | "root"))
        && let Some(current) = &actual
    {
        arb = arb.with_retained_links(current);
    }
    // A project .npmrc must not silently authorize skipping its own patches.
    if command == "install"
        && ideal.is_some()
        && modpkg_cli::cli_only_flag::patch_relax_opts(cfg).ignore_patch_failures == Some(true)
    {
        arb = arb.with_ignore_patch_failures(modpkg_arborist::patched_dependencies::PatchPolicy {
            lockfile_version: lockfile_version(cfg)?,
            omit_registry_resolved: cfg.get("omit-lockfile-registry-resolved") == Some("true"),
        });
    }
    // npm's diff checks executables before reify repairs them. Preserve only
    // missing locations for the summary, even when both versions are equal.
    let mut missing_bins = std::collections::HashSet::new();
    if !dry
        && !quiet
        && install_strategy != modpkg_arborist::InstallStrategy::Linked
        && let (Some(before), Some(after)) = (&actual, &ideal)
    {
        for (loc, node) in after.inventory.iter() {
            if (node.target.is_none() && node.package.get("bin").is_none())
                || before.inventory.get(loc).is_none()
                || arb.outside_selection(loc)
            {
                continue;
            }
            if after
                .bin_paths(node, Path::new("."), false)
                .is_ok_and(|paths| paths.iter().any(|path| !path.exists()))
            {
                missing_bins.insert(loc.to_owned());
            }
        }
    }
    // ci.js normalizes the owner in getWorkspaces before cleaning, or
    // in runRootScript during a preview with lifecycle scripts enabled.
    // Only pay for a separate lock check when it could mask this error.
    if command == "ci"
        && (!dry || !options.ignore_scripts)
        && let Err(error) = modpkg_package_json::PackageJson::validate_bin_declarations(&root)
    {
        arb.preview_frozen_tree(options)
            .map_err(|e| crate::utils::validate_lockfile::explain(&arb, e, cfg))?;
        return Err(error);
    }
    let (mut tree, unchanged) = match (ideal, dry) {
        (Some(t), true) => arb.preview_ideal(&t, options).map(|_| (t, false)),
        (None, true) => arb.preview_frozen_tree(options).map(|t| (t, false)),
        (tree, false) => {
            let limit = cfg
                .get("maxsockets")
                .map(|raw| max_sockets(raw).ok_or("Invalid maxsockets"))
                .transpose()?
                .unwrap_or_else(|| {
                    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
                    if cfg.offline() {
                        cpus.min(4)
                    } else {
                        cpus.saturating_mul(2).clamp(8, 16)
                    }
                });
            #[cfg(any(unix, windows))]
            let _signals = interrupt::Guard::install().map_err(|e| e.to_string())?;
            #[cfg(any(unix, windows))]
            {
                arb = arb.with_reify_checkpoint(|_| interrupt::pending());
            }
            let verified = |node: &modpkg_arborist::Node| {
                let registry = shared_registry(cfg, &node.registry_names).ok()?;
                modpkg_pacote::remote::verified_registry(
                    cfg,
                    registry,
                    node.package["resolved"].as_str()?,
                    node.package["integrity"].as_str()?,
                )
                .ok()
            };
            let fetch = |edge: &modpkg_arborist::Edge| {
                // Arborist only requests verified v1 registry identities and
                // direct file declarations, never a URL taken from the lock.
                if edge.spec.starts_with("file:") || edge.spec.starts_with("./") {
                    if cfg.get("allow-file") == Some("none") || !edge.from.is_empty() {
                        return Err(blocked_file(cfg));
                    }
                    return modpkg_pacote::file::dependency_manifest(
                        Path::new("."),
                        &edge.spec,
                        Some(&edge.name),
                    )
                    .map_err(Error::archive_manifest);
                }
                modpkg_pacote::registry::manifest(cfg, &edge.name, &edge.spec)
                    .map_err(|e| Error::new("EFETCH", e))
            };
            // Avoid walking installed payloads when the command cannot
            // provide offline comparison snapshots.
            if lock_only {
                arb.reify_frozen_lock_only(options, fetch)
                    .map(|tree| (tree, false))
            } else if command == "install" && cfg.offline() && options.ignore_scripts {
                arb.reify_parallel_verified(tree, options, limit, extract, verified, fetch)
            } else {
                arb.reify_parallel_with_reuse(tree, options, limit, extract, fetch)
            }
        }
    }
    .map_err(|e| {
        if command == "ci" {
            if e.code == "ENOTSUP" && remote_denied(cfg, &arb) {
                return "EALLOWREMOTE: tarball outside selected registry".into();
            }
            if e.code == "ENOTSUP"
                && let Err(detail) = extension_state(&root, cfg, true)
            {
                return detail;
            }
            crate::utils::validate_lockfile::explain(&arb, e, cfg)
        } else {
            e.to_string()
        }
    })?;
    if command == "ci" && warn {
        warn_peer_overrides(&tree);
        for warning in tree.workspace_extension_warnings(&arb.path) {
            eprintln!("mod warn {warning}");
        }
    }
    // npm/cli Arborist checks engines and platforms before ci owner
    // scripts, even when packageLockOnly skips the diff. Reuse this
    // result for the preview so each warning is emitted only once.
    let inert = dry
        .then(|| tree.inert(options))
        .transpose()
        .map_err(|e| e.to_string())?;
    if (lock_only || quiet)
        && install_strategy == modpkg_arborist::InstallStrategy::Linked
        && let Some(excluded) = &inert
    {
        tree.isolated_tree_with_options(&arb.path, options, excluded)
            .map_err(|e| e.to_string())?;
    }
    if dry && matches!(command, "install" | "ci") {
        arb.run_root_preinstall(options)
            .and_then(|()| arb.run_root_postinstall(options))
            .map_err(|e| e.to_string())?;
    }
    let corrected = tree.patch_recovery.take().map(|report| {
        if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
            for warning in report.warnings {
                eprintln!("mod warn patch {warning}");
            }
        }
        report.lockfile
    });
    if quiet {
        return Ok(corrected);
    }
    use crate::utils::reify_output;
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        for message in reify_output::workspace::workspace_script_warnings(Some(&tree), &arb.path) {
            hooks.script_warning(message);
        }
    }
    let silent = cfg.get("loglevel") == Some("silent");
    let json = cfg.get("json") == Some("true");
    let show_diff = !json && !silent && (dry || cfg.get("long") == Some("true"));
    use std::io::IsTerminal;
    let color = show_diff && cfg.color_for_tty(std::io::stdout().is_terminal());
    let (add_label, remove_label, change_label) = reify_output::diff::labels(color);
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    archive_warnings.emit(&cwd, &tree);
    let describe = |n: &modpkg_arborist::Node| {
        let mut item = serde_json::json!({"name":n.name});
        if let Some(v) = &n.version {
            item["version"] = v.clone().into();
        }
        item["path"] = serde_json::json!(cwd.join(&n.location));
        item
    };
    let (mut add, mut change, mut remove) = (Vec::new(), Vec::new(), Vec::new());
    let mut added = 0;
    let mut changed = 0;
    let mut removed = 0;
    if !unchanged && !lock_only {
        let _diff = dry.then(modpkg_arborist::timing::start_diff_trees);
        let omitted = |loc: &str| {
            arb.outside_selection(loc)
                || inert
                    .as_ref()
                    .is_some_and(|locations| locations.contains(loc))
        };
        if install_strategy == modpkg_arborist::InstallStrategy::Linked {
            // Store keys include absolute file: paths. Use the same base
            // as the physical reifier, including Windows verbatim prefixes.
            let base = cwd.canonicalize().map_err(|e| e.to_string())?;
            let empty = Default::default();
            let excluded = inert.as_ref().unwrap_or(&empty);
            let (plan, local_keys) = if show_diff || json {
                tree.isolated_diff(&base, options, excluded, show_diff)
            } else {
                tree.isolated_tree_with_options(&base, options, excluded)
                    .map(|plan| (plan, Default::default()))
            }
            .map_err(|e| e.to_string())?;
            // All linked dependencies are root children in npm's isolated
            // diff. Its depth traversal visits links before store packages.
            // Links produce action lines but do not count toward the totals.
            let root_selected = scope
                .as_ref()
                .is_none_or(|s| !s.filtered() || s.includes_root());
            if show_diff {
                let slots: std::collections::HashSet<_> = plan
                    .packages
                    .iter()
                    .filter(|(_, source)| !omitted(source))
                    .filter_map(|(path, _)| path.rsplit_once("/node_modules/").map(|(p, _)| p))
                    .collect();
                for (link, target) in plan.ordered_links().into_iter().rev() {
                    let owner = link.rsplit_once("/node_modules/").map_or("", |(p, _)| p);
                    // Root workspace links occupy their workspace's diff
                    // position, even when a dependency proxy shares the path.
                    if owner.is_empty() && plan.workspaces.contains(target) {
                        continue;
                    }
                    let source = plan.packages.get(target).map_or(target, String::as_str);
                    let selected = if owner.is_empty() {
                        root_selected
                    } else if owner.starts_with("node_modules/.store/") {
                        slots.contains(owner)
                    } else {
                        !omitted(owner)
                    };
                    // A link to another valid store slot must still be
                    // recreated. load_actual records the resolved target.
                    let matched = actual
                        .as_ref()
                        .and_then(|old| old.inventory.get(link))
                        .and_then(|node| node.target.as_deref())
                        == Some(target);
                    if !selected || omitted(source) || matched {
                        continue;
                    }
                    let key = local_keys.get(target).map(String::as_str).or_else(|| {
                        target
                            .strip_prefix("node_modules/.store/")?
                            .split('/')
                            .next()
                    });
                    if let (Some(node), Some(key)) = (tree.inventory.get(source), key) {
                        let version = node.version.as_deref().unwrap_or("undefined");
                        hooks.report(format_args!("{add_label} {key} {version}"));
                    }
                }
            }
            let mut lines = Vec::new();
            for (physical, source) in &plan.packages {
                if omitted(source)
                    || actual
                        .as_ref()
                        .is_some_and(|old| old.inventory.get(physical).is_some())
                {
                    continue;
                }
                let Some(n) = tree.inventory.get(source) else {
                    continue;
                };
                let name = n.package_name();
                if show_diff {
                    lines.push((name, n.version.as_deref().unwrap_or("undefined")));
                }
                added += 1;
                if json {
                    let mut item = describe(n);
                    item["name"] = name.into();
                    item["path"] = serde_json::json!(cwd.join(physical));
                    add.push(item);
                }
            }
            for (name, version) in lines.into_iter().rev() {
                hooks.report(format_args!("{add_label} {name} {version}"));
            }
            // The isolated tree also has one workspace child per member.
            // Undeclared members participate in the diff at a synthetic path
            // but the reifier never materializes those self-links.
            if show_diff {
                for loc in plan.workspaces.iter().rev() {
                    let Some(node) = tree.inventory.get(loc) else {
                        continue;
                    };
                    let name = node.package_name();
                    let Some(edge) = tree.root().and_then(|root| root.edges_out.get(name)) else {
                        continue;
                    };
                    if omitted(loc) || edge.kind != modpkg_arborist::EdgeType::Workspace {
                        continue;
                    }
                    let mut path = format!("node_modules/{name}");
                    let label = if plan.links.get(&path) == Some(loc) {
                        if !root_selected {
                            continue;
                        }
                        local_keys.get(loc).map_or(name, String::as_str)
                    } else {
                        if scope.as_ref().is_some_and(|s| !s.accepts(edge)) {
                            continue;
                        }
                        path = format!("{loc}/{path}");
                        name
                    };
                    if actual
                        .as_ref()
                        .and_then(|old| old.inventory.get(&path))
                        .and_then(|node| node.target.as_ref())
                        != Some(loc)
                    {
                        let version = node.version.as_deref().unwrap_or("undefined");
                        hooks.report(format_args!("{add_label} {label} {version}"));
                    }
                }
            }
            // A linked preview compares only the ideal store slots.
            // npm defers orphan cleanup to its non-dry filesystem sweep.
            if !dry && let Some(old) = actual {
                for (loc, n) in old.inventory.iter() {
                    if n.is_top()
                        || n.target.is_some()
                        || plan.packages.contains_key(loc)
                        || plan.links.contains_key(loc)
                        || arb.outside_selection(loc)
                    {
                        continue;
                    }
                    if show_diff {
                        hooks.report(format_args!(
                            "{remove_label} {} {}",
                            n.name,
                            n.version.as_deref().unwrap_or("undefined")
                        ));
                    }
                    removed += 1;
                    if json {
                        remove.push(describe(n));
                    }
                }
            }
        } else {
            for (loc, n) in diff_entries(&tree, show_diff)
                .filter(|(k, _)| k.starts_with("node_modules/") || k.contains("/node_modules/"))
            {
                if omitted(loc) || tree.is_archive_member(n) {
                    continue;
                }
                match actual
                    .as_ref()
                    .and_then(|before| before.inventory.get(loc).map(|old| (before, old)))
                {
                    None => {
                        if show_diff {
                            hooks.report(format_args!(
                                "{add_label} {} {}",
                                n.name,
                                n.version.as_deref().unwrap_or("undefined")
                            ));
                        }
                        added += 1;
                        if json {
                            add.push(describe(n));
                        }
                    }
                    Some((before, old))
                        if old.version != n.version
                            || old.package_name() != n.package_name()
                            || old.target != n.target
                            || missing_bins.contains(loc)
                            || (dry
                                && modpkg_arborist::FilteredDiff::changes_at(
                                    before, &tree, loc, &cwd,
                                )
                                .map_err(|e| e.to_string())?) =>
                    {
                        if show_diff {
                            hooks.report(format_args!(
                                "{change_label} {} {} => {}",
                                old.name,
                                old.version.as_deref().unwrap_or("undefined"),
                                n.version.as_deref().unwrap_or("undefined")
                            ));
                        }
                        changed += 1;
                        if json {
                            change.push(serde_json::json!({"from":describe(old),"to":describe(n)}));
                        }
                    }
                    _ => {}
                }
            }
            if let Some(old) = actual {
                for (loc, node) in diff_entries(&old, show_diff) {
                    // Unlike ci, a workspace install keeps the existing payload
                    // outside its selection even though it is not reified.
                    if command != "ci" && arb.outside_selection(loc) {
                        continue;
                    }
                    if (loc.starts_with("node_modules/") || loc.contains("/node_modules/"))
                        && (tree.inventory.get(loc).is_none() || omitted(loc))
                    {
                        if show_diff {
                            hooks.report(format_args!(
                                "{remove_label} {} {}",
                                node.name,
                                node.version.as_deref().unwrap_or("undefined")
                            ));
                        }
                        removed += 1;
                        if json {
                            remove.push(describe(node));
                        }
                    }
                }
            }
        }
    }
    // Install advisory reporting is opt-in. A report never changes the
    // success of the install, even at a low audit threshold.
    let requested = command == "install"
        && cfg.source("audit") == Some(modpkg_config::Source::Cli)
        && cfg.get("audit") == Some("true");
    let audit = if !dry && (command == "ci" || requested) {
        super::audit::installation(cfg, &arb, &tree)
    } else {
        None
    };
    let audited = if audit.is_some() {
        tree.inventory.iter().len()
    } else {
        0
    };
    if silent {
        return Ok(corrected);
    }
    // npm/cli reify-finish.js reviews the final inventory even when an
    // unchanged installation reused every package and skipped the build.
    if (dry || lock_only || unchanged) && !options.ignore_scripts && (json || warn) {
        tree.unreviewed_scripts = arb
            .preview_script_details(&tree, options, lock_only)
            .map_err(|e| e.to_string())?;
    }
    let funding = funding_count(cfg, &tree)?;
    if json {
        let mut result = reify_output::json_summary(add, remove, change, audited, funding, audit);
        reify_output::include_scripts(&mut result, &tree.unreviewed_scripts, &cwd);
        hooks.report(format_args!("{result:#}"));
    } else {
        hooks.report(format_args!(
            "{}",
            reify_output::summary(
                added,
                removed,
                changed,
                audited,
                started.elapsed().as_millis()
            )
        ));
        if let Some(message) = reify_output::funding(funding, cfg.get("global") == Some("true")) {
            hooks.report(format_args!("{message}"));
        }
        if let Some(message) = audit.as_ref().and_then(reify_output::vulnerability_count) {
            hooks.report(format_args!("{message}"));
        }
        if cfg.get("loglevel") != Some("error")
            && let Some(message) = reify_output::warning(&tree.unreviewed_scripts, false)
        {
            hooks.script_warning(message);
        }
    }
    Ok(corrected)
}

pub(super) fn funding_count(
    cfg: &modpkg_config::Config,
    tree: &modpkg_arborist::Tree,
) -> Result<u64, String> {
    if cfg.get("fund") == Some("false") {
        return Ok(0);
    }
    let info = modpkg_libnpmfund::read_tree_with_options(tree, None, true, None)?;
    Ok(info["length"].as_u64().unwrap_or(0))
}

pub fn options(
    cfg: &modpkg_config::Config,
    run_root_scripts: bool,
) -> modpkg_arborist::ReifyOptions<'_> {
    let host = modpkg_npm_install_checks::Environment::current();
    let platform = |key| {
        cfg.get(key)
            .filter(|v| !matches!(*v, "" | "null" | "false"))
    };
    let os = platform("os").unwrap_or(host.os);
    let omitted = cfg.omitted_dependencies();
    modpkg_arborist::ReifyOptions {
        platform: Some(modpkg_npm_install_checks::Environment {
            os,
            cpu: platform("cpu").unwrap_or(host.cpu),
            libc: platform("libc").or(host.libc.filter(|_| os == "linux")),
        }),
        dependency_engines: Some(modpkg_arborist::arborist::EnginePolicy {
            node_version: super::run_script::engines::node_runtime,
            npm_version: super::script_env::NPM_VERSION,
            strict: cfg.get("engine-strict") == Some("true"),
            force: cfg.get("force") == Some("true"),
            warn: if matches!(cfg.get("loglevel"), Some("silent" | "error")) {
                None
            } else {
                Some(|err| eprintln!("mod warn {err}"))
            },
        }),
        strict_allow_scripts: cfg.get("strict-allow-scripts") == Some("true"),
        omit: modpkg_arborist::Flags {
            dev: omitted.contains(&"dev"),
            peer: omitted.contains(&"peer"),
            optional: omitted.contains(&"optional"),
            ..Default::default()
        },
        ignore_scripts: cfg.get("ignore-scripts") == Some("true"),
        run_root_scripts,
        no_bin_links: cfg.get("bin-links") == Some("false"),
    }
}

// Both preflight and download must agree on a single registry base. Two
// aliases can share an origin while selecting different registry paths.
fn shared_registry<'a>(cfg: &'a modpkg_config::Config, names: &[String]) -> Result<&'a str, Error> {
    let target = names
        .first()
        .ok_or_else(|| Error::new("EALLOWREMOTE", "No trusted registry identity"))?;
    let registry = cfg.registry_for(target);
    let base = super::ping::endpoint(registry, "").map_err(|e| Error::new("EREGISTRY", e))?;
    if !names
        .iter()
        .all(|name| super::ping::endpoint(cfg.registry_for(name), "").is_ok_and(|v| v == base))
    {
        return Err(Error::new(
            "EALLOWREMOTE",
            "Conflicting registry identities",
        ));
    }
    Ok(registry)
}

fn registry_tarball(cfg: &modpkg_config::Config, names: &[String], url: &str) -> bool {
    let Ok(registry) = shared_registry(cfg, names) else {
        return false;
    };
    let replace = cfg.get("replace-registry-host").unwrap_or("npmjs");
    modpkg_arborist::registry_resolved::registry_resolved(url, registry, replace)
        .is_some_and(|target| modpkg_npm_registry_fetch::in_registry(registry, &target))
}

fn remote_denied(cfg: &modpkg_config::Config, arb: &Arborist) -> bool {
    // A disallowed source takes precedence over a missing integrity in old locks.
    if cfg.get("allow-remote") == Some("none")
        && let Ok(tree) = arb.load_virtual_for_install()
    {
        for (_, node) in tree.inventory.iter() {
            let Some(url) = node.package["resolved"]
                .as_str()
                .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
            else {
                continue;
            };
            if node.edges_in.is_empty() {
                continue;
            }
            let names = tree.registry_package_names(node);
            if !registry_tarball(cfg, &names, url) {
                return true;
            }
        }
    }
    false
}

pub(super) fn warn_legacy_lock(heading: &str, message: &str, code: Option<&str>) {
    let detail = code.map(|code| format!(" ({code})")).unwrap_or_default();
    for line in message.split('\n') {
        let space = if line.is_empty() { "" } else { " " };
        eprintln!("mod warn {heading}{space}{line}{detail}");
    }
}

pub(super) fn strict_peers(cfg: &modpkg_config::Config) -> bool {
    cfg.get("strict-peer-deps") == Some("true") && cfg.get("force") != Some("true")
}

pub(super) fn warn_peer_overrides(tree: &modpkg_arborist::Tree) {
    for edge in tree.peer_overrides() {
        eprintln!(
            "mod warn ERESOLVE overriding peer dependency\nmod warn peer {}@{} from {}",
            edge.name, edge.spec, edge.from
        );
    }
}

#[cfg(test)]
#[path = "ci/registry_resolved.rs"]
mod registry_tests;

#[cfg(all(test, any(unix, windows)))]
mod process_contract;

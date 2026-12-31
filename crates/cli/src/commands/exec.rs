//! Local and opt-in registry and Git npm exec, from npm/cli lib/commands/exec.js.
use modpkg_config::typed_field::js_space;
use modpkg_libnpmexec::project_manifest;
use std::borrow::Cow;

fn value_option(flag: &str) -> bool {
    crate::utils::cmd_list::fetch_number_option(flag)
        || crate::utils::cmd_list::exec_config_value(flag)
        || matches!(
            flag,
            "--loglevel"
                | "--userconfig"
                | "--globalconfig"
                | "--registry"
                | "--cache"
                | "--allow-scripts"
                | "--allow-git"
        )
}

// Child argv is opaque. If it looks like it carries credentials, suppress
// the entire line so quoting, whitespace and separate values stay private.
pub(super) fn notice_script(script: &str) -> &str {
    let lower = script.to_ascii_lowercase();
    if [
        "token",
        "password",
        "passwd",
        "secret",
        "credential",
        "authorization",
        "bearer ",
        "--auth",
        "_auth",
        "--otp",
        "otp=",
        "api-key",
        "api_key",
        "apikey",
        "private-key",
        "private_key",
    ]
    .into_iter()
    .any(|key| lower.contains(key))
    {
        "***"
    } else {
        script.trim()
    }
}

pub(super) fn npx_notices<'a>(
    prefix: &std::path::Path,
    cfg: &'a modpkg_config::Config,
) -> impl FnMut(&str) + use<'a> {
    let notice = super::run_script::run_notices(cfg);
    project_notices(&project_manifest(prefix), notice)
}

fn project_notices<F: FnMut(&str)>(
    project: &serde_json::Value,
    mut notice: F,
) -> impl FnMut(&str) + use<F> {
    let title = project["_id"]
        .as_str()
        .map(|id| format!("{id} npx"))
        .unwrap_or_else(|| "npx".into());
    move |script: &str| {
        notice(&title);
        notice(notice_script(script));
    }
}

// Only a verified local tag changes the request. In the common case
// a workspace can borrow even a large list of files passed to a child.
fn pin_local_specs(
    specs: &[String],
    count: usize,
    mut resolve: impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Cow<'_, [String]>, String> {
    let mut pinned = Cow::Borrowed(specs);
    for (index, raw) in specs.iter().take(count).enumerate() {
        if let Some(pin) = resolve(raw)? {
            pinned.to_mut()[index] = pin;
        }
    }
    Ok(pinned)
}

// A resolved tag is only a local lookup key. Preserve the original
// request for cache identity, cancellation messages and child arguments.
pub(super) fn local_requests<'a>(
    cfg: &modpkg_config::Config,
    root: &std::path::Path,
    specs: &'a [String],
    count: usize,
    resolve_tags: bool,
) -> Result<Cow<'a, [String]>, String> {
    if !resolve_tags {
        return Ok(Cow::Borrowed(specs));
    }
    pin_local_specs(specs, count, |raw| {
        modpkg_libnpmexec::installed_tag(root, raw, |name, tag| {
            modpkg_npm_registry_fetch::validate_remote_url(cfg.registry_for(name))
                .map_err(|e| e.to_string())?;
            modpkg_pacote::registry::manifest(cfg, name, tag)
        })
    })
}

// libnpmexec checks missingFromTree before the install prompt. Consult
// only the offline metadata cache here, never the network or the npx tree.
fn check_offline_specs(
    cfg: &modpkg_config::Config,
    root: &std::path::Path,
    specs: &[String],
    yes: Option<bool>,
    implicit: bool,
) -> Result<Vec<String>, String> {
    use modpkg_npm_package_arg::{Kind, npa};
    use modpkg_pacote::registry::{from_packument, pick_options};

    let mut missing = Vec::new();
    for raw in specs {
        let Ok(spec) = npa(raw, root) else {
            continue;
        };
        // Pacote looks up an npm alias under its target's scoped registry.
        // Local installation checks still use the caller's original slot.
        let target = spec.sub_spec.as_deref().unwrap_or(&spec);
        if !matches!(target.kind, Kind::Version | Kind::Range | Kind::Tag) {
            continue;
        }
        if !implicit && !modpkg_libnpmexec::needs_install(root, std::slice::from_ref(raw), &[]) {
            continue;
        }
        let names = (target.name.as_deref(), target.escaped_name.as_deref());
        let (Some(name), Some(escaped)) = names else {
            continue;
        };
        let url = modpkg_npm_registry_fetch::endpoint(cfg.registry_for(name), escaped)?;
        let pack = modpkg_npm_registry_fetch::metadata::packument(url.as_str(), cfg);
        if pack.as_ref().is_err_and(|e| e.starts_with("ENOTCACHED")) {
            return Err(format!(
                "ENOTCACHED: request to {url} failed: cache mode is 'only-if-cached' but no cached response is available."
            ));
        }
        // libnpmexec resolves requested manifests before creating the npx
        // tree, even with --yes. Preserve selection errors such as ETARGET.
        let opts = pick_options(cfg, name)?;
        let pkg = from_packument(&pack?, name, &target.raw_spec, &opts)?;
        if implicit {
            modpkg_libnpmexec::get_bin_from_manifest(&pkg)?;
        }
        if yes == Some(false) {
            let version = pkg["version"].as_str().ok_or("missing version")?;
            missing.push(format!("{name}@{version}"));
        }
    }
    Ok(missing)
}

// Both npm exec and npm init dispatch through libnpmexec. An explicit
// CLI --yes is required to install. A missing local executable alone
// cannot authorize replacing a matching installed package.
pub(super) fn preflight_install(
    cfg: &modpkg_config::Config,
    root: &std::path::Path,
    packages: &[String],
    args: &[String],
    yes: Option<bool>,
) -> Result<bool, String> {
    if yes.is_none() && !cfg.offline() {
        return Ok(false);
    }
    let implicit = packages.is_empty();
    let requests = if implicit {
        &args[..args.len().min(1)]
    } else {
        packages
    };
    if !modpkg_libnpmexec::needs_install(root, packages, args)
        || implicit && !modpkg_libnpmexec::needs_install(root, requests, &[])
    {
        return Ok(false);
    }
    let ids = if cfg.offline() {
        check_offline_specs(cfg, root, requests, yes, implicit)?
    } else {
        Vec::new()
    };
    if yes == Some(false) {
        let wanted = match ids.as_slice() {
            [] => requests,
            resolved => resolved,
        };
        return Err(format!(
            "npx canceled due to missing packages and no YES option: {}",
            serde_json::json!(wanted)
        ));
    }
    Ok(yes == Some(true))
}

fn declares_bin(pkg: &serde_json::Value, command: &str) -> bool {
    modpkg_bin_links::bins(pkg)
        .iter()
        .any(|(name, _)| name == command)
}

pub fn exec(
    args: &[String],
    exit: &mut crate::utils::exit_handler::ExitHandler,
) -> Result<i32, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let index = crate::utils::cmd_list::exec_options_end(args);
    let mut cli_args = args.to_vec();
    if args.get(index).is_some_and(|arg| arg != "--") {
        cli_args.insert(index, "--".into())
    }
    // A configured include-workspace-root can still supply a target when
    // the CLI filter matches no members. Load the project config first.
    let selection = super::workspaces::select_for_scripts(&cli_args)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or_else(|| &selection.targets[0].1);
    let mut cli = std::collections::BTreeMap::new();
    let mut typed = super::script_env::TypedOptions::default();
    let args = selection.args.as_slice();
    let mut call = None;
    let mut yes = None;
    let mut packages = vec![];
    let mut rest = args;
    while let Some((arg, tail)) = rest.split_first() {
        let original = rest;
        if let Some((key, enabled, width)) = crate::utils::cmd_list::exec_switch(rest) {
            typed.check_save_type(arg)?;
            rest = &rest[width..];
            // Export the caller's switches to the child. The cache still
            // materializes and saves its own tree regardless of project flags.
            if key == "yes" {
                yes = Some(enabled);
            }
            cli.insert(key.into(), enabled.to_string());
            continue;
        }
        rest = tail;
        match arg.as_str() {
            "--" => break,
            flag if crate::utils::cmd_list::exec_missing_choice(flag, rest) => {
                typed.record(&flag[2..], None);
            }
            "--color=always" | "--no-color=always" => {
                cli.insert("color".into(), "always".into());
            }
            "--no-install" => yes = Some(false),
            "--yes=null" | "--no-yes=null" | "-y=null" | "--no=null" | "-n=null" => {
                // A nullable answer clears any prior explicit installation consent.
                yes = None;
                cli.insert("yes".into(), "null".into());
            }
            flag if crate::utils::cmd_list::reset_install_choice(flag) => {
                typed.record(&arg[5..], Some("null"));
            }
            "--production=null" | "--optional=null" => {
                let (key, _) = arg[2..].split_once('=').unwrap();
                cli.insert(key.into(), "null".into());
            }
            s if matches!(
                s.split('=').next(),
                Some("--omit" | "--include" | "--only" | "--also")
            ) =>
            {
                let (key, kind) = if let Some((key, value)) = s[2..].split_once('=') {
                    (key, value)
                } else {
                    let (value, tail) = rest
                        .split_first()
                        .ok_or("EUSAGE: missing dependency type")?;
                    rest = tail;
                    (&s[2..], value.as_str())
                };
                typed.record(key, Some(kind));
            }
            "--save-prefix" => {
                let (prefix, tail) = rest.split_first().ok_or("EUSAGE: missing save prefix")?;
                cli.insert("save-prefix".into(), prefix.clone());
                rest = tail;
            }
            "--silent" | "-s" => {
                cli.insert("loglevel".into(), "silent".into());
            }
            "--quiet" | "-q" => {
                cli.insert("loglevel".into(), "warn".into());
            }
            s if value_option(s.split('=').next().unwrap()) || s.starts_with("--save-prefix=") => {
                let (key, value) = if let Some((key, value)) = s[2..].split_once('=') {
                    (key, value)
                } else {
                    let (value, tail) = rest
                        .split_first()
                        .filter(|(value, _)| !value.starts_with('-'))
                        .ok_or("EUSAGE: missing exec option value")?;
                    rest = tail;
                    (&s[2..], value.as_str())
                };
                if matches!(key, "os" | "cpu" | "libc") && value == "false" {
                    cli.insert(key.into(), "null".into());
                } else if key == "min-release-age-exclude" {
                    super::script_env::push_kind(&mut cli, key, value.trim_matches(js_space));
                } else if modpkg_config::Config::script_number(key)
                    || matches!(
                        key,
                        "access"
                            | "audit-level"
                            | "install-strategy"
                            | "lockfile-version"
                            | "init-version"
                            | "before"
                            | "min-release-age"
                    )
                {
                    typed.record(key, Some(value));
                } else {
                    cli.insert(key.into(), value.into());
                }
            }
            "--no-script-shell" | "--script-shell=false" => {
                cli.insert("script-shell".into(), "null".into());
            }
            "--script-shell" => {
                let (shell, tail) = rest.split_first().ok_or("EUSAGE: missing shell")?;
                rest = tail;
                let shell = if shell == "false" { "null" } else { shell };
                cli.insert("script-shell".into(), shell.into());
            }
            s if s.starts_with("--script-shell=") => {
                cli.insert(
                    "script-shell".into(),
                    s["--script-shell=".len()..].to_owned(),
                );
            }
            "--package" | "--call" | "-c" => {
                let (value, tail) = rest
                    .split_first()
                    .ok_or_else(|| format!("EUSAGE: missing value for {arg}"))?;
                rest = tail;
                if arg == "--package" {
                    packages.push(value.trim_matches(js_space).to_owned())
                } else {
                    call = Some(value.as_str())
                }
            }
            s if s.starts_with("--package=") => {
                packages.push(s[10..].trim_matches(js_space).to_owned())
            }
            s if s.starts_with("--call=") => call = Some(&s[7..]),
            s if s.starts_with("-c=") => call = Some(&s[3..]),
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported exec option {s}")),
            _ => {
                rest = original;
                break;
            }
        }
    }
    // @npmcli/config parseField trims CLI strings and list elements.
    // Keep positional arguments byte-for-byte, including after --.
    let call = call
        .map(|s| s.trim_matches(js_space))
        .filter(|value| !value.is_empty());
    // A failed explicit chdir must never execute against the caller's tree.
    if let Some(path) = crate::utils::cmd_list::missing_project_prefix() {
        return Err(super::prefix::missing_lstat(path));
    }
    let cfg = typed.load(prefix, &mut cli, &selection)?;
    // As for init, configuration may decline a missing package. Only
    // affirmative CLI input can authorize materializing the package.
    if yes.is_none() && cfg.get("yes") == Some("false") {
        yes = Some(false);
    }
    exit.configure_output(&cfg);
    crate::base_cmd::validate_cli(&cfg, &[], |message| eprintln!("mod warn {message}"))?;
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_developer(prefix, &cfg)?;
    // execWorkspaces resolves configured selectors before callExec checks
    // the combination of positional arguments and --call.
    let configured = selection.configured_targets(&cli_args, &cfg)?;
    configured
        .as_ref()
        .unwrap_or(&selection)
        .require_targets(&cli_args)?;
    if call.is_some() && !rest.is_empty() {
        return Err(super::help::usage_error("exec", ""));
    }
    super::script_env::report_legacy(&cfg, args);
    let mut env = super::script_env::script_env_for_selection(
        &cfg,
        prefix,
        "exec",
        selection.workspace_prefix.is_some(),
    );
    // Only propagate explicit CLI input to the final npx child. A project
    // configuration must not supply a command or a list of packages.
    if let Some(script) = call
        && notice_script(script) != "***"
    {
        env.insert("npm_config_call".into(), script.to_owned());
    }
    if !packages.is_empty()
        && packages.iter().all(|raw| {
            use modpkg_npm_package_arg::{Kind, npa};
            npa(raw, prefix)
                .is_ok_and(|spec| matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag))
        })
    {
        env.insert("npm_config_package".into(), packages.join("\n\n"));
    }
    // npm/cli lib/commands/exec.js callExec uses the invocation directory
    // unless a workspace supplies runPath. Keep localPrefix for package
    // resolution and metadata, including when --prefix changed our cwd.
    let run_path = crate::utils::cmd_list::invocation_directory().unwrap_or(&cwd);
    let mut notice = super::run_script::run_notices(&cfg);
    let mut fetched = None;
    // Keep the project path after the selected targets move into the loop.
    let project_root = prefix.to_path_buf();
    let targets = configured.map_or(selection.targets, |selected| selected.targets);
    for (workspace, path) in targets {
        let location = if workspace.is_some() { &path } else { run_path };
        let mut opts = modpkg_run_script::RunOptions::new(location, "npx");
        opts.env = env.clone();
        opts.script_shell = cfg.script_shell().map(Into::into);
        // libnpmexec appends the owner to pkgPaths. An implicit command
        // checks both manifests before looking in node_modules/.bin. Keep
        // runPath at the workspace even when the owner supplies the bin.
        // Read again because a preceding workspace can change the project.
        let project = project_manifest(&project_root);
        let path = if packages.is_empty()
            && path != project_root
            && let Some(command) = rest.first()
            && declares_bin(&project, command)
            && !declares_bin(&project_manifest(&path), command)
        {
            project_root.clone()
        } else {
            path
        };
        let (specs, count) = if packages.is_empty() {
            (rest, rest.len().min(1))
        } else {
            (packages.as_slice(), packages.len())
        };
        // libnpmexec getManifest marks explicit packages as root requests.
        // Check policy before probing caches or running a companion --call.
        let mut resolved = Cow::Borrowed(specs);
        for (i, raw) in specs.iter().take(count).enumerate() {
            match modpkg_npm_package_arg::npa(raw, run_path) {
                Ok(spec) => {
                    super::install::check_root_source(&cfg, &spec)?;
                    // npa(pkg) uses process.cwd(), not the selected workspace
                    // or localPrefix. Preserve the user's directory across
                    // changes to bin lookup and child working directories.
                    if path != run_path
                        && spec.kind == modpkg_npm_package_arg::Kind::Directory
                        && spec.raw_spec != "file:"
                        && let Some(source) = spec.fetch_spec
                    {
                        resolved.to_mut()[i] = source;
                    }
                }
                Err(error) => {
                    // Local bin names can contain characters forbidden in a
                    // registry tag. Explicit --package values cannot.
                    let local =
                        packages.is_empty() && !modpkg_libnpmexec::needs_install(&path, &[], rest);
                    if !local {
                        return Err(super::install::argument_error(error));
                    }
                }
            }
        }
        let resolve_tags = yes.is_some() || cfg.offline();
        let local_specs = local_requests(&cfg, &path, &resolved, count, resolve_tags)?;
        let (local_packages, local_args) = if packages.is_empty() {
            (&packages[..], &local_specs[..])
        } else {
            (&local_specs[..], rest)
        };
        let missing = preflight_install(&cfg, &path, local_packages, local_args, yes)?;
        let mut banner = project_notices(&project, &mut notice);
        if let Some(script) = call {
            banner(script);
        }
        use std::io::IsTerminal;
        let mut output = |message: &str| {
            if let Some(warning) = message.strip_prefix("warn exec ") {
                if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
                    let color = cfg.color_for_tty(std::io::stderr().is_terminal());
                    let prefix = modpkg_cli::display::log_prefix("mod", "warn", "exec", color);
                    eprintln!("{prefix} {warning}");
                }
            } else {
                println!("{message}");
            }
        };
        let interactive = (call.is_none() && rest.is_empty()).then(|| {
            let ci = crate::utils::ci_info::current().active;
            modpkg_libnpmexec::Interactive {
                workspace: workspace.as_deref(),
                tty: std::io::stdin().is_terminal(),
                ci,
                color: cfg.color_for_tty(std::io::stdout().is_terminal()),
                output: &mut output,
            }
        });
        let context = modpkg_libnpmexec::ExecContext {
            interactive,
            project: Some(&project),
            notice: Some(&mut banner),
            missing_shell: if cfg.source("script-shell") == Some(modpkg_config::Source::Cli)
                && !cfg.interpolated("script-shell")
                && opts.script_shell.is_some()
            {
                Some(crate::utils::error_message::missing_shell)
            } else {
                None
            },
        };
        let code = if missing {
            let implicit = packages.is_empty();
            let specs = if implicit { &rest[..1] } else { &packages };
            if registry_specs(&path, specs) {
                exec_registry(&cfg, &path, opts, &packages, (call, rest), context)?
            } else {
                if fetched.is_none() {
                    fetched = Some(install(&cfg, specs)?);
                }
                let (dir, names) = fetched.as_ref().unwrap();
                modpkg_libnpmexec::exec_installed_with_context(
                    &path,
                    opts,
                    dir.path(),
                    names,
                    implicit,
                    (call, rest),
                    context,
                )?
            }
        } else {
            let cache = cfg.cache().with_file_name("_npx");
            let mut options = command_options(&cfg)?;
            // libnpmexec implicitly approves only a directory command,
            // not a separate --package requested alongside a command.
            options.refuse_missing_directories = !packages.is_empty() && yes == Some(false);
            modpkg_libnpmexec::exec_local_with_options(
                &path,
                opts,
                local_packages,
                (call, local_args),
                Some((&cache, options)),
                context,
                |pkg| {
                    use modpkg_arborist::add_rm_pkg_deps::SaveType;
                    let omit = cfg.omitted_dependencies();
                    let skip = match options.save_type {
                        Some(SaveType::Optional) => {
                            let skip = omit.contains(&"optional");
                            return Ok(!skip && super::link::optional_compatible(pkg, &cfg));
                        }
                        Some(SaveType::Dev) => omit.contains(&"dev"),
                        Some(SaveType::Peer) => omit.contains(&"peer"),
                        _ => false,
                    };
                    if skip {
                        super::link::check_link_target(pkg, &cfg)?;
                    } else {
                        super::link::check_directory(pkg, &cfg)?;
                    }
                    Ok(!skip)
                },
            )?
        };
        if code != 0 {
            return Ok(code);
        }
    }
    Ok(0)
}

fn approvals(cfg: &modpkg_config::Config) -> Result<serde_json::Value, String> {
    use crate::utils::resolve_allow_scripts::{Mode, policy};
    policy(cfg, std::path::Path::new("."), Mode::Exec)
}

pub(super) fn registry_specs(root: &std::path::Path, specs: &[String]) -> bool {
    use modpkg_npm_package_arg::{Kind, npa};
    specs.iter().all(|raw| {
        npa(raw, root).is_ok_and(|s| matches!(s.kind, Kind::Version | Kind::Range | Kind::Tag))
    })
}

/// Called only after a missing registry command and explicit CLI --yes.
/// Keep the cache lease until the initializer or exec command exits.
pub(super) fn exec_registry(
    cfg: &modpkg_config::Config,
    root: &std::path::Path,
    mut opts: modpkg_run_script::RunOptions,
    packages: &[String],
    (call, rest): (Option<&str>, &[String]),
    context: modpkg_libnpmexec::ExecContext<'_>,
) -> Result<i32, String> {
    let implicit = packages.is_empty();
    let specs = if implicit { &rest[..1] } else { packages };
    let key = modpkg_libnpmexec::cache::cache_key(specs);
    let active = format!("MODPKG_EXEC_LOCK_{key}");
    if std::env::var_os(&active).is_some() {
        return Err("ELOCKED: recursive exec of the same registry package set".into());
    }
    opts.env.insert(active, "1".into());
    cached(cfg, specs, implicit, |dir, names, alias| {
        let args = alias.filter(|_| implicit).map(|name| {
            let mut selected = rest.to_vec();
            selected[0] = name;
            selected
        });
        modpkg_libnpmexec::exec_installed_with_context(
            root,
            opts,
            dir,
            names,
            implicit && args.is_none(),
            (call, args.as_deref().unwrap_or(rest)),
            context,
        )
    })
}

fn peer_options(cfg: &modpkg_config::Config) -> modpkg_libnpmexec::cache::PeerOptions {
    modpkg_libnpmexec::cache::PeerOptions {
        strict: super::ci::strict_peers(cfg),
        force: cfg.get("force") == Some("true"),
        legacy: cfg.get("legacy-peer-deps") == Some("true"),
    }
}

fn command_options(
    cfg: &modpkg_config::Config,
) -> Result<modpkg_libnpmexec::cache::CommandOptions, String> {
    use modpkg_arborist::add_rm_pkg_deps::SaveType;
    use modpkg_libnpmexec::cache::CommandOptions;

    let save_type = [
        ("save-dev", SaveType::Dev),
        ("save-optional", SaveType::Optional),
        ("save-peer", SaveType::Peer),
        ("save-prod", SaveType::Prod),
    ]
    .into_iter()
    .find_map(|(key, kind)| (cfg.get(key) == Some("true")).then_some(kind));
    Ok(CommandOptions {
        refuse_missing_directories: false,
        peers: peer_options(cfg),
        prefer_dedupe: cfg.get("prefer-dedupe") == Some("true"),
        install_strategy: super::ci::strategy(cfg)?,
        save_type,
        bundle: cfg.get("save-bundle") == Some("true"),
        skip_lock: cfg.get("package-lock") == Some("false"),
        no_bin_links: cfg.get("bin-links") == Some("false"),
        compact: cfg.get("format-package-lock") == Some("false"),
        omit_registry_resolved: cfg.get("omit-lockfile-registry-resolved") == Some("true"),
        lockfile_version: super::ci::lockfile_version(cfg)?,
    })
}

fn cached(
    cfg: &modpkg_config::Config,
    specs: &[String],
    implicit: bool,
    run: impl FnOnce(&std::path::Path, &[String], Option<String>) -> Result<i32, String>,
) -> Result<i32, String> {
    use modpkg_arborist::Error;
    use modpkg_libnpmexec::{
        cache::{Prompt, RegistryCache},
        strict_allow_scripts_preflight::Policy,
    };
    let dir = cfg.cache().with_file_name("_npx");
    let reify = super::ci::options(cfg, false);
    let cache = RegistryCache {
        path: Some(&dir),
        prompt: Prompt {
            yes: Some(true),
            ..Default::default()
        },
        policy: Policy {
            strict_allow_scripts: reify.strict_allow_scripts,
            ignore_scripts: reify.ignore_scripts,
            allow_scripts: approvals(cfg)?,
            ..Default::default()
        },
        reify,
    };
    let manifest = |name: &str, spec: &str| {
        modpkg_npm_registry_fetch::validate_remote_url(cfg.registry_for(name))
            .map_err(|e| Error::new("EREGISTRY", e.to_string()))?;
        modpkg_pacote::registry::manifest(cfg, name, spec).map_err(|e| Error::new("EFETCH", e))
    };
    // libnpmexec resolves an implicit command before downloading archives.
    // Reuse its manifest for the root edge. Explicit --package requests
    // can supply a command even when no single default bin exists.
    let mut selected = if implicit {
        let spec = modpkg_npm_package_arg::npa(&specs[0], &dir).map_err(|e| e.to_string())?;
        let name = spec.name.ok_or("Expected a registry package")?;
        let pkg = manifest(&name, &spec.raw_spec).map_err(|e| e.to_string())?;
        modpkg_libnpmexec::get_bin_from_manifest(&pkg)?;
        Some((name, spec.raw_spec, pkg))
    } else {
        None
    };
    let options = command_options(cfg)?;
    cache.with_verified_command_options(
        (specs, cfg.flat_save_prefix(), options),
        |edge| {
            if edge.from.is_empty()
                && let Some((_, _, pkg)) =
                    selected.take_if(|(name, spec, _)| *name == edge.name && *spec == edge.spec)
            {
                return Ok(pkg);
            }
            manifest(&edge.name, &edge.spec)
        },
        (
            |node, dest| {
                let url = node.package["resolved"]
                    .as_str()
                    .ok_or_else(|| Error::new("ERESOLVED", &node.name))?;
                modpkg_npm_registry_fetch::validate_remote_url(url)
                    .map_err(|e| Error::new("ERESOLVED", e.to_string()))?;
                // No direct git, file or remote declarations in this registry-only tree.
                super::ci::extract_node(cfg, &serde_json::Value::Null, node, dest)
            },
            |node, path| {
                let Some(url) = node.package["resolved"].as_str() else {
                    return false;
                };
                if modpkg_npm_registry_fetch::validate_remote_url(url).is_err() {
                    return false;
                }
                let Some(pin) = node.package["integrity"]
                    .as_str()
                    .and_then(|raw| modpkg_ssri::Integrity::parse(raw).ok())
                else {
                    return false;
                };
                modpkg_cacache::read_verified(&cfg.cache(), &pin)
                    .and_then(|content| modpkg_pacote::extracted::matches_verified(content, path))
                    .unwrap_or(false)
            },
        ),
        |_, _| Err("EUSAGE: explicit --yes required".into()),
        |_, _| {},
        run,
    )
}

/// Build an isolated tree with the install resolver, without editing the
/// caller's manifest, lock, or dependency tree. Drop it after execution.
pub(super) fn install(
    cfg: &modpkg_config::Config,
    specs: &[String],
) -> Result<(tempfile::TempDir, Vec<String>), String> {
    use modpkg_arborist::{Arborist, Error};
    use modpkg_npm_package_arg::{Kind, npa};
    use serde_json::json;
    use std::path::Path;
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut root = json!({"private":true,"dependencies":{}});
    let policy = approvals(cfg)?;
    if policy.is_object() {
        root["allowScripts"] = policy;
    }
    let mut names = vec![];
    let mut git = std::collections::BTreeMap::new();
    for raw in specs {
        let spec = npa(raw, temp.path()).map_err(|_| "EUSAGE: expected a registry package")?;
        let name = if spec.kind == Kind::Git && spec.name.is_none() {
            if !matches!(cfg.get("allow-git"), Some("all" | "root")) {
                return Err("EALLOWGIT: Git sources are disabled".into());
            }
            let pkg = modpkg_pacote::git::manifest(cfg, &spec)?;
            let name = pkg["name"]
                .as_str()
                .filter(|n| modpkg_validate_npm_package_name::validate(n).valid_for_old_packages)
                .ok_or("EINVALIDPACKAGENAME: invalid Git package")?
                .to_owned();
            git.insert(name.clone(), pkg);
            name
        } else {
            spec.name
                .filter(|_| matches!(spec.kind, Kind::Range | Kind::Version | Kind::Tag))
                .ok_or("ENOTSUP: expected registry or Git package for exec")?
        };
        if names.contains(&name) {
            return Err("EUSAGE: repeated exec package".into());
        }
        root["dependencies"][&name] = spec.raw_spec.into();
        names.push(name);
    }
    std::fs::write(temp.path().join("package.json"), root.to_string())
        .map_err(|e| e.to_string())?;
    let prefer = cfg.get("prefer-dedupe") == Some("true");
    let arb = Arborist::new(temp.path())
        .with_install_strategy(super::ci::strategy(cfg)?)
        .with_prefer_dedupe(prefer);
    let arb = peer_options(cfg).apply(arb);
    let extract = |node: &modpkg_arborist::Node, dest: &Path| {
        let url = node.package["resolved"]
            .as_str()
            .ok_or_else(|| Error::new("ERESOLVED", &node.name))?;
        if !git
            .get(&node.name)
            .is_some_and(|pkg| pkg["resolved"] == url)
        {
            modpkg_npm_registry_fetch::validate_remote_url(url)
                .map_err(|e| Error::new("ERESOLVED", e.to_string()))?;
        }
        super::ci::extract_node(cfg, &root, node, dest)
    };
    let tree = arb
        .build_ideal_tree_with_bundles(
            root.clone(),
            None,
            &[],
            |edge| {
                if edge.from.is_empty()
                    && let Some(pkg) = git.get(&edge.name)
                {
                    return Ok(pkg.clone());
                }
                modpkg_npm_registry_fetch::validate_remote_url(cfg.registry_for(&edge.name))
                    .map_err(|e| Error::new("EREGISTRY", e.to_string()))?;
                modpkg_pacote::registry::manifest(cfg, &edge.name, &edge.spec)
                    .map_err(|e| Error::new("EFETCH", e))
            },
            extract,
        )
        .map_err(|e| e.to_string())?;
    let mut options = super::ci::options(cfg, false);
    options.ignore_scripts |= root.get("allowScripts").is_none() && !options.strict_allow_scripts;
    arb.reify_parallel(Some(tree), options, 8, extract)
        .map_err(|e| e.to_string())?;
    Ok((temp, names))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, time::Instant};

    #[test]
    fn local_tag_pinning_preserves_source_and_skips_child_arguments() {
        let args = ["tool@latest", "child@next"].map(String::from);
        let pinned = pin_local_specs(&args, 1, |raw| {
            assert_eq!(raw, "tool@latest");
            Ok(Some("tool@1.0.0".into()))
        })
        .unwrap();
        assert_eq!(pinned.as_ref(), ["tool@1.0.0", "child@next"]);
        assert_eq!(args[0], "tool@latest");
        let failed = pin_local_specs(&args, 2, |_| Err("lookup failed".into()));
        assert_eq!(failed.unwrap_err(), "lookup failed");
        let empty = pin_local_specs(&[], 1, |_| unreachable!()).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn unchanged_exec_arguments_share_storage_across_workspaces() {
        let args: Vec<_> = std::iter::once("argv-probe".to_string())
            .chain((0..1024).map(|i| format!("src/module {i}/file.ts")))
            .collect();
        let root = std::path::Path::new(".");
        let lookup = |raw: &str| modpkg_libnpmexec::installed_tag(root, raw, |_, _| unreachable!());
        let borrowed = pin_local_specs(&args, 1, lookup).unwrap();
        assert!(std::ptr::eq(args.as_slice(), borrowed.as_ref()));
        // Time only per-workspace spec preparation. Alternate order to
        // reduce warm-up bias. Timing is informational, never a test gate.
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0usize..32 {
            for mode in [round % 2, 1 - round % 2] {
                let start = Instant::now();
                let prepared = if mode == 0 {
                    let mut copy = black_box(args.as_slice()).to_vec();
                    if let Some(pin) = lookup(&copy[0]).unwrap() {
                        copy[0] = pin;
                    }
                    Cow::Owned(copy)
                } else {
                    pin_local_specs(black_box(args.as_slice()), 1, lookup).unwrap()
                };
                let prepared = black_box(prepared);
                let elapsed = start.elapsed().as_nanos();
                assert_eq!(prepared.as_ref(), args.as_slice());
                if round > 0 {
                    samples[mode].push(elapsed);
                }
            }
        }
        for times in &mut samples {
            times.sort_unstable();
        }
        eprintln!(
            "exec argv preparation: {} strings, {} payload bytes, 31 samples, clone median {} ns, borrow median {} ns",
            args.len(),
            args.iter().map(String::len).sum::<usize>(),
            samples[0][15],
            samples[1][15],
        );
    }
}

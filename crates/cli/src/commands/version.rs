//! npm/cli lib/commands/version.js, local package.
mod update_workspaces;
use super::pkg::inspect_default;
use crate::utils::exit_handler::ExitHandler;
use crate::utils::{cmd_list::version_value, error_message::terminal_lines};
use modpkg_arborist::{Arborist, Error, Shrinkwrap};
use modpkg_config::typed_field::js_space;
use modpkg_libnpmversion::Options;
use modpkg_package_json::PackageJson;
use serde_json::json;
use std::io::IsTerminal;

// File choices affect workspace discovery and every release default.
// Keep option values literal, including a message named "--userconfig".
fn config_files(args: &[String]) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut paths = std::collections::BTreeMap::new();
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        match flag {
            "--" => break,
            "--userconfig" | "--globalconfig" => {
                let value = inline
                    .or_else(|| iter.next_if(|s| !s.starts_with('-')).map(String::as_str))
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("EUSAGE: expected value for {flag}"))?;
                paths.insert(flag[2..].to_owned(), value.to_owned());
            }
            _ if inline.is_some() => {}
            "--message" | "-m" | "--allow-scripts" | "--script-shell" => {
                iter.next();
            }
            "--preid" | "--tag-version-prefix" => {
                iter.next_if(|s| !s.starts_with('-'));
            }
            _ => {}
        }
    }
    Ok(paths)
}

pub fn version(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or(&selection.targets[0].1);
    let mut cli_flags = config_files(&selection.args)?;
    let cfg =
        modpkg_config::Config::load_with_cli(prefix, &cli_flags).map_err(|e| e.to_string())?;
    let selection = selection
        .configured_targets(args, &cfg)?
        .unwrap_or(selection);
    let workspace = selection.workspace_prefix.as_deref();
    let root = workspace.unwrap_or(&selection.targets[0].1);
    let mut options = Options {
        allow_same_version: cfg.get("allow-same-version") == Some("true"),
        sign_git_tag: cfg.get("sign-git-tag") == Some("true"),
        sign_git_commit: cfg.get("sign-git-commit") == Some("true"),
        silent: exit.silent,
        preid: cfg.get("preid").unwrap_or_default().to_owned(),
        ignore_scripts: cfg.get("ignore-scripts") == Some("true"),
        commit_hooks: cfg.get("commit-hooks") != Some("false"),
        tag_version_prefix: cfg.get("tag-version-prefix").unwrap_or("v").to_owned(),
        // The CLI supplies definitions.js defaults through flatOptions.
        // Only direct libnpmversion callers default to a prefixed message.
        message: cfg.get("message").unwrap_or("%s").to_owned(),
        ..Default::default()
    };
    let mut update = cfg.get("workspaces-update") != Some("false");
    let mut package_lock = cfg.get("package-lock") != Some("false");
    let mut lock_only = cfg.get("package-lock-only") == Some("true");
    let mut format_lock = cfg.get("format-package-lock") != Some("false");
    let mut strict = cfg.get("strict-allow-scripts") == Some("true");
    let mut transient_policy = matches!(
        cfg.source("allow-scripts"),
        Some(modpkg_config::Source::Cli | modpkg_config::Source::Environment)
    ) && cfg.get("allow-scripts").is_some_and(|v| !v.is_empty());
    let mut save = cfg.get("save") == Some("true")
        && cfg.source("save") != Some(modpkg_config::Source::Default);
    let mut json = exit.json || cfg.get("json") == Some("true");
    let mut requested = None;
    let mut typed = super::script_env::TypedOptions::default();
    let mut iter = selection.args.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            for positional in iter {
                if requested.replace(positional.as_str()).is_some() {
                    return Err(super::help::usage_error("version", ""));
                }
            }
            break;
        }
        // nopt consumes only a literal boolean after a boolean flag. Preserve
        // the release argument when there is no explicit operand.
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let positive = !flag.starts_with("--no-");
        let name = flag
            .strip_prefix("--no-")
            .or_else(|| flag.strip_prefix("--"));
        // Workspace release updates pass these options through to Arborist.
        // Never consume another flag or the positional separator as a path.
        if crate::utils::cmd_list::install_choice(flag) {
            let value =
                inline.or_else(|| iter.next_if(|s| !s.starts_with('-')).map(String::as_str));
            typed.record(&flag[2..], value.map(|s| s.trim_matches(js_space)));
            continue;
        }
        if crate::utils::cmd_list::reset_install_choice(flag) {
            typed.record(&flag[5..], Some("null"));
            continue;
        }
        // Keep explicit message operands opaque (including option-like text).
        if matches!(flag, "-m" | "--message") {
            let value = inline
                .or_else(|| iter.next().map(String::as_str))
                .ok_or_else(|| format!("EUSAGE: expected value for {arg}"))?;
            let value = value.trim_matches(js_space);
            cli_flags.insert("message".into(), value.to_owned());
            value.clone_into(&mut options.message);
            continue;
        }
        let next = iter.peek().copied().map(String::as_str);
        if let Some((key, value, width)) = version_value(flag, inline, next) {
            if width == 2 {
                iter.next();
            }
            // parse-field.js trims after nopt has decided which operand
            // belongs to the option. Use the same value for release hooks.
            let value = value.trim_matches(js_space);
            cli_flags.insert(key[2..].to_owned(), value.to_owned());
            match key {
                "--preid" => value.clone_into(&mut options.preid),
                "--message" => value.clone_into(&mut options.message),
                _ => value.clone_into(&mut options.tag_version_prefix),
            }
            continue;
        }
        if flag == "--save-prefix" {
            let prefix = inline
                .or_else(|| iter.next_if(|s| !s.starts_with('-')).map(String::as_str))
                .ok_or("EUSAGE: missing save-prefix")?;
            cli_flags.insert("save-prefix".into(), prefix.to_owned());
            continue;
        }
        if matches!(flag, "--userconfig" | "--globalconfig") {
            if inline.is_none() {
                iter.next();
            }
            continue;
        }
        if matches!(
            flag,
            "--cache" | "--registry" | "--fetch-retries" | "--user-agent"
        ) {
            let value = inline
                .or_else(|| iter.next_if(|s| !s.starts_with('-')).map(String::as_str))
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("EUSAGE: expected value for {flag}"))?;
            cli_flags.insert(flag[2..].to_owned(), value.to_owned());
            continue;
        }
        let name = (flag == "-E").then_some("save-exact").or(name);
        let forwarded_key = name.filter(|key| {
            matches!(
                *key,
                "offline"
                    | "prefer-offline"
                    | "prefer-online"
                    | "foreground-scripts"
                    | "if-present"
                    | "update-notifier"
                    | "progress"
                    | "unicode"
                    | "color"
                    | "bin-links"
                    | "strict-npmrc"
                    | "save-exact"
                    | "legacy-peer-deps"
                    | "strict-peer-deps"
                    | "prefer-dedupe"
                    | "fund"
                    | "audit"
                    | "engine-strict"
                    | "production"
                    | "dev"
                    | "optional"
                    | "omit-lockfile-registry-resolved"
            )
        });
        let target = match name {
            Some("git-tag-version") => Some(&mut options.git_tag_version),
            Some("ignore-scripts") => Some(&mut options.ignore_scripts),
            Some("force") => Some(&mut options.force),
            None if flag == "-f" => Some(&mut options.force),
            Some("commit-hooks") => Some(&mut options.commit_hooks),
            Some("sign-git-tag") => Some(&mut options.sign_git_tag),
            Some("sign-git-commit") => Some(&mut options.sign_git_commit),
            Some("strict-allow-scripts") => Some(&mut strict),
            Some("allow-same-version") => Some(&mut options.allow_same_version),
            Some("save") => Some(&mut save),
            Some("package-lock") => Some(&mut package_lock),
            Some("package-lock-only") => Some(&mut lock_only),
            Some("format-package-lock") => Some(&mut format_lock),
            Some("workspaces-update") => Some(&mut update),
            Some("json") => Some(&mut json),
            _ => None,
        };
        if target.is_some() || forwarded_key.is_some() {
            let value = inline.or_else(|| {
                iter.next_if(|s| {
                    matches!(s.as_str(), "true" | "false")
                        || name == Some("color") && *s == "always"
                        || matches!(name, Some("production" | "optional")) && *s == "null"
                })
                .map(String::as_str)
            });
            // nopt consumes the null alternative even after --no-.
            if let (Some(key @ ("production" | "optional")), Some("null")) = (name, value) {
                cli_flags.insert(key.into(), "null".into());
                continue;
            }
            let enabled = match value {
                None | Some("true") => positive,
                Some("false") => !positive,
                Some("always") if name == Some("color") => {
                    cli_flags.insert("color".into(), "always".into());
                    continue;
                }
                Some(_) => return Err(format!("EUSAGE: expected a boolean for {flag}")),
            };
            if let Some(target) = target {
                *target = enabled;
            }
            // npm exposes explicit switches to all release hooks, including
            // those that also set an option on the version operation itself.
            if let Some(key) = name.or((flag == "-f").then_some("force")) {
                cli_flags.insert(key.into(), enabled.to_string());
            }
            continue;
        }
        let level = match flag {
            "--silent" | "-s" => Some("silent"),
            "--quiet" | "-q" => Some("warn"),
            "--loglevel" => {
                let value =
                    inline.or_else(|| iter.next_if(|s| !s.starts_with('-')).map(String::as_str));
                Some(value.ok_or("EUSAGE: missing loglevel")?)
            }
            _ => crate::utils::cmd_list::log_shorthand(flag),
        };
        if let Some(level) = level {
            cli_flags.insert("loglevel".into(), level.to_owned());
            continue;
        }
        match arg.as_str() {
            "--allow-scripts" => {
                transient_policy = !iter
                    .next()
                    .ok_or("EUSAGE: missing --allow-scripts value")?
                    .is_empty()
            }
            s if s.starts_with("--allow-scripts=") => {
                transient_policy = s.len() > "--allow-scripts=".len()
            }
            _ if flag == "--script-shell" => {
                let value = inline
                    .or_else(|| iter.next().map(String::as_str))
                    .ok_or_else(|| format!("EUSAGE: expected value for {arg}"))?;
                let value = if value == "false" { "null" } else { value };
                cli_flags.insert("script-shell".into(), value.into());
            }
            s if s.starts_with('-') => {
                return Err(format!("EUSAGE: unsupported version option {s}"));
            }
            s if requested.is_none() => requested = Some(s),
            _ => return Err(super::help::usage_error("version", "")),
        }
    }
    // npm.js checks the project before listing versions or invoking the
    // release hooks. Keep the Git options independent of npmrc force.
    if exit.silent {
        cli_flags
            .entry("loglevel".into())
            .or_insert_with(|| "silent".into());
    }
    if json {
        cli_flags.insert("json".into(), "true".into());
    }
    let invalid = typed.apply(&mut cli_flags);
    let overrides;
    let diagnostics = if cli_flags.is_empty() {
        &cfg
    } else {
        overrides =
            modpkg_config::Config::load_with_cli(root, &cli_flags).map_err(|e| e.to_string())?;
        &overrides
    };
    exit.configure_output(diagnostics);
    options.silent = exit.silent;
    // Only an explicit shell selection changes release hook startup.
    if diagnostics.source("script-shell") == Some(modpkg_config::Source::Cli) {
        options.script_shell = diagnostics.script_shell().map(Into::into);
    }
    if !matches!(diagnostics.get("loglevel"), Some("silent" | "error")) {
        super::script_env::report_invalid(diagnostics, invalid);
    }
    super::script_env::report_legacy(diagnostics, &selection.args);
    crate::base_cmd::warn_force(diagnostics);
    super::run_script::engines::check_developer(root, diagnostics)?;
    if let Some(requested) = requested {
        // npm does not commit or tag individual workspace updates.
        if workspace.is_some() {
            if update && strict && !options.ignore_scripts {
                if transient_policy {
                    return Err("EALLOWSCRIPTS: --allow-scripts is not allowed in project-scoped installs. Use package.json or .npmrc instead.".into());
                }
                let review = update_workspaces::Review::prepare(&cfg, root)?;
                review.check(&selection.scope(args))?;
            }
            options.git_tag_version = false;
        }
        let mut env = if options.ignore_scripts {
            std::collections::BTreeMap::new()
        } else {
            super::script_env::script_env_for_selection(
                diagnostics,
                root,
                "version",
                workspace.is_some(),
            )
        };
        // Git preflight observes the effective log level even when there
        // are no lifecycle scripts or the level came from the environment.
        if diagnostics.get("loglevel") == Some("error") {
            env.insert("npm_config_loglevel".into(), "error".into());
        }
        let mut changed = vec![];
        let mut ranges = std::collections::BTreeMap::new();
        for (name, path) in &selection.targets {
            if let Some(name) = name {
                println!("{}", terminal_lines(name));
            }
            let new = modpkg_libnpmversion::version_with_env(path, requested, &options, &env)?;
            println!("{}{new}", terminal_lines(&options.tag_version_prefix));
            // reify.js saves a requested update even when save=false.
            // A workspace release supplies update: workspaces.
            if let Some(name) = name
                && path != root
                && update
                && (lock_only || package_lock || save)
            {
                if save {
                    let prefix = diagnostics.flat_save_prefix();
                    ranges.insert(name.as_str(), format!("{prefix}{new}"));
                }
                let loc = path
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_str()
                    .ok_or("Invalid workspace path")?
                    .replace('\\', "/");
                changed.push((name, loc, new));
            }
        }
        if !changed.is_empty() {
            let started = std::time::Instant::now();
            if lock_only {
                let owner = PackageJson::load(root)?;
                if owner.content.get("devEngines").is_none() {
                    super::run_script::engines::check(&owner.content, diagnostics, true, false)?;
                }
            }
            let mut report = String::new();
            save_workspace_ranges(root, ranges, |edits| {
                if !lock_only && !package_lock {
                    return Ok(());
                }
                let path = root.join("package-lock.json");
                if path.is_symlink() {
                    return Err("Refusing to update a symlinked lockfile".into());
                }
                if path.try_exists().map_err(|e| e.to_string())? {
                    let mut lock = PackageJson::load_file(&path)?;
                    let mut dirty = false;
                    for (name, loc, version) in changed {
                        // Without explicit save, refresh only workspace
                        // targets actually linked in the public graph.
                        let link = &lock.content["packages"][format!("node_modules/{name}")];
                        let linked = link["link"] == true && link["resolved"] == loc;
                        if (save || lock_only || linked)
                            && lock.content["packages"][&loc].is_object()
                        {
                            lock.content["packages"][&loc]["version"] = version.into();
                            dirty = true;
                        }
                    }
                    for (field, name, spec) in edits {
                        if lock.content["packages"][""][field][name].is_string() {
                            lock.content["packages"][""][field][name] = spec.into();
                            dirty = true;
                        }
                    }
                    if dirty {
                        update_lock_format(&mut lock.content, diagnostics)?;
                        report = save_workspace_lock(
                            root,
                            &mut lock,
                            lock_only,
                            format_lock,
                            diagnostics,
                            started,
                        )?;
                    }
                } else if lock_only {
                    report = create_workspace_lock(root, diagnostics, format_lock, started)?;
                }
                Ok(())
            })?;
            print!("{report}");
        }
    } else {
        let mut result = json!({});
        for (path, member) in selection
            .targets
            .iter()
            .filter(|(name, _)| name.is_some())
            .map(|(_, path)| (path.as_path(), true))
            .chain(std::iter::once((root, false)))
        {
            // listWorkspaces propagates read and JSON.parse errors, even
            // for an included root. Only list's final root read is optional.
            let pkg = match listed_manifest(path) {
                Ok(pkg) => pkg,
                Err(error) if member => return Err(error),
                Err(_) => continue,
            };
            // Version.list only catches readFile and JSON.parse. A parsed
            // null reaches the property read outside that catch.
            if pkg.is_null() {
                return Err("Cannot read properties of null (reading 'name')".into());
            }
            if listed_field(&pkg["name"]) && listed_field(&pkg["version"]) {
                // Version.list tests truthiness before ToPropertyKey.
                let name = modpkg_package_json::field_label(&pkg["name"])?;
                if name != "__proto__" {
                    result[name.as_ref()] = pkg["version"].clone();
                }
            }
        }
        // Match npm's version report. The npm field is the compatibility
        // target, while mod --version identifies the native executable.
        result["npm"] = super::script_env::NPM_VERSION.into();
        if let Some(versions) = runtime_versions() {
            if !matches!(diagnostics.get("loglevel"), Some("silent" | "error"))
                && let Some(node) = versions.get("node").and_then(|v| v.as_str())
                && let Some(warning) = engine_warning(node)
            {
                eprintln!("mod warn cli {warning}");
            }
            result.as_object_mut().unwrap().extend(versions);
        }
        super::pkg::normalize_projection(&mut result);
        if json {
            let fields = std::mem::take(result.as_object_mut().unwrap());
            crate::utils::exit_handler::print_json_object(fields)?;
        } else {
            let color = diagnostics.color_for_tty(std::io::stdout().is_terminal());
            println!("{}", inspect_default(&result, color));
        }
    }
    Ok(())
}

// reify.js _saveIdealTree saves a workspace edge as the released target
// version with savePrefix. Only update declarations owned by the root.
fn save_workspace_ranges<'a>(
    root: &std::path::Path,
    ranges: std::collections::BTreeMap<&'a str, String>,
    publish: impl FnOnce(Vec<(&'static str, &'a str, String)>) -> Result<(), String>,
) -> Result<(), String> {
    use modpkg_npm_package_arg::{Kind, resolve};

    if ranges.is_empty() {
        return publish(Vec::new());
    }
    let mut owner = PackageJson::load(root)?;
    let mut edits = Vec::new();
    for (name, spec) in ranges {
        for field in [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ] {
            let Some(raw) = owner.content[field][name].as_str() else {
                continue;
            };
            // Do not reinterpret explicit file, alias, or Git dependencies.
            if let Ok(request) = resolve(Some(name), raw, root)
                && matches!(request.kind, Kind::Version | Kind::Range | Kind::Tag)
            {
                owner.content[field][name] = spec.clone().into();
                edits.push((field, name, spec.clone()));
            }
        }
    }
    if edits.is_empty() {
        return publish(edits);
    }
    let text = owner.render()?;
    let mut original = String::new();
    owner
        .save_with(|_, bytes| {
            original = String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())?;
            Ok(text)
        })
        .map_err(|e| e.to_string())?;
    if let Err(error) = publish(edits) {
        // The manifest writer verifies that no intervening edit is lost.
        owner
            .save_with(|_, _| Ok(original))
            .map_err(|e| format!("{error}; could not restore package.json: {e}"))?;
        return Err(error);
    }
    Ok(())
}

fn save_workspace_lock(
    root: &std::path::Path,
    lock: &mut PackageJson,
    lock_only: bool,
    format_lock: bool,
    cfg: &modpkg_config::Config,
    started: std::time::Instant,
) -> Result<String, String> {
    // The release summary counts the ideal tree even when node_modules
    // is absent. The publication helper never creates that directory.
    let hidden = if lock_only {
        let sw = Shrinkwrap::from_json(lock.content.clone()).map_err(|e| e.to_string())?;
        Some(Arborist::load_from_shrinkwrap(sw, None).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let mut publish = || {
        lock.save_with(|data, previous| {
            if format_lock {
                let manifest =
                    std::fs::read(root.join("package.json")).map_err(|e| e.to_string())?;
                Shrinkwrap::render_formatted(data, &manifest, previous)
            } else {
                Shrinkwrap::render_compact(data)
            }
            .map_err(|e| e.to_string())
        })
        .map_err(|e| Error::new("EIO", e.to_string()))
    };
    if let Some(tree) = hidden {
        let report = super::install::lock_only_report(cfg, &tree, started)?;
        let arb = Arborist::new(root).with_install_strategy(super::ci::strategy(cfg)?);
        arb.save_lock_only_with_options(&tree, super::ci::options(cfg, false), publish)
            .map_err(|e| e.to_string())?;
        Ok(report)
    } else {
        publish().map_err(|e| e.to_string())?;
        Ok(String::new())
    }
}

// Version 2 mirrors the package table in a legacy dependency tree. Derive
// only that table so changing formats preserves custom package metadata.
fn update_lock_format(
    lock: &mut serde_json::Value,
    cfg: &modpkg_config::Config,
) -> Result<(), String> {
    let requested = super::ci::lockfile_version(cfg)?;
    let Some(from) = lock["lockfileVersion"].as_u64() else {
        return Ok(());
    };
    let to = match (from, requested) {
        (2, Some(3)) => 3,
        (3, Some(2)) => 2,
        _ => from,
    };
    let convert = from != to;
    let omit = cfg.get("omit-lockfile-registry-resolved") == Some("true");
    if !convert && !omit {
        return Ok(());
    }
    let sw = Shrinkwrap::from_json(lock.clone()).map_err(|e| e.to_string())?;
    let tree = Arborist::load_from_shrinkwrap(sw, None).map_err(|e| e.to_string())?;
    if omit {
        tree.omit_registry_urls(lock);
    }
    if !convert && from != 2 {
        return Ok(());
    }
    let mut legacy = tree
        .lockfile_with_version(Some(2))
        .map_err(|e| e.to_string())?;
    if !lock["dependencies"].is_null() && lock["dependencies"] != legacy["dependencies"] {
        return Err("EINVALIDLOCK: conflicting legacy dependency table".into());
    }
    if omit && to == 2 {
        legacy = tree
            .lockfile_for_install(Some(2), true)
            .map_err(|e| e.to_string())?;
    }
    if to == 2 && !legacy["dependencies"].is_null() {
        lock["dependencies"] = legacy["dependencies"].take();
    } else {
        lock.as_object_mut().unwrap().remove("dependencies");
    }
    if !convert {
        return Ok(());
    }
    lock["lockfileVersion"] = to.into();
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        let file = "package-lock.json";
        eprintln!("mod warn shrinkwrap Converting lock file ({file}) from v{from} -> v{to}");
    }
    Ok(())
}

// Lock-only reification needs registry manifests but no package extraction.
// Keep non-registry requests out of the registry fetcher.
fn create_workspace_lock(
    root: &std::path::Path,
    cfg: &modpkg_config::Config,
    format_lock: bool,
    started: std::time::Instant,
) -> Result<String, String> {
    use std::io::Write;

    let omit = cfg.get("omit-lockfile-registry-resolved") == Some("true");
    let arb = Arborist::new(root)
        .with_install_strategy(super::ci::strategy(cfg)?)
        .with_omit_registry_resolved(omit)
        .with_prefer_dedupe(cfg.get("prefer-dedupe") == Some("true"))
        .with_strict_peer_deps(super::ci::strict_peers(cfg))
        .with_force_peer_deps(cfg.get("force") == Some("true"))
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"));
    let arb = match cfg.get("allow-directory") {
        Some("none") => arb.with_locked_directories(None),
        Some("root") => arb.with_root_directories(None),
        None | Some("all") => arb,
        _ => return Err("EUSAGE: --allow-directory expects all, root or none".into()),
    };
    let manifest = PackageJson::load(root)?;
    let tree = arb
        .build_ideal_tree_at(manifest.content, None, &[], |edge| {
            use modpkg_npm_package_arg::{Kind, resolve};
            let spec = resolve(Some(&edge.name), &edge.spec, root)
                .map_err(|e| Error::new("EINVALIDSPEC", e.to_string()))?;
            if !matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag) {
                return Err(Error::new("EUNSUPPORTED", "Expected a registry dependency"));
            }
            modpkg_pacote::registry::manifest(cfg, &edge.name, &edge.spec)
                .map_err(|e| Error::new("EFETCH", e))
        })
        .map_err(|e| e.to_string())?;
    let version = super::ci::lockfile_version(cfg)?;
    let data = arb
        .lockfile_for_install(&tree, version, omit)
        .map_err(|e| e.to_string())?;
    let text = if format_lock {
        let owner = std::fs::read(root.join("package.json")).map_err(|e| e.to_string())?;
        Shrinkwrap::render_formatted(&data, &owner, &[])
    } else {
        Shrinkwrap::render_compact(&data)
    }
    .map_err(|e| e.to_string())?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".version-lock-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut temp = builder.tempfile_in(root).map_err(|e| e.to_string())?;
    temp.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let report = super::install::lock_only_report(cfg, &tree, started)?;
    arb.save_lock_only_with_options(&tree, super::ci::options(cfg, false), || {
        temp.persist_noclobber(root.join("package-lock.json"))
            .map_err(|e| Error::new("EIO", e.error.to_string()))?;
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(report)
}

// Version.list uses the truthiness of the raw value without converting
// it to a string. Assigning __proto__ on the plain result adds no own key.
fn listed_manifest(path: &std::path::Path) -> Result<serde_json::Value, String> {
    let data = std::fs::read(path.join("package.json")).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&data);
    if text.starts_with('\u{feff}') {
        // A leading BOM is valid for PackageJson::load but not JSON.parse.
        // Include the V8 prefix only if no manifest value would be exposed.
        let prefix = text.chars().take(10).collect::<String>();
        let preview = match prefix.split_once(':') {
            Some((_, rest)) if !matches!(rest.trim(), "" | "\"") => String::new(),
            _ => format!(", \"{prefix}\"..."),
        };
        return Err(format!(
            "Unexpected token '\u{feff}'{preview} is not valid JSON"
        ));
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn listed_field(field: &serde_json::Value) -> bool {
    use serde_json::Value;
    match field {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::String(value) => !value.is_empty(),
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::Array(_) | Value::Object(_) => true,
    }
}

// npm/cli lib/cli/entry.js checks the runtime already hosting npm. Only
// check an existing runtime report here. Native startup needs no Node.
fn engine_warning(node: &str) -> Option<String> {
    const SUPPORTED: &str = "^22.22.2 || ^24.15.0 || >=26.0.0";
    let opts = modpkg_node_semver::Options {
        loose: false,
        include_prerelease: true,
    };
    if modpkg_node_semver::satisfies_with(node, SUPPORTED, opts) {
        return None;
    }
    let npm = super::script_env::NPM_VERSION;
    let node = crate::utils::error_message::terminal(node);
    Some(format!(
        "npm v{npm} does not support Node.js {node}. This version of npm supports the following node versions: `{SUPPORTED}`. You can find the latest version at https://nodejs.org/."
    ))
}

fn runtime_versions() -> Option<serde_json::Map<String, serde_json::Value>> {
    let output = std::process::Command::new("node")
        .env_remove("NODE_OPTIONS")
        .args(["--print", "JSON.stringify(process.versions)"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_config_scan_respects_literal_operands() {
        let args = ["-m", "--userconfig", "--", "--globalconfig=literal"];
        assert!(config_files(&args.map(String::from)).unwrap().is_empty());
    }

    // npm/cli test/lib/cli/entry.js, using the observed runtime string.
    #[test]
    fn unsupported_node_version() {
        let warning = engine_warning("12.6.0").unwrap();
        assert!(warning.starts_with("npm v12.2.3 does not support Node.js 12.6.0."));
        assert!(warning.contains("^22.22.2 || ^24.15.0 || >=26.0.0"));
        assert!(engine_warning("not-a-version").is_some());
        assert!(engine_warning("22.22.2").is_none());
        assert!(engine_warning("24.15.0").is_none());
        assert!(engine_warning("26.0.0").is_none());
    }

    #[test]
    fn prerelease_node_versions() {
        for (version, supported) in [
            ("v27.0.0-alpha.0.0.0", true),
            ("v28.0.0-alpha.0.0.0", true),
            ("v27.0.0-rc.0", true),
            ("v26.0.0-alpha.0", false),
            ("v23.0.0-alpha.0", false),
        ] {
            let warning = engine_warning(version);
            if supported {
                assert_eq!(warning, None, "{version}");
            } else {
                let message = format!("does not support Node.js {version}.");
                assert!(warning.unwrap().contains(&message));
            }
        }
    }

    #[test]
    fn short_version_output() {
        let versions = json!({"test-version-no-args":"3.2.1","npm":"1.0.0","node":"1.0.0"});
        assert_eq!(
            inspect_default(&versions, false),
            "{ 'test-version-no-args': '3.2.1', npm: '1.0.0', node: '1.0.0' }"
        );
        assert_eq!(
            inspect_default(&json!({"npm":"1.0.0","node":"1.0.0"}), false),
            "{ npm: '1.0.0', node: '1.0.0' }"
        );
    }
}

//! Local and opt-in registry and Git npm exec, from npm/cli lib/commands/exec.js.
// Child argv is opaque. If it looks like it carries credentials, suppress
// the entire line so quoting, whitespace and separate values stay private.
fn notice_script(script: &str) -> &str {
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

pub fn exec(args: &[String]) -> Result<i32, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let index = crate::utils::cmd_list::exec_options_end(args);
    let mut cli_args = args.to_vec();
    if args.get(index).is_some_and(|arg| arg != "--") {
        cli_args.insert(index, "--".into())
    }
    let selection = super::workspaces::select_implicit(&cli_args)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or(&selection.targets[0].1);
    let mut cli = std::collections::BTreeMap::new();
    let args = selection.args.as_slice();
    let mut call = None;
    let mut yes = None;
    let mut packages = vec![];
    let mut rest = args;
    while let Some((arg, tail)) = rest.split_first() {
        let original = rest;
        rest = tail;
        match arg.as_str() {
            "--" => break,
            "--json" | "--json=true" | "--json=false" | "--no-json" => (),
            "--no" | "-n" | "--no-yes" | "--no-install" | "--yes=false" => yes = Some(false),
            "--yes=true" => yes = Some(true),
            "--yes" | "-y" => {
                if let Some((value, tail)) = rest.split_first()
                    && matches!(value.as_str(), "true" | "false")
                {
                    rest = tail;
                    yes = Some(value == "true");
                } else {
                    yes = Some(true);
                }
            }
            "--save-exact" | "--no-save-exact" | "-E" => {
                let mut enabled = arg != "--no-save-exact";
                if let Some((value, tail)) = rest.split_first()
                    && matches!(value.as_str(), "true" | "false")
                {
                    enabled ^= value == "false";
                    rest = tail;
                }
                cli.insert("save-exact".into(), enabled.to_string());
            }
            "--save-exact=true" | "--no-save-exact=false" => {
                cli.insert("save-exact".into(), "true".into());
            }
            "--save-exact=false" | "--no-save-exact=true" => {
                cli.insert("save-exact".into(), "false".into());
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
            // Execution needs a materialized tree and a saved cache manifest.
            // These options affect the project, never the isolated npx cache.
            "--no-save"
            | "--save"
            | "--save=false"
            | "--save=true"
            | "--package-lock-only"
            | "--no-package-lock-only"
            | "--package-lock-only=true"
            | "--package-lock-only=false"
            | "--dry-run"
            | "--dry-run=true"
            | "--dry-run=false"
            | "--no-dry-run" => (),
            "--ignore-scripts" | "--prefer-offline" | "--strict-allow-scripts" => {
                cli.insert(arg[2..].into(), "true".into());
            }
            "--loglevel" | "--registry" | "--cache" | "--fetch-retries" | "--fetch-timeout"
            | "--min-release-age" | "--allow-scripts" | "--allow-git" | "--allow-directory" => {
                let (value, tail) = rest
                    .split_first()
                    .filter(|(value, _)| !value.starts_with('-'))
                    .ok_or("EUSAGE: missing exec option value")?;
                rest = tail;
                cli.insert(arg[2..].into(), value.clone());
            }
            s if s.split_once('=').is_some_and(|(key, _)| {
                matches!(
                    key,
                    "--loglevel"
                        | "--registry"
                        | "--cache"
                        | "--fetch-retries"
                        | "--fetch-timeout"
                        | "--min-release-age"
                        | "--save-prefix"
                        | "--allow-scripts"
                        | "--allow-git"
                        | "--allow-directory"
                )
            }) =>
            {
                let (key, value) = s[2..].split_once('=').unwrap();
                cli.insert(key.into(), value.into());
            }
            "--offline" => {
                cli.insert("offline".into(), "true".into());
            }
            "--script-shell" => {
                let (shell, tail) = rest.split_first().ok_or("EUSAGE: missing shell")?;
                rest = tail;
                cli.insert("script-shell".into(), shell.clone());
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
                    packages.push(value.clone())
                } else {
                    call = Some(value.as_str())
                }
            }
            s if s.starts_with("--package=") => packages.push(s[10..].to_owned()),
            s if s.starts_with("--call=") => call = Some(&s[7..]),
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported exec option {s}")),
            _ => {
                rest = original;
                break;
            }
        }
    }
    if call.is_some() != rest.is_empty() || call == Some("") {
        return Err("EUSAGE: expected a command or --call".into());
    }
    let cfg = modpkg_config::Config::load_with_cli(prefix, &cli).map_err(|e| e.to_string())?;
    let env = super::script_env::script_env(&cfg, prefix, "exec");
    let mut notice = super::run_script::run_notices(&cfg);
    // libnpmexec reads the package at localPrefix even when runPath is a
    // workspace. Display deduplicates identical notices unless verbose.
    let title = modpkg_package_json::PackageJson::load(prefix)
        .and_then(|mut pkg| {
            pkg.normalize_steps(&["_id"], None)?;
            Ok(pkg.content)
        })
        .ok()
        .and_then(|pkg| pkg["_id"].as_str().map(|id| format!("{id} npx")))
        .unwrap_or_else(|| "npx".into());
    let mut banner = |script: &str| {
        notice(&title);
        notice(notice_script(script));
    };
    let mut fetched = None;
    for (workspace, path) in selection.targets {
        let location = if workspace.is_some() { &path } else { &cwd };
        let mut opts = modpkg_run_script::RunOptions::new(location, "npx");
        opts.env = env.clone();
        opts.script_shell = cfg
            .get("script-shell")
            .filter(|s| !s.is_empty())
            .map(Into::into);
        let mut local_specs = if packages.is_empty() {
            rest.to_vec()
        } else {
            packages.clone()
        };
        let count = if packages.is_empty() {
            1
        } else {
            packages.len()
        };
        // A self bin is project introspection, not a directory dependency.
        if cfg.get("allow-directory") == Some("none")
            && local_specs.iter().take(count).any(|raw| {
                modpkg_npm_package_arg::npa(raw, &path)
                    .is_ok_and(|spec| spec.kind == modpkg_npm_package_arg::Kind::Directory)
            })
        {
            return Err("EALLOWDIRECTORY: directory package execution disabled".into());
        }
        if yes.is_some() || cfg.offline() {
            for raw in local_specs.iter_mut().take(count) {
                if let Some(pin) = modpkg_libnpmexec::installed_tag(&path, raw, |name, tag| {
                    modpkg_npm_registry_fetch::validate_remote_url(cfg.registry_for(name))
                        .map_err(|e| e.to_string())?;
                    modpkg_pacote::registry::manifest(&cfg, name, tag)
                })? {
                    *raw = pin;
                }
            }
        }
        // Keep the original request for remote cache identity and diagnostics.
        let (local_packages, local_args) = if packages.is_empty() {
            (&packages[..], &local_specs[..])
        } else {
            (&local_specs[..], rest)
        };
        let missing =
            yes.is_some() && modpkg_libnpmexec::needs_install(&path, local_packages, local_args);
        if missing && yes == Some(false) {
            let wanted = if packages.is_empty() {
                &rest[..1]
            } else {
                &packages
            };
            return Err(format!(
                "npx canceled due to missing packages and no YES option: {}",
                wanted.join(", ")
            ));
        }
        if let Some(script) = call {
            banner(script);
        }
        let code = if missing {
            let implicit = packages.is_empty();
            let specs = if implicit { &rest[..1] } else { &packages };
            if specs.iter().all(|raw| {
                use modpkg_npm_package_arg::{Kind, npa};
                npa(raw, &path)
                    .is_ok_and(|s| matches!(s.kind, Kind::Version | Kind::Range | Kind::Tag))
            }) {
                // A command may recursively run mod exec. Never wait for an
                // execution lease held by this process's own parent command.
                let key = modpkg_libnpmexec::cache::cache_key(specs);
                let active = format!("MODPKG_EXEC_LOCK_{key}");
                if std::env::var_os(&active).is_some() {
                    return Err("ELOCKED: recursive exec of the same registry package set".into());
                }
                opts.env.insert(active, "1".into());
                cached(&cfg, specs, implicit, |dir, names, alias| {
                    let args = alias.filter(|_| implicit).map(|name| {
                        let mut selected = rest.to_vec();
                        selected[0] = name;
                        selected
                    });
                    modpkg_libnpmexec::exec_installed_with_notice(
                        &path,
                        opts,
                        dir,
                        names,
                        implicit && args.is_none(),
                        (call, args.as_deref().unwrap_or(rest)),
                        Some(&mut banner),
                    )
                })?
            } else {
                if fetched.is_none() {
                    fetched = Some(install(&cfg, specs)?);
                }
                let (dir, names) = fetched.as_ref().unwrap();
                modpkg_libnpmexec::exec_installed_with_notice(
                    &path,
                    opts,
                    dir.path(),
                    names,
                    implicit,
                    (call, rest),
                    Some(&mut banner),
                )?
            }
        } else {
            let cache = cfg.cache().with_file_name("_npx");
            modpkg_libnpmexec::exec_local_with_notice(
                &path,
                opts,
                local_packages,
                call,
                local_args,
                Some(&cache),
                Some(&mut banner),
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

/// Called only after a missing registry command and explicit CLI --yes.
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
    let save_prefix = if cfg.get("save-exact") == Some("true") {
        ""
    } else {
        cfg.get("save-prefix").unwrap_or("^")
    };
    cache.with_verified_command(
        (specs, save_prefix),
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
    let arb = Arborist::new(temp.path());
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

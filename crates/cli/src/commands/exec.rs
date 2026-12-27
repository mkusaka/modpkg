//! Local and opt-in registry and Git npm exec, from npm/cli lib/commands/exec.js.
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
            "--no" | "--no-install" | "--yes=false" => yes = Some(false),
            "--yes" | "-y" | "--yes=true" => yes = Some(true),
            // npm exec always materializes the temporary tree, even with dry-run.
            "--dry-run" | "--dry-run=true" | "--dry-run=false" | "--no-dry-run" => (),
            "--ignore-scripts" | "--prefer-offline" | "--strict-allow-scripts" => {
                cli.insert(arg[2..].into(), "true".into());
            }
            "--registry" | "--cache" | "--fetch-retries" | "--fetch-timeout"
            | "--min-release-age" | "--allow-scripts" | "--allow-git" => {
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
                    "--registry"
                        | "--cache"
                        | "--fetch-retries"
                        | "--fetch-timeout"
                        | "--min-release-age"
                        | "--allow-scripts"
                        | "--allow-git"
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
    let mut fetched = None;
    for (workspace, path) in selection.targets {
        let location = if workspace.is_some() { &path } else { &cwd };
        let mut opts = modpkg_run_script::RunOptions::new(location, "npx");
        opts.env = env.clone();
        opts.script_shell = cfg
            .get("script-shell")
            .filter(|s| !s.is_empty())
            .map(Into::into);
        let missing = yes.is_some() && modpkg_libnpmexec::needs_install(&path, &packages, rest);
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
        let code = if missing {
            let implicit = packages.is_empty();
            if fetched.is_none() {
                let specs = if implicit { &rest[..1] } else { &packages };
                fetched = Some(install(&cfg, specs)?);
            }
            let (dir, names) = fetched.as_ref().unwrap();
            modpkg_libnpmexec::exec_installed(&path, opts, dir.path(), names, implicit, call, rest)?
        } else {
            modpkg_libnpmexec::exec_with_options(&path, opts, &packages, call, rest)?
        };
        if code != 0 {
            return Ok(code);
        }
    }
    Ok(0)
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
    // npm exec skips the project manifest policy. Only named approvals in
    // configuration apply to the disposable dependency tree.
    for spec in cfg
        .get_all("allow-scripts")
        .iter()
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        root["allowScripts"][spec] = true.into();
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

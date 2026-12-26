//! Local and opt-in registry npm exec, from npm/cli lib/commands/exec.js.
pub fn exec(args: &[String]) -> Result<i32, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    // Once the executable is present, all remaining arguments belong to it.
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        match arg.as_str() {
            "--" => {
                index = args.len();
                break;
            }
            "--registry" | "--cache" | "--fetch-retries" | "--fetch-timeout"
            | "--min-release-age" | "--workspace" | "-w" | "--package" | "--call" | "-c"
            | "--script-shell" => index += 2,
            a if a.starts_with('-') => index += 1,
            _ => break,
        }
    }
    let mut cli_args = args.to_vec();
    if index < args.len() {
        cli_args.insert(index, "--".into())
    }
    let selection = super::workspaces::select(&cli_args)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or(&selection.targets[0].1);
    let mut cli = std::collections::BTreeMap::new();
    let args = selection.args.as_slice();
    let mut call = None;
    let mut yes = false;
    let mut packages = vec![];
    let mut rest = args;
    while let Some((arg, tail)) = rest.split_first() {
        let original = rest;
        rest = tail;
        match arg.as_str() {
            "--" => break,
            "--no" | "--no-install" | "--yes=false" => yes = false,
            "--yes" | "-y" | "--yes=true" => yes = true,
            "--ignore-scripts" | "--prefer-offline" => {
                cli.insert(arg[2..].into(), "true".into());
            }
            "--registry" | "--cache" | "--fetch-retries" | "--fetch-timeout"
            | "--min-release-age" => {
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
        let code = if yes && modpkg_libnpmexec::needs_install(&path, &packages, rest) {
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
fn install(
    cfg: &modpkg_config::Config,
    specs: &[String],
) -> Result<(tempfile::TempDir, Vec<String>), String> {
    use modpkg_arborist::{Arborist, Error};
    use modpkg_npm_package_arg::{Kind, npa};
    use serde_json::json;
    use std::path::Path;
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut root = json!({"private":true,"dependencies":{}});
    let mut names = vec![];
    for raw in specs {
        let spec = npa(raw, temp.path()).map_err(|_| "EUSAGE: expected a registry package")?;
        let name = spec
            .name
            .filter(|_| matches!(spec.kind, Kind::Range | Kind::Version | Kind::Tag))
            .ok_or("ENOTSUP: only registry packages can be installed for exec")?;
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
        modpkg_npm_registry_fetch::validate_remote_url(url)
            .map_err(|e| Error::new("ERESOLVED", e.to_string()))?;
        super::ci::extract_node(cfg, &root, node, dest)
    };
    let tree = arb
        .build_ideal_tree_with_bundles(
            root.clone(),
            None,
            &[],
            |edge| {
                modpkg_npm_registry_fetch::validate_remote_url(cfg.registry_for(&edge.name))
                    .map_err(|e| Error::new("EREGISTRY", e.to_string()))?;
                modpkg_pacote::registry::manifest(cfg, &edge.name, &edge.spec)
                    .map_err(|e| Error::new("EFETCH", e))
            },
            extract,
        )
        .map_err(|e| e.to_string())?;
    let mut options = super::ci::options(cfg, false);
    options.ignore_scripts = true;
    arb.reify_parallel(Some(tree), options, 8, extract)
        .map_err(|e| e.to_string())?;
    Ok((temp, names))
}

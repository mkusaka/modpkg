//! npm/cli lib/commands/init.js. Registry downloads require an explicit --yes.
use modpkg_config::Config;
use modpkg_package_json::PackageJson;
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

fn ask(label: &str, current: &str) -> Result<String, String> {
    print!("{label}: ");
    if !current.is_empty() {
        print!("({}) ", current.replace(char::is_control, ""))
    }
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?
        == 0
    {
        return Err("Canceled".into());
    }
    Ok(line.trim().into())
}

fn template(dir: &Path, cfg: &Config, yes: bool, silent: bool) -> Result<bool, String> {
    if !yes && !silent {
        println!("This utility will walk you through creating a package.json file.
It only covers the most common items, and tries to guess sensible defaults.

See `mod help init` for definitive documentation on these fields and exactly what they do.

Use `mod install <pkg>` afterwards to install a package and save it as a dependency in the package.json file.

Press ^C at any time to quit.");
    }
    let mut pkg = modpkg_init_package_json::prepare(dir, cfg, !yes, ask)?;
    let text = pkg.render()?;
    if !yes {
        println!("About to write to {}:\n\n{text}", pkg.filename.display());
        let response = ask("Is this OK?", "yes")?;
        if !response.is_empty() && !response.to_ascii_lowercase().starts_with('y') {
            println!("Aborted.");
            return Ok(false);
        }
    }
    pkg.save().map_err(|e| e.to_string())?;
    if yes && !silent {
        println!("Wrote to {}:\n\n{text}", pkg.filename.display())
    }
    Ok(true)
}

fn initializer_args(dir: &Path, args: &[String]) -> Result<Vec<String>, String> {
    let mut args = args.to_vec();
    let name = &args[0];
    let unsupported = || format!("EUNSUPPORTED: Unrecognized initializer: {name}");
    let package = if name.starts_with('@') && !name.contains('/') {
        let (scope, version) = name[1..].split_once('@').unwrap_or((&name[1..], ""));
        let base = format!("@{scope}/create");
        if version.is_empty() {
            base
        } else {
            format!("{base}@{version}")
        }
    } else {
        let spec = modpkg_npm_package_arg::npa(name, dir).map_err(|e| e.to_string())?;
        if spec.hosted.is_some() {
            let host = modpkg_hosted_git_info::from_url(name).ok_or_else(unsupported)?;
            let user = host.user.ok_or_else(unsupported)?;
            let project = format!("{user}/{}", host.project);
            if !name.contains(&project) {
                return Err(unsupported());
            }
            name.replacen(&project, &format!("{user}/create-{}", host.project), 1)
        } else {
            let name = spec
                .name
                .filter(|_| spec.registry == Some(true))
                .ok_or_else(unsupported)?;
            let pkg = if let Some((scope, name)) = name.split_once('/') {
                format!("{scope}/create-{name}")
            } else {
                format!("create-{name}")
            };
            format!("{pkg}@{}", spec.raw_spec)
        }
    };
    args[0] = package;
    Ok(args)
}

fn create(root: &Path, dir: &Path, cfg: &Config, args: &[String]) -> Result<bool, String> {
    let args = initializer_args(dir, args)?;
    let mut opts = modpkg_run_script::RunOptions::new(dir, "npx");
    opts.env = super::script_env::script_env(cfg, root, "init");
    opts.script_shell = cfg
        .get("script-shell")
        .filter(|s| !s.is_empty())
        .map(Into::into);
    if cfg.source("init-private") != Some(modpkg_config::Source::Default)
        && let Some(value @ ("true" | "false")) = cfg.get("init-private")
    {
        opts.env
            .insert("npm_config_init_private".into(), value.into());
    }
    // The project cannot opt into downloads on the user's behalf.
    let code = if cfg.source("yes") == Some(modpkg_config::Source::Cli)
        && cfg.get("yes") == Some("true")
        && modpkg_libnpmexec::needs_install(root, &[], &args)
    {
        let (dir, names) = super::exec::install(cfg, &args[..1])?;
        modpkg_libnpmexec::exec_installed(root, opts, dir.path(), &names, true, None, &args)?
    } else {
        modpkg_libnpmexec::exec_with_options(root, opts, &[], None, &args)?
    };
    if code != 0 {
        return Err(format!("Initializer failed with exit code {code}"));
    }
    Ok(true)
}

fn workspace_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let mut path = root.to_owned();
    for part in Path::new(raw).components() {
        match part {
            Component::CurDir => continue,
            Component::Normal(name) if name != ".git" && name != "node_modules" => path.push(name),
            _ => return Err("Invalid workspace directory".into()),
        }
        if path.is_symlink() {
            return Err("Symlinked workspace path".into());
        }
    }
    if path == root {
        return Err("Expected a workspace directory below the project root".into());
    }
    Ok(path)
}

pub fn init(args: &[String], _json: bool) -> Result<(), String> {
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let mut values = BTreeMap::new();
    let mut workspaces = vec![];
    let mut include_root = false;

    let mut silent = false;
    let mut initializer = vec![];
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        match flag {
            "-y" | "--yes" | "-f" | "--force" | "--json" => {
                let key = match flag {
                    "-y" | "--yes" => "yes",
                    "--json" => "json",
                    _ => "force",
                };
                values.insert(key.into(), value.unwrap_or("true").into());
            }
            "--no-yes" | "--no-force" | "--no-json" => {
                values.insert(flag[5..].into(), "false".into());
            }
            "-s" | "--silent" => silent = true,
            "--include-workspace-root" => include_root = value != Some("false"),
            "--no-include-workspace-root" => include_root = false,
            "--workspaces-update" | "--ignore-scripts" | "--strict-allow-scripts" | "--offline" => {
                values.insert(flag[2..].into(), value.unwrap_or("true").into());
            }
            "--no-workspaces-update" | "--no-ignore-scripts" | "--no-strict-allow-scripts" => {
                values.insert(flag[5..].into(), "false".into());
            }
            "--init-private" => {
                values.insert("init-private".into(), value.unwrap_or("true").into());
            }
            "--no-init-private" => {
                values.insert("init-private".into(), "false".into());
            }
            "--script-shell"
            | "--registry"
            | "--cache"
            | "--allow-git"
            | "--allow-scripts"
            | "--scope"
            | "--init-version"
            | "--init-author-name"
            | "--init-author-email"
            | "--init-author-url"
            | "--init-license"
            | "--init-type"
            | "-w"
            | "--workspace" => {
                let value = value
                    .or_else(|| iter.next().map(String::as_str))
                    .ok_or("EUSAGE: missing init option value")?;
                if matches!(flag, "-w" | "--workspace") {
                    workspaces.push(workspace_path(&cwd, value)?)
                } else {
                    values.insert(flag[2..].into(), value.into());
                }
            }
            "--" => {
                initializer.extend(iter.cloned());
                break;
            }
            s if s.starts_with('-') => return Err("EUSAGE: unsupported init option".into()),
            _ => initializer.push(arg.clone()),
        }
    }
    let cfg = Config::load_with_cli(&cwd, &values).map_err(|e| e.to_string())?;
    let yes = cfg.get("yes") == Some("true") || cfg.get("force") == Some("true");
    let update = !workspaces.is_empty()
        && initializer.is_empty()
        && cfg.get("workspaces-update") != Some("false");
    if update
        && cfg.get("strict-allow-scripts") == Some("true")
        && cfg.get("ignore-scripts") != Some("true")
        && matches!(
            cfg.source("allow-scripts"),
            Some(modpkg_config::Source::Cli | modpkg_config::Source::Environment)
        )
        && cfg.get("allow-scripts").is_some_and(|s| !s.is_empty())
    {
        return Err("EALLOWSCRIPTS: --allow-scripts is not allowed in project-scoped installs. Use package.json or .npmrc instead.".into());
    }
    let initialize = |dir: &Path| {
        if initializer.is_empty() {
            match template(dir, &cfg, yes, silent) {
                Err(e) if e == "Canceled" => {
                    if !silent {
                        eprintln!("mod warn init canceled");
                    }
                    Ok(false)
                }
                result => result,
            }
        } else {
            create(&cwd, dir, &cfg, &initializer)
        }
    };
    if (workspaces.is_empty() || include_root) && !initialize(&cwd)? {
        return Ok(());
    }
    if workspaces.is_empty() {
        return Ok(());
    }
    if cwd.join("package.json").is_symlink() {
        return Err("Refusing symlinked root manifest".into());
    }
    let mut root = PackageJson::load(&cwd).inspect_err(|e| {
        if e.starts_with("ENOENT") && !silent {
            eprintln!("mod warn init Missing package.json. Try with `--include-workspace-root`.");
        }
    })?;
    if root
        .content
        .get("workspaces")
        .is_some_and(|w| !w.is_array())
    {
        return Err("Expected workspace array".into());
    }
    let mut initialized = false;
    for path in workspaces {
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        if !initialize(&path)? || !path.join("package.json").is_file() {
            continue;
        }
        initialized = true;
        let existing = modpkg_map_workspaces::map_workspaces(&root.content, &cwd, &[])
            .map_err(|e| e.to_string())?;
        if existing.values().any(|p| p == &path) {
            continue;
        }
        let rel = path
            .strip_prefix(&cwd)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if root.content.get("workspaces").is_none() {
            root.content["workspaces"] = serde_json::json!([])
        }
        root.content["workspaces"]
            .as_array_mut()
            .ok_or("Expected workspace array")?
            .push(rel.into());
        modpkg_map_workspaces::map_workspaces(&root.content, &cwd, &[])
            .map_err(|e| e.to_string())?;
        root.save().map_err(|e| e.to_string())?;
    }
    if update && initialized {
        let mut flags = vec!["--no-audit".to_owned(), "--no-fund".to_owned()];
        for key in [
            "offline",
            "strict-allow-scripts",
            "ignore-scripts",
            "registry",
            "cache",
            "allow-git",
            "script-shell",
        ] {
            if let Some(value) = values.get(key) {
                flags.push(format!("--{key}={value}"));
            }
        }
        super::install::install("init", &flags)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializer_specs_and_arguments() {
        for (input, expected) in [
            ("react-app", "create-react-app@*"),
            ("@npmcli/something", "@npmcli/create-something@*"),
            ("@npmcli@foo", "@npmcli/create@foo"),
            ("@npmcli/something@foo", "@npmcli/create-something@foo"),
            ("npm/something", "npm/create-something"),
            ("@npmcli", "@npmcli/create"),
            ("something@next", "create-something@next"),
        ] {
            let args = vec![input.to_owned()];
            assert_eq!(initializer_args(Path::new("."), &args).unwrap(), [expected]);
        }
        for rest in [
            vec!["my-app"],
            vec!["my-path", "--some-option", "some-value"],
        ] {
            let mut args = vec!["react-app".to_owned()];
            args.extend(rest.iter().map(|s| s.to_string()));
            let result = initializer_args(Path::new("."), &args).unwrap();
            assert_eq!(result[0], "create-react-app@*");
            assert_eq!(result[1..], rest);
            assert_eq!(args[0], "react-app");
        }
    }
}

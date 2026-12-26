//! npm/cli lib/commands/init.js. Initializers must already be installed locally.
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

fn create(root: &Path, dir: &Path, cfg: &Config, args: &[String]) -> Result<bool, String> {
    let mut args = args.to_vec();
    let name = &args[0];
    args[0] = if name.starts_with('@') && !name.contains('/') {
        let (scope, version) = name[1..].split_once('@').unwrap_or((&name[1..], "*"));
        format!("@{scope}/create@{version}")
    } else {
        let spec = modpkg_npm_package_arg::npa(name, dir).map_err(|e| e.to_string())?;
        let name = spec
            .name
            .filter(|_| spec.registry == Some(true))
            .ok_or("EUNSUPPORTED: expected a locally installed initializer")?;
        let pkg = if let Some((scope, name)) = name.split_once('/') {
            format!("{scope}/create-{name}")
        } else {
            format!("create-{name}")
        };
        format!("{pkg}@{}", spec.raw_spec)
    };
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
    let code = modpkg_libnpmexec::exec_with_options(root, opts, &[], None, &args)?;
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
            "--no-workspaces-update" => (),
            "--init-private" => {
                values.insert("init-private".into(), value.unwrap_or("true").into());
            }
            "--no-init-private" => {
                values.insert("init-private".into(), "false".into());
            }
            "--script-shell"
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
    let initialize = |dir: &Path| {
        if initializer.is_empty() {
            template(dir, &cfg, yes, silent)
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
    let mut root = PackageJson::load(&cwd)?;
    if root
        .content
        .get("workspaces")
        .is_some_and(|w| !w.is_array())
    {
        return Err("Expected workspace array".into());
    }
    for path in workspaces {
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        if !initialize(&path)? || !path.join("package.json").is_file() {
            continue;
        }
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
    Ok(())
}

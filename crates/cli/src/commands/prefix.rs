//! Resolve the local prefix for the prefix and root commands.
use std::path::PathBuf;
pub fn local_prefix() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    modpkg_config::Config::local_prefix(&cwd, None).map_err(|e| e.to_string())
}

pub fn workspace_parent(prefix: &std::path::Path) -> Result<Option<(String, PathBuf)>, String> {
    // A normalized --prefix explicitly opts out of workspace discovery.
    if crate::utils::cmd_list::invocation_directory().is_some() {
        return Ok(None);
    }
    modpkg_config::Config::workspace_parent(prefix, None).map_err(|e| e.to_string())
}

/// Resolve npm's global package store without creating it.
pub fn display(args: &[String], modules: bool) -> Result<(), String> {
    let mut cli = std::collections::BTreeMap::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (key, value) = match arg.as_str() {
            "-g" | "--global" | "--global=true" => ("global", "true"),
            "--no-global" | "--global=false" => ("global", "false"),
            "--workspaces" | "--workspaces=true" => ("workspaces", "true"),
            "--no-workspaces" | "--workspaces=false" => ("workspaces", "false"),
            "--prefix" => ("prefix", it.next().ok_or("Missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => ("prefix", &s[9..]),
            "--location" => ("location", it.next().ok_or("Missing location")?.as_str()),
            s if s.starts_with("--location=") => ("location", &s[11..]),
            _ => return Err("EUSAGE: mod prefix | root [--global] [--prefix path]".into()),
        };
        if key == "location" && !matches!(value, "global" | "user" | "project") {
            return Err("Invalid location".into());
        }
        cli.insert(key.to_owned(), value.to_owned());
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let env = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let cfg = modpkg_config::Config::discover_from(&cwd, &env, &cli, None, None)
        .map_err(|e| e.to_string())?;
    let global = cfg.get("global") == Some("true") || cfg.get("location") == Some("global");
    if cfg.get("workspaces") == Some("false") && !cfg.get_all("workspace").is_empty() {
        return Err("Cannot use --no-workspaces and --workspace at the same time".into());
    }
    if global && cfg.get("workspaces") == Some("true") {
        return Err("Workspaces not supported for global packages".into());
    }
    // npm path.resolve is lexical and works for prefixes that do not exist.
    let mut path = PathBuf::new();
    let prefix = cfg.prefix().ok_or("Missing prefix")?;
    for component in cwd.join(prefix).components() {
        match component {
            std::path::Component::ParentDir => {
                path.pop();
            }
            std::path::Component::CurDir => {}
            part => path.push(part),
        }
    }
    if modules {
        if global && !cfg!(windows) {
            path.push("lib");
        }
        path.push("node_modules");
    }
    println!("{}", path.display());
    Ok(())
}

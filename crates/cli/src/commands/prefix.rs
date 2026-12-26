//! Resolve the local prefix for the prefix and root commands.
use std::path::PathBuf;
pub fn local_prefix() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    Ok(cwd
        .ancestors()
        .find(|dir| dir.join("package.json").is_file() || dir.join("node_modules").is_dir())
        .unwrap_or(&cwd)
        .to_owned())
}

// npm/cli workspaces/config/lib/index.js loadLocalPrefix. A parent project
// only owns this directory when its workspace patterns actually include it.
pub fn workspace_parent(prefix: &std::path::Path) -> Result<Option<(String, PathBuf)>, String> {
    if crate::utils::cmd_list::invocation_directory().is_some()
        || !prefix.join("package.json").is_file()
    {
        return Ok(None);
    }
    for parent in prefix.ancestors().skip(1) {
        let file = parent.join("package.json");
        if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Ok(pkg) = modpkg_package_json::PackageJson::load(parent) else {
            continue;
        };
        if pkg.content["workspaces"].is_null() {
            continue;
        }
        let members = modpkg_map_workspaces::map_workspaces(&pkg.content, parent, &[])
            .map_err(|e| e.to_string())?;
        if let Some((name, _)) = members.into_iter().find(|(_, p)| p == prefix) {
            return Ok(Some((name, parent.to_owned())));
        }
    }
    Ok(None)
}

/// Resolve npm's global package store without creating it.
pub fn display(args: &[String], modules: bool) -> Result<(), String> {
    let cfg = modpkg_config::Config::load(&local_prefix()?).map_err(|e| e.to_string())?;
    let mut global = cfg.get("global") == Some("true");
    let mut prefix = None;
    let mut workspaces = true;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-g" | "--global" | "--global=true" | "--location=global" => global = true,
            "--no-global" | "--global=false" | "--location=project" => global = false,
            "--no-workspaces" | "--workspaces=false" => workspaces = false,
            "--prefix" => prefix = Some(it.next().ok_or("Missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => prefix = Some(&s[9..]),
            _ => return Err("EUSAGE: mod prefix | root [--global] [--prefix path]".into()),
        }
    }
    let mut path = if let Some(p) = prefix {
        std::path::absolute(p).map_err(|e| e.to_string())?
    } else if global {
        PathBuf::from(cfg.get("prefix").ok_or("Missing global prefix")?)
    } else {
        let local = local_prefix()?;
        if workspaces && let Some((_, root)) = workspace_parent(&local)? {
            root
        } else {
            local
        }
    };
    if modules {
        if global && !cfg!(windows) {
            path.push("lib");
        }
        path.push("node_modules");
    }
    println!("{}", path.display());
    Ok(())
}

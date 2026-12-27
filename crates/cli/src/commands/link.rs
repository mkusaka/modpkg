//! Local directory and existing global package branches of npm link.
use modpkg_config::{Config, Source};
use modpkg_package_json::PackageJson;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn check(name: &str) -> Result<(), String> {
    if !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages
        || name.split('/').any(|part| {
            part.starts_with('.')
                || part.ends_with('.')
                || part.eq_ignore_ascii_case("node_modules")
                || part.contains(['\\', ':'])
        })
    {
        return Err("EINVALIDPACKAGENAME".into());
    }
    Ok(())
}

pub(super) fn directory(path: &Path) -> Result<(), String> {
    if path.is_symlink() {
        return Err(format!("Refusing symlink directory {}", path.display()));
    }
    fs::create_dir_all(path).map_err(|e| e.to_string())
}

pub(super) fn place(
    source: &Path,
    modules: &Path,
    global: bool,
    bins: bool,
    dry: bool,
) -> Result<String, String> {
    let source = source.canonicalize().map_err(|e| e.to_string())?;
    let manifest = PackageJson::load(&source)?.content;
    let name = manifest["name"]
        .as_str()
        .ok_or("Missing name in local package")?;
    check(name)?;
    let dest = modules.join(name);
    if source == dest || modules.is_symlink() || dest.parent().is_some_and(Path::is_symlink) {
        return Err("EINVALIDLOCATION".into());
    }
    if dest.is_symlink() && dest.canonicalize().ok().as_ref() == Some(&source) {
        return Ok(name.to_owned());
    }
    if dest.symlink_metadata().is_ok() {
        return Err(format!("EEXIST: {}", dest.display()));
    }
    if dry {
        return Ok(name.to_owned());
    }
    directory(modules)?;
    directory(dest.parent().ok_or("Invalid link target")?)?;
    if bins {
        let target = modpkg_bin_links::bin_target(&dest, global).map_err(|e| e.to_string())?;
        if target.is_symlink() {
            return Err("EINVALIDLOCATION: unexpected bin symlink".into());
        }
        for bin in modpkg_bin_links::get_paths(&dest, &manifest, global, global)
            .map_err(|e| e.to_string())?
        {
            if bin.symlink_metadata().is_ok() {
                return Err(format!("EEXIST: {}", bin.display()));
            }
        }
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&source, &dest).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&source, &dest).map_err(|e| e.to_string())?;
    if bins
        && let Err(e) =
            modpkg_bin_links::BinLinks::default().link(&dest, &manifest, global, global, false)
    {
        #[cfg(unix)]
        let _ = fs::remove_file(&dest);
        #[cfg(windows)]
        let _ = fs::remove_dir(&dest);
        return Err(e.to_string());
    }
    Ok(name.to_owned())
}

pub fn link(args: &[String], json: bool) -> Result<(), String> {
    let cfg = Config::load(Path::new(".")).map_err(|e| e.to_string())?;
    let mut prefix = None;
    let mut bins = cfg.get("bin-links") != Some("false");
    let mut dry = cfg.get("dry-run") == Some("true");
    let mut specs = vec![];
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--prefix" => prefix = Some(it.next().ok_or("Missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => prefix = Some(&s[9..]),
            "--no-bin-links" => bins = false,
            "--dry-run" => dry = true,
            "--ignore-scripts" | "--no-save" | "--offline" => {}
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported link option {s}")),
            s => specs.push(s),
        }
    }
    if prefix.is_none() && cfg.source("prefix") == Some(Source::Project) {
        return Err("Project-defined global prefix is not supported".into());
    }
    let prefix = PathBuf::from(
        prefix
            .or_else(|| cfg.get("prefix"))
            .ok_or("Missing prefix")?,
    );
    if !prefix.is_absolute() {
        return Err("Expected absolute prefix".into());
    }
    let base = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    if prefix.is_symlink() || base.is_symlink() {
        return Err("EINVALIDLOCATION: symlink prefix".into());
    }
    let global = base.join("node_modules");
    let local = super::prefix::local_prefix()?.join("node_modules");
    let mut linked = vec![];
    if specs.is_empty() {
        linked.push(place(Path::new("."), &global, true, bins, dry)?);
    }
    for arg in specs {
        let path = Path::new(arg);
        let source = if path.is_absolute() || arg.starts_with('.') || arg.starts_with("file:") {
            let source = PathBuf::from(arg.strip_prefix("file:").unwrap_or(arg));
            place(&source, &global, true, bins, dry)?;
            source
        } else {
            check(arg)?;
            let path = global.join(arg);
            if PackageJson::load(&path)?.content["name"] != arg {
                return Err("Package name mismatch".into());
            }
            path
        };
        linked.push(place(&source, &local, false, bins, dry)?);
    }
    if json {
        println!("{}", serde_json::json!({"linked":linked}));
    } else {
        for name in linked {
            println!("linked {name}");
        }
    }
    Ok(())
}

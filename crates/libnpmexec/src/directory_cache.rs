//! Directory specs are live links. Never copy the source, install its
//! dependencies, run its hooks or trust cached scripts as executable input.
use crate::{cache::cache_key, local::Directory, with_lock};
use modpkg_npm_package_arg::npa;
use serde_json::json;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

fn directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    if path.symlink_metadata()?.is_dir() {
        Ok(())
    } else {
        Err(io::Error::other("Expected an ordinary npm exec directory"))
    }
}

fn ensure_link(path: &Path, source: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_symlink() && path.canonicalize()? == source => Ok(false),
        Ok(_) => Err(io::Error::other("Unexpected npm exec directory link")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            std::os::unix::fs::symlink(source, path)?;
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(source, path)?;
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

/// Only the caller-selected package can supply the executable. Never add a
/// persistent, potentially modified .bin directory to the invocation's PATH.
pub(super) fn command(
    cache: &Path,
    local: &Directory,
    bin: &str,
    expected: &Path,
) -> io::Result<PathBuf> {
    let invalid = || io::Error::other("Invalid npm exec directory package");
    let name = local.pkg["name"].as_str().ok_or_else(invalid)?;
    if !npa(name, &local.root).is_ok_and(|s| s.name.as_deref() == Some(name)) {
        return Err(invalid());
    }
    let source = local.root.canonicalize()?;
    let raw = local.root.to_str().ok_or_else(invalid)?;
    let install = cache.join(cache_key(&[raw.to_owned()]));
    directory(cache)?;
    directory(&install)?;
    with_lock(&install.join("concurrency.lock"), |lost| {
        let modules = install.join("node_modules");
        directory(&modules)?;
        if let Some((scope, _)) = name.split_once('/') {
            directory(&modules.join(scope))?;
        }
        let link = modules.join(name);
        let created = ensure_link(&link, &source)?;
        let path = link.canonicalize()?;
        if path != source || lost.load(Ordering::Acquire) {
            return Err(io::Error::other("ECOMPROMISED"));
        }
        let manifest = install.join("package.json");
        let pkg = json!({
            "private": true,
            "dependencies": {(name): format!("file:{raw}")},
            "_npx": {"packages": [raw], "bins": crate::bins(&local.pkg)}
        });
        let bins = modules.join(".bin");
        directory(&bins)?;
        let file = if cfg!(windows) {
            bins.join(format!("{bin}.cmd"))
        } else {
            bins.join(bin)
        };
        let current = match manifest.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                let old: serde_json::Value = serde_json::from_slice(&fs::read(&manifest)?)?;
                if old["_npx"]["packages"] != pkg["_npx"]["packages"] {
                    return Err(invalid());
                }
                old == pkg
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            _ => return Err(invalid()),
        };
        if created || !current || !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
            let stage = tempfile::tempdir_in(&install)?;
            local.expose(stage.path()).map_err(io::Error::other)?;
            if lost.load(Ordering::Acquire) {
                return Err(io::Error::other("ECOMPROMISED"));
            }
            for entry in fs::read_dir(stage.path())? {
                let entry = entry?;
                fs::rename(entry.path(), bins.join(entry.file_name()))?;
            }
            let mut temp = tempfile::NamedTempFile::new_in(&install)?;
            serde_json::to_writer(&mut temp, &pkg)?;
            temp.persist(&manifest)?;
        }
        let executable = crate::self_bin(&path, &local.pkg, bin)
            .map_err(io::Error::other)?
            .ok_or_else(invalid)?;
        if executable != expected {
            return Err(invalid());
        }
        Ok(executable)
    })
}

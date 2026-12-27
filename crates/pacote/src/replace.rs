//! Existing-package replacement for FileFetcher. Keep the ordinary unpack
//! path restricted to fresh staging directories. Here, rename the old package
//! only after the new archive has passed every extraction and manifest check.
use crate::file::FileFetcher;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Error, ErrorKind},
    path::{Path, PathBuf},
};

fn regular_dir(dir: &Path) -> io::Result<bool> {
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        _ => Err(Error::other("expected an ordinary package directory")),
    }
}

fn manifest(root: &Path) -> io::Result<Value> {
    if !root.join("package.json").symlink_metadata()?.is_file() {
        return Err(Error::other("expected a regular package.json"));
    }
    let mut pkg = PackageJson::load(root).map_err(Error::other)?;
    pkg.normalize_steps(&["bundledDependencies", "bundleDependencies", "bin"], None)
        .map_err(Error::other)?;
    Ok(pkg.content)
}

/// Enumerate actual entries instead of joining bundle names or bin keys
/// supplied by a manifest onto filesystem paths.
fn retained(root: &Path, package: &Value) -> io::Result<Vec<PathBuf>> {
    if !regular_dir(root)? {
        return Ok(vec![]);
    }
    let bundles = package["bundleDependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<BTreeSet<_>>();
    let mut bins = BTreeSet::new();
    let mut keep = vec![];
    let mut packages = vec![];
    for entry in root.read_dir()? {
        let entry = entry?;
        let file = entry.file_name();
        let name = file
            .to_str()
            .ok_or_else(|| Error::other("invalid dependency name"))?;
        if name == ".bin" {
            continue;
        }
        if name.starts_with('@') && entry.file_type()?.is_dir() {
            for child in entry.path().read_dir()? {
                packages.push(PathBuf::from(&file).join(child?.file_name()));
            }
        } else {
            packages.push(PathBuf::from(file));
        }
    }
    for relative in packages {
        let name = relative
            .to_str()
            .ok_or_else(|| Error::other("invalid dependency name"))?
            .replace('\\', "/");
        if bundles.contains(name.as_str()) {
            let child = root.join(relative);
            if regular_dir(&child)? {
                let pkg = manifest(&child)?;
                if let Some(map) = pkg["bin"].as_object() {
                    for key in map.keys() {
                        bins.extend([key.clone(), format!("{key}.cmd"), format!("{key}.ps1")]);
                    }
                }
            }
        } else {
            keep.push(relative);
        }
    }
    let dir = root.join(".bin");
    if regular_dir(&dir)? {
        for entry in dir.read_dir()? {
            let file = entry?.file_name();
            if !file.to_str().is_some_and(|name| bins.contains(name)) {
                keep.push(PathBuf::from(".bin").join(file));
            }
        }
    }
    Ok(keep)
}

impl FileFetcher {
    /// Replace an existing, exclusively owned install directory. Preserve
    /// non-bundled dependencies and their shims; never follow old links.
    /// A collision with an incoming bundle leaves the original tree intact.
    pub fn replace_package(&self, dest: &Path) -> io::Result<Value> {
        if !regular_dir(dest)? {
            return Err(Error::new(ErrorKind::NotFound, "missing package directory"));
        }
        let dest = dest.canonicalize()?;
        if std::env::current_dir()?.canonicalize()?.starts_with(&dest)
            || dest.join(".git").symlink_metadata().is_ok()
        {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "refusing to replace a working tree",
            ));
        }
        let parent = dest
            .parent()
            .ok_or_else(|| Error::other("expected a package directory"))?;
        let old = manifest(&dest)?;
        let modules = Path::new("node_modules");
        let keep = retained(&dest.join(modules), &old)?;
        let txn = tempfile::tempdir_in(parent)?;
        let staged = txn.path().join("package");
        fs::create_dir(&staged)?;
        let result = self.extract(&staged)?;
        manifest(&staged)?;
        let backup = txn.path().join("previous");
        let mut moves = vec![(dest.clone(), backup.clone())];
        for relative in keep {
            let target = staged.join(modules).join(&relative);
            fs::create_dir_all(target.parent().unwrap())?;
            if target.try_exists()? {
                return Err(Error::new(
                    ErrorKind::AlreadyExists,
                    "incoming bundle conflicts with an installed dependency",
                ));
            }
            moves.push((backup.join(modules).join(relative), target));
        }
        moves.push((staged, dest));
        for (index, (from, to)) in moves.iter().enumerate() {
            if let Err(err) = fs::rename(from, to) {
                for (src, dst) in moves[..index].iter().rev() {
                    if let Err(rollback) = fs::rename(dst, src) {
                        return Err(Error::other(format!(
                            "rollback failed ({rollback}); original files retained in {}",
                            txn.keep().display()
                        )));
                    }
                }
                return Err(err);
            }
        }
        Ok(result)
    }
}

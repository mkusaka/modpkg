//! Prune the actual tree using the same reachability and omission flags as reify.
use crate::{Arborist, Error, Flags, ReifyOptions};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

fn io_error(e: io::Error) -> Error {
    Error::new("EIO", e.to_string())
}

impl Arborist {
    /// Only operate on actual entries under the root node_modules. Linked source
    /// trees can be inspected, but are never themselves removal targets.
    pub fn prune(&self, options: ReifyOptions, dry_run: bool) -> Result<Vec<String>, Error> {
        let tree = self.load_actual()?;
        let root = self.path.canonicalize().map_err(io_error)?;
        let flags = tree.calc_dep_flags(Flags::default());
        let mut removals = Vec::new();
        for (loc, node) in tree.inventory.iter() {
            let f = flags[loc];
            if !f.extraneous && !f.should_omit(options.omit) {
                if let Some(err) = node.errors.first() {
                    return Err(err.clone());
                }
                continue;
            }
            if !loc.starts_with("node_modules/") {
                continue;
            }
            super::reify::validate_parents(loc, |part| tree.inventory.get(part).is_some())?;
            let path = root.join(loc);
            let parent = path.parent().unwrap();
            if parent.canonicalize().map_err(io_error)? != parent {
                return Err(Error::new("EINVALIDLOCATION", loc));
            }
            removals.push(loc.to_owned());
        }
        removals.sort();
        if dry_run || removals.is_empty() {
            return Ok(removals);
        }
        let mut targets = HashSet::new();
        let mut bin_dirs = HashSet::new();
        for loc in &removals {
            let path = root.join(loc);
            if path.ancestors().skip(1).any(|p| targets.contains(p)) {
                continue;
            }
            let parent = path.parent().unwrap();
            let modules = if parent.ends_with("node_modules") {
                parent
            } else {
                parent.parent().unwrap()
            };
            bin_dirs.insert(modules.join(".bin"));
            targets.insert(path);
        }

        // Remove only symlinks which point inside the packages being removed.
        let mut paths = Vec::new();
        for dir in bin_dirs {
            if !dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            for entry in fs::read_dir(dir).map_err(io_error)? {
                let entry = entry.map_err(io_error)?;
                if entry.file_type().map_err(io_error)?.is_symlink()
                    && entry
                        .path()
                        .canonicalize()
                        .is_ok_and(|path| path.ancestors().any(|p| targets.contains(p)))
                {
                    paths.push(entry.path());
                }
            }
        }
        let hidden = root.join("node_modules/.package-lock.json");
        if hidden.symlink_metadata().is_ok_and(|m| m.is_file()) {
            paths.push(hidden);
        }
        paths.extend(targets);
        retire(&root, &paths)?;
        Ok(removals)
    }
}

fn retire(root: &Path, paths: &[PathBuf]) -> Result<(), Error> {
    let trash = root.join(format!(".modpkg-prune-{}", std::process::id()));
    fs::create_dir(&trash).map_err(io_error)?;
    for (i, path) in paths.iter().enumerate() {
        if let Err(error) = fs::rename(path, trash.join(i.to_string())) {
            for (j, previous) in paths[..i].iter().enumerate().rev() {
                fs::rename(trash.join(j.to_string()), previous).map_err(|e| {
                    Error::new(
                        "EIO",
                        format!("Rollback failed: {e}. Retired files at {}", trash.display()),
                    )
                })?;
            }
            fs::remove_dir(&trash).map_err(io_error)?;
            return Err(io_error(error));
        }
    }
    fs::remove_dir_all(&trash).map_err(io_error)
}

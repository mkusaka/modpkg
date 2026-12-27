//! Prune the actual tree using the same reachability and omission flags as reify.
use crate::{shrinkwrap::LockfileEditor, Arborist, Error, Flags, ReifyOptions, Tree};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

fn io_error(e: io::Error) -> Error {
    Error::new("EIO", e.to_string())
}

impl Arborist {
    /// Omission applies to disk only. Recompute reachability from the public
    /// lock so an omitted dev tree survives even when it was never installed.
    fn prune_lock(&self, root: &Path, actual: &Tree) -> Result<Option<LockfileEditor>, Error> {
        let shrinkwrap = root.join("npm-shrinkwrap.json");
        if !self.save || self.linked || shrinkwrap.try_exists().map_err(io_error)? {
            return Ok(None);
        }
        // Link targets and stores need the full reifier's placement decisions.
        let linked = |tree: &Tree| {
            tree.inventory.iter().any(|(loc, node)| {
                node.target.is_some()
                    || node.is_in_store()
                    || (!loc.is_empty() && !loc.starts_with("node_modules/"))
                    || (loc.is_empty() && !node.package["workspaces"].is_null())
            })
        };
        if linked(actual) {
            return Ok(None);
        }
        let mut editor = LockfileEditor::load(root)?;
        if !editor.loaded_from_disk || !matches!(editor.original_version, Some(2 | 3)) {
            return Ok(None);
        }
        let lock = crate::Shrinkwrap::from_json(editor.data().clone())?;
        let manifest = actual.root().map(|node| node.package.clone());
        let tree = self.read_virtual(lock, manifest)?;
        if linked(&tree) {
            return Ok(None);
        }
        let mut changed = false;
        for (loc, flags) in tree.calc_dep_flags(Flags::default()) {
            if flags.extraneous && loc.starts_with("node_modules/") {
                let detached = loc
                    .match_indices("/node_modules/")
                    .any(|(i, _)| tree.inventory.get(&loc[..i]).is_none());
                if !detached {
                    editor.delete(loc);
                    changed = true;
                }
            }
        }
        Ok(changed.then_some(editor))
    }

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
        if dry_run {
            return Ok(removals);
        }
        let lock = self.prune_lock(&root, &tree)?;
        if removals.is_empty() {
            if let Some(editor) = lock {
                editor.save(None, None)?;
            }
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
        retire(&root, &paths, lock.as_ref())?;
        Ok(removals)
    }
}

fn retire(root: &Path, paths: &[PathBuf], lock: Option<&LockfileEditor>) -> Result<(), Error> {
    let trash = root.join(format!(".modpkg-prune-{}", std::process::id()));
    fs::create_dir(&trash).map_err(io_error)?;
    let mut moved = 0;
    let result: Result<(), Error> = (|| {
        for path in paths {
            fs::rename(path, trash.join(moved.to_string())).map_err(io_error)?;
            moved += 1;
        }
        if let Some(editor) = lock {
            editor.save(None, None)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        for (j, previous) in paths[..moved].iter().enumerate().rev() {
            fs::rename(trash.join(j.to_string()), previous).map_err(|e| {
                Error::new(
                    "EIO",
                    format!("Rollback failed: {e}. Retired files at {}", trash.display()),
                )
            })?;
        }
        fs::remove_dir(&trash).map_err(io_error)?;
        return Err(error);
    }
    fs::remove_dir_all(&trash).map_err(io_error)
}

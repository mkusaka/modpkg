//! Prune the actual tree using the same reachability and omission flags as reify.
mod selected;

use crate::{shrinkwrap::LockfileEditor, Arborist, Error, Flags, ReifyOptions, Tree};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

fn io_error(e: io::Error) -> Error {
    Error::new("EIO", e.to_string())
}

// Only lock data may supply source provenance or extension pins.
fn installed_metadata(node: &crate::Node) -> crate::Node {
    let mut clean = node.clone();
    if let Some(pkg) = clean.package.as_object_mut() {
        for key in [
            "resolved",
            "_resolved",
            "integrity",
            "_integrity",
            "inBundle",
            "patched",
            "packageExtensionsApplied",
            "packageExtensionsHash",
            "npmExtensionApplied",
            "npmExtensionHash",
        ] {
            pkg.shift_remove(key);
        }
    }
    clean
}

// shrinkwrap.js retains a loaded public header for hidden-only saves.
// An editor synthesized from installed metadata is not a loaded lock.
fn retain_header(tree: &mut Tree, editor: Option<&LockfileEditor>) {
    let loaded = editor.filter(|e| e.loaded_from_disk);
    let data = loaded.map(LockfileEditor::data);
    let read = |key: &str| data.and_then(|d| d[key].as_str()).map(str::to_owned);
    tree.unsaved_header = Some([read("name"), read("version")]);
}

enum CachePolicy<'a> {
    Full {
        use_lock: bool,
        version: Option<u64>,
        indent: Option<&'a str>,
    },
    Selected(Option<serde_json::Value>),
}

impl Arborist {
    /// Omission applies to disk only. Recompute reachability from the public
    /// lock so an omitted dev tree survives even when it was never installed.
    fn prune_lock(
        &self,
        root: &Path,
        actual: &Tree,
        baseline: &mut Option<Tree>,
        refresh: impl FnOnce(&LockfileEditor, &mut Tree) -> bool,
    ) -> Result<Option<LockfileEditor>, Error> {
        let shrinkwrap = root.join("npm-shrinkwrap.json");
        if self.linked || shrinkwrap.try_exists().map_err(io_error)? {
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
        if !editor.loaded_from_disk {
            // Never replace an unreadable lock or infer source provenance
            // from package-supplied metadata in an installed directory.
            if editor.filename.try_exists().map_err(io_error)? {
                return Ok(None);
            }
            let flags = actual.calc_dep_flags(Flags::default());
            for (loc, node) in actual.inventory.iter() {
                if flags[loc].extraneous {
                    continue;
                }
                if !node.errors.is_empty()
                    || node.edges_out.values().any(|edge| {
                        (!edge.optional() && edge.missing())
                            || !modpkg_npm_package_arg::resolve(
                                Some(&edge.name),
                                &edge.raw_spec,
                                root,
                            )
                            .is_ok_and(|spec| spec.registry == Some(true))
                    })
                {
                    return Ok(None);
                }
                editor.add(&installed_metadata(node), flags[loc])?;
            }
            return Ok(Some(editor));
        }
        if !matches!(editor.original_version, Some(2 | 3)) {
            return Ok(None);
        }
        let lock = crate::Shrinkwrap::from_json(editor.data().clone())?;
        let manifest = actual.root().map(|node| node.package.clone());
        let mut tree = self.read_virtual(lock, manifest)?;
        if linked(&tree) {
            return Ok(None);
        }
        let mut changed = self.omit_registry_resolved && editor.omit_registry_urls(&tree);
        if self.save {
            changed |= actual
                .root()
                .is_some_and(|root| editor.refresh_pruned_root(root));
        }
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
        let save = changed || refresh(&editor, &mut tree);
        *baseline = Some(tree);
        Ok(save.then_some(editor))
    }

    /// Reify's packageLockOnly branch skips physical retirement entirely.
    /// The public lock still drops unreachable packages, independent of omit.
    pub fn prune_lock_only(&self, dry_run: bool, indent: Option<&str>) -> Result<Tree, Error> {
        self.prune_lock_only_with_version(dry_run, indent, None)
            .map(|(tree, _)| tree)
    }

    /// Explicit public format choices apply even when there is nothing to
    /// retire. A hidden lock always uses its own version and formatting.
    pub fn prune_lock_only_with_version(
        &self,
        dry_run: bool,
        indent: Option<&str>,
        version: Option<u64>,
    ) -> Result<(Tree, Option<u64>), Error> {
        let mut actual = self.load_actual()?;
        if dry_run {
            return Ok((actual, None));
        }
        let root = self.path.canonicalize().map_err(io_error)?;
        let mut baseline = None;
        // --no-save disables the public write, but packageLockOnly still
        // reads the existing lock to construct the hidden ideal graph.
        let editor = self.prune_lock(&root, &actual, &mut baseline, |_, _| true)?;
        let (ideal, validated) = match &mut baseline {
            Some(tree) => (tree, true),
            None => (&mut actual, false),
        };
        if !self.save || editor.as_ref().is_some_and(|e| e.loaded_from_disk) {
            retain_header(ideal, editor.as_ref());
        }
        let editor = editor.filter(|_| self.save);
        let flags = ideal.calc_dep_flags(Flags::default());
        let inert: indexmap::IndexSet<_> = ideal
            .inventory
            .iter()
            .filter(|(loc, _)| !loc.is_empty() && flags[*loc].extraneous)
            .map(|(loc, _)| loc.to_owned())
            .collect();
        // Without a validated public baseline only an empty package table
        // is safe. Do not take source provenance from installed manifests.
        let data = if validated || ideal.inventory.iter().len() == inert.len() + 1 {
            let mut hidden = ideal.hidden_lockfile_for(&flags, &inert)?;
            if self.omit_registry_resolved {
                ideal.omit_registry_urls(&mut hidden);
            }
            Some(hidden)
        } else {
            None
        };
        let original = editor.as_ref().and_then(|editor| editor.original_version);
        publish_locks(&root, data, || {
            if let Some(mut editor) = editor {
                editor.set_pruned_version(version)?;
                editor.save(version, indent)?;
            }
            Ok(())
        })?;
        Ok((baseline.unwrap_or(actual), original))
    }

    /// npm/cli reify.js saves the hidden ideal tree even in lock-only mode.
    /// The caller publishes the public lock atomically or returns an error,
    /// in which case the previous hidden lock is restored.
    pub fn save_lock_only(
        &self,
        ideal: &Tree,
        publish: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.save_lock_only_with_options(ideal, ReifyOptions::default(), publish)
    }

    /// Linked installations serialize the isolated layout, not the
    /// logical package table used for the public lock.
    pub fn save_lock_only_with_options(
        &self,
        ideal: &Tree,
        options: ReifyOptions,
        publish: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let inert = ideal.inert(options)?;
        self.save_checked_lock_only(ideal, options, &inert, publish)
    }

    /// Installation validates the ideal tree before preparing edits. Reuse
    /// that result so linked serialization cannot repeat engine warnings.
    pub fn save_checked_lock_only(
        &self,
        ideal: &Tree,
        options: ReifyOptions,
        inert: &indexmap::IndexSet<String>,
        publish: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        let modules = root.join("node_modules");
        if !modules.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return publish();
        }
        let data = self.lock_only_hidden(ideal, options, inert)?;
        publish_locks(&root, Some(data), publish)
    }

    /// Only retire installed entries under the project and its declared workspaces.
    /// Linked source trees are never themselves removal targets.
    pub fn prune(&self, options: ReifyOptions, dry_run: bool) -> Result<Vec<String>, Error> {
        self.prune_with_workspaces(options, dry_run, true)
    }

    pub fn prune_with_workspaces(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        enabled: bool,
    ) -> Result<Vec<String>, Error> {
        self.prune_with_snapshot(options, dry_run, enabled)
            .map(|(removed, _)| removed)
    }

    /// Return the exact pre-prune tree used for the removal decisions so
    /// callers can report versions and remaining funding without a second load.
    pub fn prune_with_snapshot(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        enabled: bool,
    ) -> Result<(Vec<String>, Tree), Error> {
        self.prune_with_lock_options(options, dry_run, enabled, true, None, None)
            .map(|(removed, tree, _)| (removed, tree))
    }

    /// Format and convert only the public lock. Return its previous version
    /// after a successful publication so the CLI can report conversions.
    pub fn prune_with_lock_options(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        enabled: bool,
        use_lock: bool,
        indent: Option<&str>,
        version: Option<u64>,
    ) -> Result<(Vec<String>, Tree, Option<u64>), Error> {
        let mut tree = self.load_actual()?;
        let root = self.path.canonicalize().map_err(io_error)?;
        if let Some(workspaces) = tree
            .root()
            .map(super::workspace_modules::workspace_paths)
            .filter(|paths| !paths.is_empty())
        {
            selected::check_modules(&root)?;
            let (removals, cache) = if enabled {
                selected::prepare(&root, &mut tree, None, true, options.omit, dry_run)?
            } else {
                selected::disabled(&root, &tree, &workspaces, options.omit, dry_run)?
            };
            return self.finish_prune(tree, root, removals, dry_run, CachePolicy::Selected(cache));
        }
        let retained = (!enabled).then(|| tree.non_workspace_closure());
        let flags = tree.calc_dep_flags(Flags::default());
        let mut removals = Vec::new();
        for (loc, node) in tree.inventory.iter() {
            let f = flags[loc];
            if !f.extraneous
                && !f.should_omit(options.omit)
                && retained.as_ref().is_none_or(|set| set.contains(loc))
            {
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
        let policy = CachePolicy::Full {
            use_lock,
            version,
            indent,
        };
        self.finish_prune(tree, root, removals, dry_run, policy)
    }

    /// Restrict the removal transaction to named workspace members. Return
    /// the original inventory, including entries left outside the selection.
    pub fn prune_selected(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        names: &[String],
        include_root: bool,
    ) -> Result<(Vec<String>, Tree), Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        selected::check_modules(&root)?;
        let mut tree = self.load_actual_force()?;
        let (removals, cache) = selected::prepare(
            &root,
            &mut tree,
            Some(names),
            include_root,
            options.omit,
            dry_run,
        )?;
        self.finish_prune(tree, root, removals, dry_run, CachePolicy::Selected(cache))
            .map(|(removed, tree, _)| (removed, tree))
    }

    fn finish_prune(
        &self,
        mut tree: Tree,
        root: PathBuf,
        mut removals: Vec<String>,
        dry_run: bool,
        policy: CachePolicy<'_>,
    ) -> Result<(Vec<String>, Tree, Option<u64>), Error> {
        removals.sort();
        if dry_run {
            return Ok((removals, tree, None));
        }
        let (use_lock, version, indent) = match &policy {
            CachePolicy::Full {
                use_lock,
                version,
                indent,
            } => (*use_lock, *version, *indent),
            CachePolicy::Selected(_) => (false, None, None),
        };
        // With no declared or installed packages npm still publishes the
        // root record. Do not infer that a missing dependency is resolved.
        let empty_project = matches!(policy, CachePolicy::Full { .. })
            && tree.inventory.iter().len() == 1
            && tree.root().is_some_and(|root| root.edges_out.is_empty())
            && root.join("package.json").is_file();
        let mut baseline = None;
        // --no-save still reads the public graph. Reuse source metadata
        // only after comparing the retained packages with that graph.
        let mut compact_cache = None;
        let create = self.save && (empty_project || !removals.is_empty());
        let mut lock = if use_lock && (create || root.join("package-lock.json").is_file()) {
            // Reformat a compact public lock on the next normal save,
            // but do not rewrite an otherwise untouched, mismatched graph.
            self.prune_lock(&root, &tree, &mut baseline, |editor, ideal| {
                if !self.save || empty_project || version.is_some() || indent.is_some() {
                    return true;
                }
                if !editor.indent.is_empty() || !root.join("package.json").is_file() {
                    return false;
                }
                retain_header(ideal, Some(editor));
                let cache = ideal.pruned_hidden(&tree, &removals);
                let matched = cache.is_some();
                compact_cache = Some(cache);
                matched
            })?
        } else {
            None
        };
        if matches!(policy, CachePolicy::Full { .. })
            && (!self.save || lock.as_ref().is_some_and(|e| e.loaded_from_disk))
        {
            retain_header(&mut tree, lock.as_ref());
            if let Some(ideal) = &mut baseline {
                retain_header(ideal, lock.as_ref());
            }
            if !self.save {
                lock = None;
            }
        }
        let retained_cache = || {
            let ideal = baseline.as_ref()?;
            let project = || ideal.pruned_hidden(&tree, &removals);
            let mut data = compact_cache.unwrap_or_else(project)?;
            if self.omit_registry_resolved {
                ideal.omit_registry_urls(&mut data);
            }
            Some(data)
        };
        let original = lock.as_ref().and_then(|editor| editor.original_version);
        if let Some(editor) = &mut lock {
            editor.set_pruned_version(version)?;
        }
        if removals.is_empty() && !matches!(policy, CachePolicy::Selected(Some(_))) {
            let cache = if empty_project && (lock.is_some() || !self.save) {
                Some(tree.hidden_lockfile()?)
            } else {
                retained_cache()
            };
            publish_locks(&root, cache, || {
                if let Some(editor) = lock {
                    editor.save(version, indent)?;
                }
                Ok(())
            })?;
            return Ok((removals, tree, original));
        }
        let mut targets = HashSet::new();
        let mut bin_dirs = HashSet::new();
        let mut paths = Vec::new();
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
            let bins = modules.join(".bin");
            if bins.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                let node = tree.inventory.get(loc).expect("removal from inventory");
                let owned = modpkg_bin_links::owned_local_paths(&path, &node.package);
                paths.extend(owned.map_err(io_error)?);
            }
            bin_dirs.insert(bins);
            targets.insert(path);
        }

        // Remove only symlinks which point inside the packages being removed.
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
        paths.sort();
        paths.dedup();
        let hidden = root.join("node_modules/.package-lock.json");
        let cacheable = match hidden.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                paths.push(hidden.clone());
                true
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            _ => false,
        };
        let data = if !cacheable {
            None
        } else if let CachePolicy::Selected(data) = policy {
            if data.is_none() {
                paths.retain(|path| path != &hidden);
            }
            data
        } else if tree.inventory.iter().len() == removals.len() + 1 {
            let flags = tree.calc_dep_flags(Flags::default());
            let inert = removals.iter().cloned().collect();
            Some(tree.hidden_lockfile_for(&flags, &inert)?)
        } else {
            retained_cache()
        };
        let cache = if let Some(data) = data {
            let reference = fs::read(root.join("package.json")).map_err(io_error)?;
            Some((data, reference))
        } else {
            None
        };
        paths.extend(targets);
        retire(&root, &paths, cache, || {
            if let Some(editor) = lock {
                editor.save(version, indent)?;
            }
            Ok(())
        })?;
        Ok((removals, tree, original))
    }
}

impl Tree {
    // Retain source metadata only from the validated public v2/v3 lock.
    // Never copy _resolved or _integrity out of installed package manifests.
    fn pruned_hidden(&self, actual: &Tree, removals: &[String]) -> Option<serde_json::Value> {
        let flags = self.calc_dep_flags(Flags::default());
        let mut inert = indexmap::IndexSet::new();
        for (loc, _) in self.inventory.iter() {
            if !loc.is_empty()
                && (actual.inventory.get(loc).is_none()
                    || removals.binary_search_by(|s| s.as_str().cmp(loc)).is_ok())
            {
                inert.insert(loc.to_owned());
            }
        }
        for (loc, installed) in actual.inventory.iter() {
            if loc.is_empty() || removals.binary_search_by(|s| s.as_str().cmp(loc)).is_ok() {
                continue;
            }
            let locked = self.inventory.get(loc)?;
            if flags[loc].extraneous
                || locked.version.is_none()
                || installed.version != locked.version
                || installed.package_name() != locked.package_name()
                || !locked.errors.is_empty()
                || locked.has_install_script() != installed.has_install_script()
                || modpkg_bin_links::bins(&locked.package)
                    != modpkg_bin_links::bins(&installed.package)
            {
                return None;
            }
            for key in [
                "dependencies",
                "optionalDependencies",
                "peerDependencies",
                "peerDependenciesMeta",
            ] {
                if !crate::diff::same_declarations(&installed.package[key], &locked.package[key]) {
                    return None;
                }
            }
        }
        self.hidden_lockfile_for(&flags, &inert).ok()
    }

    // Keep shared providers reached from the root without passing through a
    // workspace, independently of the original tree's omission flags.
    fn non_workspace_closure(&self) -> HashSet<&str> {
        let mut keep = HashSet::new();
        let mut todo = vec![""];
        while let Some(loc) = todo.pop() {
            let Some(node) = self.inventory.get(loc) else {
                continue;
            };
            if self.is_workspace(node) || !keep.insert(loc) {
                continue;
            }
            todo.extend(node.target.as_deref());
            todo.extend(node.edges_out.values().filter_map(|e| e.to.as_deref()));
        }
        keep
    }
}

fn publish_locks(
    root: &Path,
    data: Option<serde_json::Value>,
    publish: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let Some(data) = data else {
        return publish();
    };
    // Do not create node_modules or follow a symlink to write the cache.
    let modules = root.join("node_modules");
    if !modules.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return publish();
    }
    let hidden = modules.join(".package-lock.json");
    let paths = match hidden.symlink_metadata() {
        Ok(meta) if meta.is_file() => vec![hidden],
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        _ => return publish(),
    };
    let reference = match fs::read(root.join("package.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(io_error(error)),
    };
    retire(root, &paths, Some((data, reference)), publish)
}

fn retire(
    root: &Path,
    paths: &[PathBuf],
    cache: Option<(serde_json::Value, Vec<u8>)>,
    publish: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let trash = root.join(format!(".modpkg-prune-{}", std::process::id()));
    fs::create_dir(&trash).map_err(io_error)?;
    let mut moved = 0;
    let hidden = root.join("node_modules/.package-lock.json");
    let mut published = false;
    let result: Result<(), Error> = (|| {
        for path in paths {
            fs::rename(path, trash.join(moved.to_string())).map_err(io_error)?;
            moved += 1;
        }
        if let Some((data, reference)) = cache {
            Tree::write_hidden(&data, &trash, &reference)?;
            fs::hard_link(trash.join(".package-lock.json"), &hidden).map_err(io_error)?;
            published = true;
        }
        publish()
    })();
    if let Err(error) = result {
        if published {
            fs::remove_file(hidden).map_err(io_error)?;
        }
        for (j, previous) in paths[..moved].iter().enumerate().rev() {
            fs::rename(trash.join(j.to_string()), previous).map_err(|e| {
                Error::new(
                    "EIO",
                    format!("Rollback failed: {e}. Retired files at {}", trash.display()),
                )
            })?;
        }
        let staged = trash.join(".package-lock.json");
        if staged.is_file() {
            fs::remove_file(staged).map_err(io_error)?;
        }
        fs::remove_dir(&trash).map_err(io_error)?;
        return Err(error);
    }
    fs::remove_dir_all(&trash).map_err(io_error)
}

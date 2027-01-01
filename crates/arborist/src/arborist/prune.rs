//! Prune the actual tree using the same reachability and omission flags as reify.
mod lock_only;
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

/// A prune transaction and its pre-prune graph, with an optional filtered report.
///
/// The physical removal list is the existing Arborist API result. When a
/// whole-root prune disables workspaces, npm's reported filtered reify actions
/// exclude the separate workspace-only cleanup performed by the transaction.
pub struct PruneSnapshot {
    pub removed: Vec<String>,
    pub tree: Tree,
    pub filtered_removals: Option<Vec<String>>,
}

impl PruneSnapshot {
    fn new((removed, tree): (Vec<String>, Tree), filtered_removals: Option<Vec<String>>) -> Self {
        Self {
            removed,
            tree,
            filtered_removals,
        }
    }
}

#[derive(Clone, Copy)]
enum FreshHidden {
    Disabled,
    Saved,
    Headerless,
}

enum CachePolicy {
    Full { fresh_hidden: FreshHidden },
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
            return Ok(
                Self::populate_fresh_prune_editor(root, actual, &mut editor)?.then_some(editor),
            );
        }
        if !matches!(editor.original_version, Some(2 | 3)) {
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
        if let Some(project) = actual.root().filter(|_| changed) {
            editor.finish_empty_v2_prune(project);
        }
        *baseline = Some(tree);
        Ok(changed.then_some(editor))
    }

    // The same sanitized fresh table is used for saved metadata and for a
    // strictly in-memory, never-saved headerless projection.
    fn populate_fresh_prune_editor(
        root: &Path,
        actual: &Tree,
        editor: &mut LockfileEditor,
    ) -> Result<bool, Error> {
        let flags = actual.calc_dep_flags(Flags::default());
        for (loc, node) in actual.inventory.iter() {
            if flags[loc].extraneous {
                continue;
            }
            if !node.errors.is_empty()
                || node.edges_out.values().any(|edge| {
                    (!edge.optional() && edge.missing())
                        || !modpkg_npm_package_arg::resolve(Some(&edge.name), &edge.raw_spec, root)
                            .is_ok_and(|spec| spec.registry == Some(true))
                })
            {
                return Ok(false);
            }
            editor.add(&installed_metadata(node), flags[loc])?;
        }
        Ok(true)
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
        self.prune_with_report_snapshot(options, dry_run, enabled)
            .map(|snapshot| (snapshot.removed, snapshot.tree))
    }

    /// Like `prune_with_snapshot`, additionally retain the filtered reporting
    /// view when a whole-root prune disables workspaces. This view never
    /// participates in the physical removal or metadata transaction.
    pub fn prune_with_report_snapshot(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        enabled: bool,
    ) -> Result<PruneSnapshot, Error> {
        self.prune_report_snapshot(options, dry_run, enabled, FreshHidden::Disabled)
    }

    /// Opt in to a fresh hidden-lock projection for an ordinary saved local
    /// prune. A declined projection takes exactly the existing prune path.
    /// Callers must exclude unsaved, lock-only and non-hoisted CLI routes.
    pub fn prune_with_fresh_hidden_report_snapshot(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        enabled: bool,
    ) -> Result<PruneSnapshot, Error> {
        self.prune_report_snapshot(options, dry_run, enabled, FreshHidden::Saved)
    }

    /// Opt in only for a fresh whole-root unsaved prune. No public editor
    /// from this projection may reach the retirement transaction.
    pub fn prune_with_fresh_headerless_report_snapshot(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        enabled: bool,
    ) -> Result<PruneSnapshot, Error> {
        self.prune_report_snapshot(options, dry_run, enabled, FreshHidden::Headerless)
    }

    fn prune_report_snapshot(
        &self,
        options: ReifyOptions,
        dry_run: bool,
        enabled: bool,
        fresh_hidden: FreshHidden,
    ) -> Result<PruneSnapshot, Error> {
        let mut tree = self.load_actual()?;
        let root = self.path.canonicalize().map_err(io_error)?;
        if let Some(workspaces) = tree
            .root()
            .map(super::workspace_modules::workspace_paths)
            .filter(|paths| !paths.is_empty())
        {
            selected::check_modules(&root)?;
            let (removals, cache, filtered) = if enabled {
                let (removals, cache) =
                    selected::prepare(&root, &mut tree, None, true, options.omit, dry_run)?;
                (removals, cache, None)
            } else {
                let plan = selected::disabled(&root, &tree, &workspaces, options.omit, dry_run)?;
                (plan.removals, plan.cache, Some(plan.filtered))
            };
            return self
                .finish_prune(tree, root, removals, dry_run, CachePolicy::Selected(cache))
                .map(|transaction| PruneSnapshot::new(transaction, filtered));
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
        let fresh_hidden = if (match fresh_hidden {
            FreshHidden::Disabled => false,
            FreshHidden::Saved => self.save,
            FreshHidden::Headerless => !self.save,
        }) && enabled
            && !dry_run
            && options.ignore_scripts
            && (options.omit.dev ^ options.omit.optional)
            && !options.omit.peer
            && !options.omit.dev_optional
            && !options.omit.extraneous
            && !removals.is_empty()
            && tree.inventory.iter().len() > removals.len() + 1
            && removals.iter().all(|loc| {
                !flags[loc.as_str()].extraneous && flags[loc.as_str()].should_omit(options.omit)
            }) {
            fresh_hidden
        } else {
            FreshHidden::Disabled
        };
        self.finish_prune(
            tree,
            root,
            removals,
            dry_run,
            CachePolicy::Full { fresh_hidden },
        )
        .map(|transaction| PruneSnapshot::new(transaction, None))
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
    }

    fn finish_prune(
        &self,
        tree: Tree,
        root: PathBuf,
        mut removals: Vec<String>,
        dry_run: bool,
        policy: CachePolicy,
    ) -> Result<(Vec<String>, Tree), Error> {
        removals.sort();
        if dry_run {
            return Ok((removals, tree));
        }
        let mut baseline = None;
        let lock = if !self.save
            || matches!(policy, CachePolicy::Selected(_))
            || removals.is_empty() && !root.join("package-lock.json").is_file()
        {
            None
        } else {
            self.prune_lock(&root, &tree, &mut baseline)?
        };
        if removals.is_empty() && !matches!(policy, CachePolicy::Selected(Some(_))) {
            if let Some(editor) = lock {
                // Dropping an uninstalled optional peer changes the public
                // graph even if it removes no files. Rebuild a missing
                // private lock only from verified matching physical nodes;
                // do not replace an existing or unusable cache here.
                let modules = root.join("node_modules");
                let missing_hidden = modules.symlink_metadata().is_ok_and(|m| m.is_dir())
                    && modules
                        .join(".package-lock.json")
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
                let cache = (tree.inventory.iter().len() > 1 && missing_hidden)
                    .then(|| baseline.as_ref()?.pruned_hidden(&tree, &removals))
                    .flatten();
                if let Some(hidden) = cache {
                    let reference = fs::read(root.join("package.json")).map_err(io_error)?;
                    retire(&root, &[], Some(&editor), Some((hidden, reference)))?;
                } else {
                    editor.save(None, None)?;
                }
            }
            return Ok((removals, tree));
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
        let fresh_hidden = match &policy {
            CachePolicy::Full { fresh_hidden } => *fresh_hidden,
            CachePolicy::Selected(_) => FreshHidden::Disabled,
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
            baseline
                .as_ref()
                .and_then(|ideal| ideal.pruned_hidden(&tree, &removals))
                .or_else(|| match fresh_hidden {
                    FreshHidden::Disabled => None,
                    FreshHidden::Saved => {
                        self.fresh_prune_hidden(&root, &tree, &removals, lock.as_ref()?, false)
                    }
                    FreshHidden::Headerless if lock.is_none() && baseline.is_none() => {
                        self.fresh_headerless_prune_hidden(&root, &tree, &removals)
                    }
                    FreshHidden::Headerless => None,
                })
        };
        let cache = if let Some(data) = data {
            let reference = fs::read(root.join("package.json")).map_err(io_error)?;
            Some((data, reference))
        } else {
            None
        };
        paths.extend(targets);
        retire(&root, &paths, lock.as_ref(), cache)?;
        Ok((removals, tree))
    }

    fn fresh_prune_metadata_absent(root: &Path) -> bool {
        let missing = |path: &Path| {
            path.symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        let modules = root.join("node_modules");
        missing(&root.join("package-lock.json"))
            && missing(&root.join("npm-shrinkwrap.json"))
            && missing(&root.join("yarn.lock"))
            && missing(&modules.join(".package-lock.json"))
            && modules.symlink_metadata().is_ok_and(|meta| meta.is_dir())
            && modules.canonicalize().ok().as_ref() == Some(&modules)
    }

    // Do not load any public editor from disk for the unsaved path. Reset
    // constructs only an in-memory table; neither this table nor its root
    // metadata is ever saved publicly. The shared proof still rejects every
    // pre-existing lock and unverified installed entry.
    fn fresh_headerless_prune_hidden(
        &self,
        root: &Path,
        actual: &Tree,
        removals: &[String],
    ) -> Option<serde_json::Value> {
        if self.save || !Self::fresh_prune_metadata_absent(root) {
            return None;
        }
        let mut editor = LockfileEditor::reset(root, false).ok()?;
        if editor.loaded_from_disk {
            return None;
        }
        editor.original_version = None;
        if !Self::populate_fresh_prune_editor(root, actual, &mut editor).ok()? {
            return None;
        }
        let hidden = self.fresh_prune_hidden(root, actual, removals, &editor, true)?;
        Self::fresh_prune_metadata_absent(root).then_some(hidden)
    }

    // Only the already-authorized *fresh* sanitized table, never a hidden
    // cache, stale lock, Yarn pin, archive member or unobserved location.
    fn fresh_prune_hidden(
        &self,
        root: &Path,
        actual: &Tree,
        removals: &[String],
        editor: &LockfileEditor,
        headerless: bool,
    ) -> Option<serde_json::Value> {
        if self.save == headerless
            || self.linked
            || self.global_install
            || self.legacy_peer_deps
            || self.install_strategy != crate::InstallStrategy::Hoisted
            || self.patch_policy.is_some()
            || actual.original.is_some()
            || editor.loaded_from_disk
            || editor.original_version.is_some()
            || editor.filename != root.join("package-lock.json")
            || !Self::fresh_prune_metadata_absent(root)
        {
            return None;
        }

        // Keep the new projection limited to ordinary direct packages, with
        // no linked or nested placement, overrides, bundles or extensions.
        // No location from serialized lock data is used for a filesystem read.
        let unsupported = |pkg: &serde_json::Value| {
            [
                "workspaces",
                "overrides",
                "patched",
                "patches",
                "patchedDependencies",
                "packageExtensions",
                "packageExtensionsHash",
                "packageExtensionsApplied",
                "npmExtension",
                "npmExtensionHash",
                "npmExtensionApplied",
                "inBundle",
                "bundleDependencies",
                "bundledDependencies",
                "link",
                "hasShrinkwrap",
            ]
            .iter()
            .any(|key| pkg.get(*key).is_some())
        };
        let clean_metadata = |pkg: &serde_json::Value| {
            pkg.is_object()
                && !unsupported(pkg)
                && [
                    "resolved",
                    "_resolved",
                    "integrity",
                    "_integrity",
                    "extraneous",
                ]
                .iter()
                .all(|key| pkg.get(*key).is_none())
        };
        let manifest = &actual.root()?.package;
        let data = editor.data();
        if data["lockfileVersion"] != 3
            || data["requires"] != true
            || !["name", "version"].iter().all(|key| {
                manifest[*key].as_str().is_some_and(|s| !s.is_empty())
                    && manifest[*key] == data[*key]
            })
            || data.as_object()?.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "name"
                        | "version"
                        | "lockfileVersion"
                        | "requires"
                        | "packages"
                        | "dependencies"
                )
            })
            || !data["dependencies"].as_object()?.is_empty()
        {
            return None;
        }
        let packages = data["packages"].as_object()?;
        if packages.len() != actual.inventory.iter().len() || !packages.contains_key("") {
            return None;
        }
        for (loc, node) in actual.inventory.iter() {
            if node.target.is_some()
                || node.is_in_store()
                || node.inert()
                || !node.errors.is_empty()
                || unsupported(&node.package)
                || !clean_metadata(packages.get(loc)?)
                || node
                    .edges_out
                    .values()
                    .any(|edge| edge.missing() || !actual.edge_valid(edge))
            {
                return None;
            }
            if !loc.is_empty() {
                let name = loc.strip_prefix("node_modules/")?;
                let direct =
                    name.split_once('/')
                        .map_or(!name.starts_with('@'), |(scope, leaf)| {
                            scope.starts_with('@') && scope.len() > 1 && !leaf.contains('/')
                        });
                if !direct
                    || name.split('/').any(|part| {
                        part.is_empty()
                            || part.starts_with('.')
                            || part.contains(['\\', ':', '\0'])
                            || part.ends_with([' ', '.'])
                    })
                    || name != node.name
                    || name != node.package_name()
                {
                    return None;
                }
            }
            let path = root.join(loc);
            if !path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
                || path.canonicalize().ok().as_ref() != Some(&path)
                || !path
                    .join("package.json")
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_file())
            {
                return None;
            }
        }

        let lock = crate::Shrinkwrap::from_json(data.clone()).ok()?;
        lock.validate_install_format().ok()?;
        let mut ideal = self.read_virtual(lock, Some(manifest.clone())).ok()?;
        if headerless {
            ideal.retain_unsaved_header(None);
        }
        let hidden = ideal.pruned_hidden(actual, removals)?;
        let object = hidden.as_object()?;
        let header_valid = if headerless {
            object.len() == 3 && !object.contains_key("name") && !object.contains_key("version")
        } else {
            object.len() == 5
                && hidden["name"] == data["name"]
                && hidden["version"] == data["version"]
        };
        if !header_valid || hidden["lockfileVersion"] != 3 || hidden["requires"] != true {
            return None;
        }
        // The only accepted result is the exact live retained subset of the
        // sanitized public table. No root record, ghosts or new provenance.
        let retained = hidden["packages"].as_object()?;
        if retained.len() + removals.len() + 1 != packages.len()
            || actual.inventory.iter().any(|(loc, _)| {
                if loc.is_empty() || removals.binary_search_by(|r| r.as_str().cmp(loc)).is_ok() {
                    retained.contains_key(loc)
                } else {
                    retained.get(loc) != packages.get(loc)
                }
            })
        {
            return None;
        }
        Some(hidden)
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

fn retire(
    root: &Path,
    paths: &[PathBuf],
    lock: Option<&LockfileEditor>,
    cache: Option<(serde_json::Value, Vec<u8>)>,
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
        if let Some(editor) = lock {
            editor.save(None, None)?;
        }
        Ok(())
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

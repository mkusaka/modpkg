//! Materialize the linked plan without mutating the logical ideal tree.
pub(super) mod current;
mod scaffolds;
use super::{io_error, workspace, Arborist, Error, Path, PathBuf, ReifyOptions, Tree, Value};
use crate::arborist::{
    isolated_reifier::{IsolatedTree, OmittedLink},
    rebuild::Task,
};
pub(super) use scaffolds::Scaffolds;
use serde_json::json;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
};

pub(super) struct Layout<'a> {
    pub scaffolds: Scaffolds,
    pub plan: IsolatedTree,
    pub tree: &'a Tree,
    pub arb: &'a Arborist,
    pub options: ReifyOptions<'a>,
    pub project: &'a Value,
    pub declared: &'a BTreeSet<String>,
}

// Links must be relative to their final parent, including links between
// siblings in .store. Never resolve through an existing installation.
fn relative_target(location: &str, target: &str) -> PathBuf {
    let source = Path::new(location).parent().unwrap();
    let to = Path::new(target);
    let common = source
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut relative = PathBuf::new();
    for _ in source.components().skip(common) {
        relative.push("..");
    }
    relative.extend(to.components().skip(common));
    relative
}

pub(in crate::arborist) fn link(stage: &Path, location: &str, target: &str) -> Result<(), Error> {
    let relative = relative_target(location, target);
    let dest = stage.join(location);
    fs::create_dir_all(dest.parent().unwrap()).map_err(io_error)?;
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(relative, dest);
    #[cfg(windows)]
    let result = std::os::windows::fs::symlink_dir(relative, dest);
    result.map_err(io_error)
}

// A prior install can leave a dangling peer link in a surviving store
// slot. Require the exact computed internal route. Never copy an arbitrary
// symlink, descend through one, or include it in the logical hidden lock.
fn store_directory(root: &Path, path: &str, allow_missing: bool) -> bool {
    if !path.starts_with("node_modules/.store/")
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return false;
    }
    let mut dir = root.to_owned();
    for part in Path::new(path).components() {
        let std::path::Component::Normal(name) = part else {
            return false;
        };
        dir.push(name);
        match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return allow_missing,
            _ => return false,
        }
    }
    true
}

fn retain_omitted(root: &Path, stage: &Path, prior: &OmittedLink) -> Result<(), Error> {
    let Some((parent, _)) = prior.location.rsplit_once('/') else {
        return Ok(());
    };
    if !store_directory(root, &prior.owner, false)
        || !store_directory(root, parent, false)
        || !store_directory(root, &prior.target, true)
        || !store_directory(stage, &prior.owner, false)
        || !store_directory(stage, parent, true)
        || !store_directory(stage, &prior.target, true)
    {
        return Ok(());
    }
    let expected = relative_target(&prior.location, &prior.target);
    let Ok(previous) = fs::read_link(root.join(&prior.location)) else {
        return Ok(());
    };
    if previous.as_os_str() != expected.as_os_str() {
        return Ok(());
    }
    let absent = |path: &str| {
        stage
            .join(path)
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    if absent(&prior.location) && absent(&prior.target) {
        link(stage, &prior.location, &prior.target)?;
    }
    Ok(())
}

impl Layout<'_> {
    // npm 12's synthetic isolated root also participates in the dependency
    // rebuild queue under the explicit CLI override. Use only the same root
    // manifest and events already authorized by root_script. Never link its
    // bins here or synthesize an additional implicit node-gyp command.
    fn owner_task(&self) -> Option<Task> {
        if !self.arb.allow_all_scripts
            || !(self.options.run_root_scripts || self.arb.rebuild_linked_owner)
            || self.options.ignore_scripts
        {
            return None;
        }
        let mut manifest = self.tree.root()?.package.clone();
        if !["preinstall", "install", "postinstall"]
            .iter()
            .any(|event| manifest["scripts"][event].is_string())
        {
            return None;
        }
        manifest["bin"] = Value::Null;
        manifest["directories"] = Value::Null;
        manifest["gypfile"] = false.into();
        Some(Task {
            location: String::new(),
            path: self.arb.path.clone(),
            manifest,
            metadata: Value::Null,
            flags: Default::default(),
            link: false,
        })
    }

    pub(super) fn hidden_for(
        tree: &Tree,
        plan: &IsolatedTree,
        logical: &Value,
    ) -> Result<Value, Error> {
        let mut hidden = json!({"lockfileVersion":3,"requires":true,"packages":{}});
        let packages = &mut hidden["packages"];
        for (physical, source) in &plan.packages {
            if physical.starts_with("node_modules/.store/") {
                let (slot, _) = physical
                    .split_once("/node_modules/")
                    .ok_or_else(|| Error::new("EINVALIDLOCATION", physical))?;
                packages[slot] = json!({});
            }
            let mut entry = logical["packages"][source].clone();
            if let Some(obj) = entry.as_object_mut() {
                // Synthetic store nodes carry optional, but not the ideal
                // graph's development, peer or bundle provenance.
                if physical.starts_with("node_modules/.store/") {
                    if let Some(proxy) = plan.hidden_optional_sources.get(physical) {
                        if let Some(representative) = logical["packages"][proxy].as_object() {
                            if representative.get("optional") == Some(&Value::Bool(true)) {
                                if !obj.contains_key("optional") {
                                    obj.insert("optional".to_owned(), Value::Bool(true));
                                    crate::Shrinkwrap::order_metadata(obj);
                                }
                            } else {
                                obj.shift_remove("optional");
                            }
                        }
                    }
                    // npm's isolated proxy copies package metadata. A virtual
                    // node keeps integrity on the node, outside that metadata.
                    if tree
                        .original
                        .as_ref()
                        .and_then(|lock| lock.packages.get(source))
                        .is_some_and(|old| {
                            old.get("resolved") == obj.get("resolved")
                                && old.get("version") == obj.get("version")
                        })
                    {
                        obj.shift_remove("integrity");
                    }
                    for field in [
                        "dev",
                        "devOptional",
                        "peer",
                        "inBundle",
                        "bundleDependencies",
                        "bundledDependencies",
                    ] {
                        obj.shift_remove(field);
                    }
                }
                if tree
                    .inventory
                    .get(source)
                    .is_some_and(|node| node.package_name() != node.name)
                {
                    obj.shift_remove("name");
                }
            }
            packages[physical] = entry;
        }
        for (location, target) in &plan.links {
            packages[location] = json!({"resolved":target,"link":true});
            if target.starts_with("../") {
                // npm records the authorized sibling as well as the link.
                // Copy only ideal metadata. The target is never staged,
                // scanned for dependencies or added to the workspace set.
                let entry = &logical["packages"][target];
                if !entry.is_object() {
                    return Err(Error::new("EINVALIDLOCATION", target));
                }
                packages[target] = entry.clone();
            }
        }
        // npm/cli 7acc3775 #assignCommonProperties clears bundleDependencies
        // on local proxies as well as on store nodes. Keep the public lock intact.
        let local_proxy = |mut entry: Value| {
            if let Some(obj) = entry.as_object_mut() {
                obj.shift_remove("bundleDependencies");
            }
            entry
        };
        for location in &plan.workspaces {
            packages[location] = local_proxy(logical["packages"][location].clone());
        }
        // npm/cli 7acc3775 isolated-reifier.js builds local fsChildren before
        // filtering edges. A local proxy has neither dev/optional flags nor
        // the alias from its logical link. Never stage a link just for metadata.
        // An omitted local owner can itself declare another local target.
        // Follow only validated in-project file links in the ideal inventory,
        // without adding directories to the physical publication plan.
        let mut owners: Vec<_> = std::iter::once("")
            .chain(plan.workspaces.iter().map(String::as_str))
            .collect();
        let mut seen = HashSet::new();
        while let Some(owner) = owners.pop() {
            if !seen.insert(owner) {
                continue;
            }
            let Some(node) = tree.inventory.get(owner) else {
                continue;
            };
            for edge in node.edges_out.values() {
                if edge.workspace() {
                    continue;
                }
                // npm tests the resolved link, even for ./ and ../ requests.
                let Some(requested) = crate::arborist::local::edge_directory(edge) else {
                    continue;
                };
                let Some(target) = edge
                    .to
                    .as_deref()
                    .and_then(|to| tree.inventory.get(to))
                    .and_then(|link| link.target.as_deref())
                    .and_then(|loc| tree.inventory.get(loc))
                else {
                    continue;
                };
                let loc = target.location.as_str();
                if target.is_top()
                    && !target.inert()
                    && !tree.is_workspace(target)
                    && !loc.is_empty()
                    && requested == loc
                    && crate::arborist::isolated_reifier::check_local(loc).is_ok()
                {
                    let entry = crate::Shrinkwrap::meta_from_node(target, Default::default())?;
                    packages[loc] = local_proxy(entry);
                    owners.push(loc);
                }
            }
        }
        Ok(hidden)
    }

    // External leaves never enter the build queue. Report declarations
    // from the authorized manifest without traversing or modifying the
    // target. An explicit build still requires a supported execution path.
    fn run_sibling_hooks(&self) -> Result<Vec<Value>, Error> {
        let mut blocked = Vec::new();
        if self.options.ignore_scripts {
            return Ok(blocked);
        }
        let mut seen = HashSet::new();
        for target in self.plan.links.values() {
            let Some(name) = target.strip_prefix("../") else {
                continue;
            };
            if !seen.insert(target) {
                continue;
            }
            let node = self
                .tree
                .inventory
                .get(target)
                .ok_or_else(|| Error::new("EINVALIDLOCATION", target))?;
            let pkg = &node.package;
            let scripts =
                crate::install_scripts::get_install_scripts(pkg, None, Some(false), false, None);
            if scripts.is_empty() {
                continue;
            }
            let policy = self
                .arb
                .script_policy()
                .unwrap_or(&self.project["allowScripts"]);
            // The grant is rooted at the project. A bare package name
            // cannot approve or reject a local directory.
            let decision =
                crate::script_allowed::is_script_allowed(policy, &format!("file:{target}"), false);
            if !self.arb.allow_all_scripts && decision == Some(false) {
                continue;
            }
            if decision == Some(true) {
                // Both a source policy and the current command's directory
                // grant are required for a direct external lifecycle.
                let invalid = || Error::new("EINVALIDLOCATION", target);
                let root = self.tree.root().ok_or_else(invalid)?;
                let dirs = root.directories().ok_or_else(invalid)?;
                let (_, path) = dirs.sibling(target).ok_or_else(invalid)?;
                let link = self.arb.path.join("node_modules").join(name);
                let task = Task {
                    location: target.to_string(),
                    path: path.to_owned(),
                    manifest: pkg.clone(),
                    metadata: json!({"resolved": format!("file:{target}")}),
                    flags: Default::default(),
                    link: false,
                };
                // npm queues the target as a dependency. The prepare
                // event is listed during review but belongs to link builds.
                for event in ["preinstall", "install", "postinstall"] {
                    if !scripts.contains_key(event) {
                        continue;
                    }
                    if !dirs.allows_location(&self.arb.path, target)
                        || !link.is_symlink()
                        || link.canonicalize().ok().as_deref() != Some(path)
                        || !path
                            .join("package.json")
                            .symlink_metadata()
                            .is_ok_and(|m| m.is_file())
                    {
                        return Err(invalid());
                    }
                    task.run(self.arb, self.tree, event, self.options, None)?;
                }
                continue;
            }
            if self.arb.allow_all_scripts || self.options.strict_allow_scripts {
                return Err(Error::new("ENOTSUP", format!("External build at {target}")));
            }
            let root = std::path::absolute(&self.arb.path).map_err(io_error)?;
            let parent = root
                .parent()
                .ok_or_else(|| Error::new("EINVALIDLOCATION", target))?;
            blocked.push(json!({"name": pkg["name"], "version":pkg["version"],
                "path": parent.join(name), "scripts": scripts}));
        }
        Ok(blocked)
    }

    // npm/cli #9613 keeps Windows companion files on a POSIX checkout
    // when the corresponding executable still belongs to the package.
    // Never carry across a symlink or a shim for a removed executable.
    #[cfg(unix)]
    fn preserve_companion_shims(&self, stage: &Path, tasks: &[Task]) -> Result<(), Error> {
        let root = &self.arb.path;
        let manifests: HashMap<_, _> = tasks.iter().map(|t| (&t.path, &t.manifest)).collect();
        for (location, target) in &self.plan.links {
            let link = root.join(location);
            let modules = modpkg_bin_links::get_node_modules(&link).map_err(io_error)?;
            let Some(parent) = modules.parent() else {
                continue;
            };
            if parent != root && !self.declared.iter().any(|ws| root.join(ws) == parent) {
                continue;
            }
            let Some(manifest) = manifests.get(&root.join(target)) else {
                continue;
            };
            let bins = modules.join(".bin");
            if !modules.symlink_metadata().is_ok_and(|m| m.is_dir())
                || !bins.symlink_metadata().is_ok_and(|m| m.is_dir())
            {
                continue;
            }
            for bin in modpkg_bin_links::owned_local_paths(&link, manifest).map_err(io_error)? {
                for extension in [".cmd", ".ps1"] {
                    let mut name = bin.file_name().unwrap().to_owned();
                    name.push(extension);
                    let old = bins.join(&name);
                    let new = stage.join(bins.strip_prefix(root).unwrap()).join(name);
                    if old.symlink_metadata().is_ok_and(|m| m.is_file())
                        && new
                            .symlink_metadata()
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    {
                        fs::create_dir_all(new.parent().unwrap()).map_err(io_error)?;
                        workspace::copy_unselected(&old, &new, &bins)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn publish(
        &self,
        stage: &Path,
        mut tasks: Vec<Task>,
        mut hidden: Value,
        incremental: bool,
        omitted_links: &[OmittedLink],
        finish: impl FnOnce() -> Result<(), Error>,
    ) -> Result<Vec<Value>, Error> {
        let root = &self.arb.path;
        let active: BTreeSet<_> = self
            .plan
            .workspaces
            .iter()
            .chain(self.declared)
            .filter(|location| !incremental || !self.arb.outside_selection(location))
            .cloned()
            .collect();
        workspace::check(root, &active)?;
        let destination = tempfile::tempdir_in(stage).map_err(io_error)?;
        let dest = destination.path();
        fs::create_dir(dest.join("node_modules")).map_err(io_error)?;
        let mut reverse: HashMap<&str, Vec<&str>> = HashMap::new();
        for (physical, logical) in &self.plan.packages {
            reverse.entry(logical).or_default().push(physical);
        }
        // Detach nested packages first. A discarded duplicate must not remain
        // visible inside its old parent's private node_modules directory.
        tasks.sort_by_key(|t| std::cmp::Reverse(t.location.matches('/').count()));
        let mut installed = Vec::new();
        let mut seen = HashSet::new();
        for mut task in tasks {
            // A registry packument may declare a bin that is omitted from
            // the tarball manifest. BinLinks still validates each actual file.
            if !task.link && task.manifest["bin"].is_null() && !task.metadata["bin"].is_null() {
                task.manifest["bin"] = task.metadata["bin"].clone();
            }
            let location = &task.location;
            if task.link {
                let Some(target) = self
                    .tree
                    .inventory
                    .get(location)
                    .and_then(|n| n.target.as_ref())
                else {
                    continue;
                };
                if !self.plan.workspaces.contains(target) || !seen.insert(target) {
                    continue;
                }
                task.path = root.join(target);
            } else {
                let Some(paths) = reverse.get(location.as_str()) else {
                    // Archive members move with their package. They participate
                    // in rebuild queues, but have no separate store slot.
                    if self
                        .tree
                        .inventory
                        .get(location)
                        .is_some_and(|n| self.tree.is_archive_member(n))
                    {
                        for (idx, _) in location.rmatch_indices("/node_modules/") {
                            if let Some(parents) = reverse.get(&location[..idx]) {
                                for parent in parents {
                                    installed.push(Task {
                                        path: root.join(parent).join(&location[idx + 1..]),
                                        ..task.clone()
                                    });
                                }
                                break;
                            }
                        }
                        continue;
                    }
                    fs::remove_dir_all(&task.path).map_err(io_error)?;
                    self.scaffolds.detached(&task.path).map_err(io_error)?;
                    continue;
                };
                // A bundled package can also be required by a store entry.
                // Keep those two payloads independent, including lifecycle edits.
                for (index, physical) in paths.iter().enumerate() {
                    let target = dest.join(physical);
                    fs::create_dir_all(target.parent().unwrap()).map_err(io_error)?;
                    if index + 1 == paths.len() {
                        fs::rename(&task.path, &target).map_err(io_error)?;
                        self.scaffolds.detached(&task.path).map_err(io_error)?;
                        task.path = root.join(physical);
                    } else {
                        let base = task.path.canonicalize().map_err(io_error)?;
                        workspace::copy_unselected(&task.path, &target, &base)?;
                        installed.push(Task {
                            path: root.join(physical),
                            ..task.clone()
                        });
                    }
                }
            }
            installed.push(task);
        }
        for (location, target) in &self.plan.links {
            link(dest, location, target)?;
        }
        for prior in omitted_links {
            retain_omitted(root, dest, prior)?;
        }
        for path in active.difference(self.declared) {
            workspace::preserve_linked(root, dest, path)?;
        }
        if incremental || self.arb.clean_before_scripts {
            workspace::preserve_unmanaged(root, dest, self.declared, incremental)?;
        }
        workspace::retain_workspace_dirs(root, dest, &active)?;
        if let Some(selected) = self.arb.frozen_locations.as_ref().filter(|_| incremental) {
            // Out-of-scope workspaces remain at their original locations.
            // Retain their backing store without copying over a newly built slot.
            if !selected.contains("") || self.declared.difference(&active).next().is_some() {
                preserve_store(root, dest)?;
            }
            let partial = !self.declared.is_disjoint(&active) && !self.declared.is_subset(&active);
            if !selected.contains("") || partial {
                workspace::preserve_unselected(self.arb, dest, &mut hidden)?;
            }
        }
        if incremental {
            workspace::preserve_external_links(root, dest, self.declared)?;
            #[cfg(unix)]
            if !self.options.no_bin_links {
                self.preserve_companion_shims(dest, &installed)?;
            }
        }
        let mut unreviewed = Vec::new();
        workspace::publish(root, dest, &active, || {
            if !self.options.no_bin_links {
                let mut bins = modpkg_bin_links::BinLinks::default();
                let manifests: HashMap<_, _> =
                    installed.iter().map(|t| (&t.path, &t.manifest)).collect();
                for (location, target) in &self.plan.links {
                    if let Some(manifest) = manifests.get(&root.join(target)) {
                        bins.link(&root.join(location), manifest, false, false, false)
                            .map_err(io_error)?;
                    }
                }
            }
            // Workspace executables belong to the consuming links, never to
            // an arbitrary .bin directory next to a workspace source folder.
            for task in &mut installed {
                if task.link {
                    task.manifest["bin"] = Value::Null;
                    task.manifest["directories"] = Value::Null;
                }
            }
            // The isolated reifier creates owner links for bin placement.
            // They do not enter the dependency script queue by default.
            // A file: dependency is still subject to the normal review gate.
            if !self.arb.allow_all_scripts {
                installed.retain(|task| {
                    !task.link
                        || !self
                            .tree
                            .inventory
                            .get(&task.location)
                            .is_some_and(|node| self.tree.is_workspace(node))
                });
            }
            installed.extend(self.owner_task());
            unreviewed = self
                .tree
                .build_queues(
                    self.arb,
                    installed,
                    self.options,
                    &self.project["allowScripts"],
                )?
                .unreviewed_scripts;
            unreviewed.extend(self.run_sibling_hooks()?);
            let reference = fs::read(root.join("package.json")).map_err(io_error)?;
            Tree::write_hidden(&hidden, &root.join("node_modules"), &reference)?;
            finish()
        })?;
        Ok(unreviewed)
    }
}

pub(super) fn preserve_store(root: &Path, dest: &Path) -> Result<(), Error> {
    let old = root.join("node_modules/.store");
    let new = dest.join("node_modules/.store");
    match old.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() => {}
        _ => return Err(Error::new("EINVALIDLOCATION", "Invalid linked store")),
    }
    let base = root.canonicalize().map_err(io_error)?;
    if !old.canonicalize().map_err(io_error)?.starts_with(&base) {
        return Err(Error::new(
            "EINVALIDLOCATION",
            "Invalid linked store parent",
        ));
    }
    fs::create_dir_all(&new).map_err(io_error)?;
    for item in fs::read_dir(&old).map_err(io_error)? {
        let item = item.map_err(io_error)?;
        if !item.file_type().map_err(io_error)?.is_dir() {
            continue;
        }
        let target = new.join(item.file_name());
        if target
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            workspace::copy_unselected(&item.path(), &target, &base)?;
        } else if item.file_name().as_encoded_bytes().starts_with(b"@") {
            for slot in fs::read_dir(item.path()).map_err(io_error)? {
                let slot = slot.map_err(io_error)?;
                let to = target.join(slot.file_name());
                if slot.file_type().map_err(io_error)?.is_dir()
                    && to
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                {
                    workspace::copy_unselected(&slot.path(), &to, &base)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod metadata_tests {
    use super::*;
    use crate::{Flags, Shrinkwrap};

    #[test]
    fn equal_store_keys_take_optional_from_the_first_npm_proxy_only() {
        for last_optional in [true, false] {
            let mut packages = json!({
                "":{"name":"root","version":"1.0.0","workspaces":["a","b"],"dependencies":{"dual":"2.0.0"}},
                "a":{"name":"a","version":"1.0.0"},
                "b":{"name":"b","version":"1.0.0"},
                "node_modules/a":{"link":true,"resolved":"a"},
                "node_modules/b":{"link":true,"resolved":"b"},
                "node_modules/dual":{"version":"2.0.0","resolved":"https://example.invalid/dual-2.tgz"}
            });
            for (member, owner, optional) in [
                ("a", "holder", !last_optional),
                ("b", "other", last_optional),
            ] {
                let group = if optional {
                    "optionalDependencies"
                } else {
                    "devDependencies"
                };
                packages[member][group] = json!({owner:"1.0.0"});
                packages[format!("node_modules/{owner}")] = json!({
                    "version":"1.0.0","resolved":format!("https://example.invalid/{owner}.tgz"),
                    "dependencies":{"dual":"1.0.0","plugin":"1.0.0"}
                });
                for child in ["dual", "plugin"] {
                    let mut child_package = json!({"version":"1.0.0","resolved":format!("https://example.invalid/{child}.tgz")});
                    if child == "plugin" {
                        child_package["peerDependencies"] = json!({"dual":"1.0.0"});
                    }
                    packages[format!("node_modules/{owner}/node_modules/{child}")] = child_package;
                }
            }
            let lock = Shrinkwrap::from_json(
                json!({"lockfileVersion":3,"requires":true,"packages":packages}),
            )
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plan = tree
                .isolated_tree(Flags::default(), &Default::default())
                .unwrap();
            let hidden =
                Layout::hidden_for(&tree, &plan, &tree.hidden_lockfile().unwrap()).unwrap();
            for slot in ["dual", "plugin"] {
                let prefix = format!("node_modules/.store/{slot}@1.0.0-");
                let suffix = format!("/node_modules/{slot}");
                let entries: Vec<_> = hidden["packages"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .filter(|(k, _)| k.starts_with(&prefix) && k.ends_with(&suffix))
                    .collect();
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].1.get("optional").is_some(), last_optional);
            }
        }
    }
}

#[cfg(all(test, unix))]
mod omitted_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn retain_only_exact_internal_links_in_real_store_directories() {
        let old = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let root = old.path();
        let stage = dest.path();
        let prior = OmittedLink {
            owner: "node_modules/.store/parent/node_modules/parent".into(),
            location: "node_modules/.store/parent/node_modules/peer".into(),
            target: "node_modules/.store/peer/node_modules/peer".into(),
        };
        let expected = relative_target(&prior.location, &prior.target);
        let previous = root.join(&prior.location);
        let retained = stage.join(&prior.location);
        fs::create_dir_all(root.join(&prior.owner)).unwrap();
        fs::create_dir_all(root.join(&prior.target)).unwrap();
        fs::create_dir_all(stage.join(&prior.owner)).unwrap();
        let rejected = || {
            retain_omitted(root, stage, &prior).unwrap();
            assert!(retained.symlink_metadata().is_err());
        };
        rejected();
        for other in [
            "../../outside",
            "/tmp/other",
            "../../peer/node_modules/other",
        ] {
            symlink(other, &previous).unwrap();
            rejected();
            fs::remove_file(&previous).unwrap();
        }
        symlink(&expected, &previous).unwrap();
        retain_omitted(root, stage, &prior).unwrap();
        assert_eq!(fs::read_link(&retained).unwrap(), expected);
        assert!(!retained.exists());
        fs::remove_file(&retained).unwrap();

        let target = root.join(&prior.target);
        fs::remove_dir(&target).unwrap();
        symlink(stage, &target).unwrap();
        rejected();
        fs::remove_file(&target).unwrap();
        let source = root.join("node_modules/.store/parent");
        let moved = root.join("original");
        fs::rename(&source, &moved).unwrap();
        symlink(&moved, &source).unwrap();
        rejected();
    }
}

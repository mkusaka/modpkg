//! A linked installation is current only if its physical store, links, bins
//! and lock metadata all agree with an independently constructed ideal plan.
use super::{
    io_error, relative_target, Arborist, BTreeSet, Error, HashMap, HashSet, Layout, Path, PathBuf,
    ReifyOptions, Tree, Value,
};
use crate::{Flags, Shrinkwrap};
use indexmap::{IndexMap, IndexSet};
use modpkg_bin_links::{bin_target, bins, get_paths, owned_local_paths};
use std::{fs, io::Write, path::Component, time::SystemTime};

pub(in crate::arborist::reify) fn reuse(
    arb: &Arborist,
    tree: &Tree,
    options: ReifyOptions,
    declared: &BTreeSet<String>,
    inert: &IndexSet<String>,
    flags: &IndexMap<&str, Flags>,
) -> Result<bool, Error> {
    let root = &arb.path;
    let modules = root.join("node_modules");
    let path = modules.join(".package-lock.json");
    if tree.original.is_none() || !modules.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Ok(false);
    }
    let Ok(meta) = path.symlink_metadata() else {
        return Ok(false);
    };
    if !meta.is_file() {
        return Ok(false);
    }
    let Ok(stamp) = meta.modified() else {
        return Ok(false);
    };
    let Ok(bytes) = fs::read(&path) else {
        return Ok(false);
    };
    let Ok(mut previous) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    let plan =
        tree.isolated_tree_with_options(&root.canonicalize().map_err(io_error)?, options, inert)?;
    let layout = Layout {
        scaffolds: Default::default(),
        plan,
        tree,
        arb,
        options,
        project: &Value::Null,
        declared,
    };
    let logical = tree.hidden_lockfile_for(flags, inert)?;
    let expected = Layout::hidden_for(tree, &layout.plan, &logical)?;
    let transition = previous != expected;
    if transition {
        // The initial install writes integrity. On replay npm gets integrity
        // from the public lock, so the synthetic store entry no longer has it.
        // Accept only this precise, verified difference.
        for (physical, source) in &layout.plan.packages {
            if !physical.starts_with("node_modules/.store/") {
                continue;
            }
            if previous["packages"][physical]["integrity"].is_string()
                && previous["packages"][physical]["integrity"]
                    == logical["packages"][source]["integrity"]
                && expected["packages"][physical].get("integrity").is_none()
            {
                if let Some(entry) = previous["packages"][physical].as_object_mut() {
                    entry.shift_remove("integrity");
                }
            }
        }
        if previous != expected {
            return Ok(false);
        }
    }
    if layout.check_install(root, stamp).is_none() {
        return Ok(false);
    }
    if transition {
        let reference = fs::read(root.join("package.json")).map_err(io_error)?;
        let data = Shrinkwrap::render(&expected, &reference)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&modules).map_err(io_error)?;
        tmp.write_all(data.as_bytes()).map_err(io_error)?;
        tmp.as_file()
            .set_permissions(meta.permissions())
            .map_err(io_error)?;
        tmp.persist(path).map_err(|err| io_error(err.error))?;
    }
    if let Some(owner) = layout.owner_task() {
        tree.build_queues(arb, vec![owner], options, &Value::Null)?;
    }
    Ok(true)
}

// Only use paths derived from the validated plan. In particular a forged
// hidden lock must never authorize traversing a symlink inside the store.
fn directory(root: &Path, path: &Path) -> Option<()> {
    let mut current = root.to_owned();
    for part in path.strip_prefix(root).ok()?.components() {
        let Component::Normal(name) = part else {
            return None;
        };
        current.push(name);
        if !current.symlink_metadata().ok()?.is_dir() {
            return None;
        }
    }
    Some(())
}

fn manifest(root: &Path, path: &Path, stamp: SystemTime) -> Option<Value> {
    directory(root, path)?;
    let meta = path.join("package.json").symlink_metadata().ok()?;
    if !meta.is_file() || meta.modified().ok()? > stamp {
        return None;
    }
    super::super::read_manifest(path).ok()
}

impl Layout<'_> {
    fn check_install(&self, root: &Path, stamp: SystemTime) -> Option<()> {
        let original = self.tree.original.as_ref()?;
        let mut leaves = HashSet::new();
        let mut manifests = HashMap::new();
        let mut modules = HashSet::from([root.join("node_modules")]);
        for loc in self.plan.workspaces.iter().chain(self.declared) {
            let path = root.join(loc);
            let pkg = manifest(root, &path, stamp)?;
            modules.insert(path.join("node_modules"));
            manifests.insert(path, pkg);
        }
        for (physical, source) in &self.plan.packages {
            let node = self.tree.inventory.get(source)?;
            let prior = original.packages.get(source)?;
            if ["version", "integrity", "resolved", "patched"]
                .iter()
                .any(|k| prior[*k] != node.package[*k])
            {
                return None;
            }
            let path = root.join(physical);
            let mut pkg = manifest(root, &path, stamp)?;
            if pkg["name"] != node.package_name() || pkg["version"] != node.package["version"] {
                return None;
            }
            if pkg["bin"].is_null() {
                pkg["bin"] = node.package["bin"].clone();
            }
            leaves.insert(path.clone());
            manifests.insert(path, pkg);
        }
        for (logical, node) in self.tree.inventory.iter() {
            if !self.tree.is_archive_member(node) {
                continue;
            }
            let (parent, tail) = logical
                .rmatch_indices("/node_modules/")
                .map(|(i, _)| (&logical[..i], &logical[i + 1..]))
                .find(|(prefix, _)| self.plan.packages.values().any(|s| s == prefix))?;
            for (physical, _) in self
                .plan
                .packages
                .iter()
                .filter(|(_, s)| s.as_str() == parent)
            {
                let path = root.join(physical).join(tail);
                let pkg = manifest(root, &path, stamp)?;
                if pkg["name"] != node.package_name() || pkg["version"] != node.package["version"] {
                    return None;
                }
                leaves.insert(path.clone());
                manifests.insert(path, pkg);
            }
        }
        // A private node_modules inside a store payload would shadow its
        // linked dependencies. Include those package containers in the scan.
        modules.extend(leaves.iter().map(|path| path.join("node_modules")));
        for (loc, target) in &self.plan.links {
            let link = root.join(loc);
            directory(root, link.parent()?)?;
            if fs::read_link(&link).ok()? != relative_target(loc, target) {
                return None;
            }
            let payload = root.join(target);
            if !self.options.no_bin_links {
                check_bins(root, &link, &payload, manifests.get(&payload)?, &mut leaves)?;
            }
            leaves.insert(link);
        }
        if !self.options.no_bin_links {
            for (path, pkg) in manifests {
                if leaves.contains(&path) {
                    check_bins(root, &path, &path, &pkg, &mut leaves)?;
                }
            }
        }
        check_entries(root, modules, leaves)
    }
}

fn check_bins(
    root: &Path,
    path: &Path,
    payload: &Path,
    pkg: &Value,
    leaves: &mut HashSet<PathBuf>,
) -> Option<()> {
    if pkg["directories"]["bin"].is_string() {
        return None;
    }
    let names = bins(pkg);
    if names.is_empty() {
        return Some(());
    }
    directory(root, &bin_target(path, false).ok()?)?;
    for (_, source) in names {
        let file = payload.join(source);
        directory(root, file.parent()?)?;
        let meta = file.symlink_metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return None;
            }
        }
    }
    let paths = owned_local_paths(path, pkg).ok()?;
    if paths != get_paths(path, pkg, false, false).ok()? {
        return None;
    }
    leaves.extend(paths);
    Some(())
}

fn check_entries(
    root: &Path,
    modules: HashSet<PathBuf>,
    mut leaves: HashSet<PathBuf>,
) -> Option<()> {
    // Scan only package containers and bin directories. Files in the
    // package payload belong to the package and may include build outputs.
    let mut dirs = modules.clone();
    for path in leaves.clone() {
        for dir in path.ancestors().skip(1) {
            if modules.contains(dir) || leaves.contains(dir) {
                break;
            }
            if dir == root {
                return None;
            }
            dirs.insert(dir.to_owned());
            leaves.insert(dir.to_owned());
        }
    }
    for dir in dirs {
        if modules.contains(&dir)
            && dir
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            continue;
        }
        directory(root, &dir)?;
        for item in fs::read_dir(&dir).ok()? {
            let item = item.ok()?;
            let name = item.file_name();
            if modules.contains(&dir)
                && name.as_encoded_bytes().starts_with(b".")
                && name != ".bin"
                && name != ".store"
            {
                continue;
            }
            if leaves.contains(&item.path()) {
                continue;
            }
            // Incremental linked swaps retain non-package directories and
            // companion shims, so these are not grounds for another swap.
            if modules.contains(&dir)
                && !name.as_encoded_bytes().starts_with(b"@")
                && !name.as_encoded_bytes().starts_with(b".")
                && item.file_type().ok()?.is_dir()
                && item
                    .path()
                    .join("package.json")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                continue;
            }
            #[cfg(unix)]
            if dir.ends_with(".bin")
                && item.file_type().ok()?.is_file()
                && matches!(
                    item.path().extension().and_then(|s| s.to_str()),
                    Some("cmd" | "ps1")
                )
                && leaves.contains(&item.path().with_extension(""))
            {
                continue;
            }
            return None;
        }
    }
    Some(())
}

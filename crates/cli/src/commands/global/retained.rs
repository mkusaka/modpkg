//! A named global update can replace a parent without upgrading its
//! satisfying siblings. Preserve the existing directories and local edits.
use super::{io_error, leaf_manifest};
use modpkg_arborist::{Node, Tree};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Nested {
    // The registry can offer a newer owner with identical requests.
    // Validate its archive against the selected version before moving
    // any missing children into the older installed directory.
    staged_owner: Option<String>,
    // An empty directory still belongs to the owner. Attach individual
    // children so rollback also preserves the directory and its mode.
    empty_directory: bool,
    installed: BTreeMap<String, String>,
    staged: BTreeMap<String, String>,
    staged_dependencies: BTreeMap<String, Value>,
}

impl Nested {
    fn missing(&self) -> impl Iterator<Item = &String> {
        self.staged
            .keys()
            .filter(|name| !self.installed.contains_key(*name))
    }

    fn needs_transfer(&self) -> bool {
        self.missing().next().is_some()
    }
}

struct Commands {
    manifest: Value,
    owned: Vec<PathBuf>,
    missing: bool,
    link: bool,
}

enum Action {
    Keep,
    // A dangling entry has no installed version. The leaf stores the
    // selected offer and this action records the exact original link.
    Dangling(PathBuf),
    // Named updates retain the installed version. Update-all publishes
    // the checked offer. Validate each directory against its own version.
    CheckedOffer(String),
    Replace {
        version: String,
        require_unpinned: bool,
    },
    Executable(Commands),
}

pub(super) struct Leaf {
    version: String,
    dependencies: Value,
    hoisted: bool,
    nested: Option<Nested>,
    action: Action,
}

pub(super) type Leaves = BTreeMap<String, Leaf>;

impl Leaf {
    pub(super) fn replacing(&self) -> bool {
        matches!(self.action, Action::Replace { .. } | Action::Dangling(_))
    }

    pub(super) fn dangling(&self) -> bool {
        matches!(self.action, Action::Dangling(_))
    }

    fn staged_version(&self) -> &str {
        match &self.action {
            Action::CheckedOffer(version) | Action::Replace { version, .. } => version,
            _ => &self.version,
        }
    }

    fn retained(&self) -> bool {
        match &self.action {
            Action::Keep | Action::CheckedOffer(_) => true,
            Action::Replace { .. } | Action::Dangling(_) => false,
            Action::Executable(bin) => !bin.missing,
        }
    }

    fn commands(&self) -> Option<&Commands> {
        match &self.action {
            Action::Executable(bin) => Some(bin),
            _ => None,
        }
    }

    // A scope contains both retained and disposable package directories.
    // Check the staged version and the exact private placements separately
    // from the installed copies that a named update keeps.
    fn matches_scoped_offer(&self, path: &Path, name: &str) -> Result<bool, String> {
        let checked = match &self.action {
            Action::Keep => false,
            Action::CheckedOffer(_)
            | Action::Replace {
                require_unpinned: true,
                ..
            } => true,
            _ => return Ok(false),
        };
        let pkg = if let Some(children) = &self.nested {
            self.nested_manifest(
                path,
                name,
                children
                    .staged_owner
                    .as_deref()
                    .unwrap_or_else(|| self.staged_version()),
                &children.staged,
                Some(&children.staged_dependencies),
                false,
            )?
        } else if checked {
            leaf_manifest(path, name, self.staged_version())?
        } else {
            return self.matches(path, name);
        };
        Ok(pkg.is_some_and(|pkg| {
            !checked
                || (same_runtime_entries(&pkg, &self.dependencies)
                    && script_free_parent(&pkg, path))
        }))
    }

    fn matches(&self, path: &Path, name: &str) -> Result<bool, String> {
        if let Action::Dangling(expected) = &self.action {
            return Ok(
                dangling_target(path).is_some_and(|raw| raw.as_os_str() == expected.as_os_str())
            );
        }
        if let Some(bin) = self.commands() {
            let pkg = super::checked_manifest(path, name, &self.version, &bin.manifest)?;
            if modpkg_bin_links::owned_local_paths(path, &pkg).map_err(io_error)? != bin.owned {
                return Ok(false);
            }
            return Ok(ordinary_manifest(&pkg)
                && pkg["dependencies"] == self.dependencies
                && path
                    .join("node_modules")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        }
        if let Some(children) = &self.nested
            && (children.empty_directory || !children.installed.is_empty())
        {
            return Ok(self
                .nested_manifest(path, name, &self.version, &children.installed, None, false)?
                .is_some());
        }
        Ok(
            leaf_manifest(path, name, &self.version)?.is_some_and(|pkg| {
                pkg["dependencies"] == self.dependencies
                    && (!self.hoisted || ordinary_manifest(&pkg))
                    && (!matches!(
                        self.action,
                        Action::Replace {
                            require_unpinned: true,
                            ..
                        }
                    ) || unpinned(&pkg))
            }),
        )
    }

    // Return the manifest checked against this directory listing so
    // callers can validate script policy without reopening each file.
    fn nested_manifest(
        &self,
        path: &Path,
        name: &str,
        version: &str,
        children: &BTreeMap<String, String>,
        dependencies: Option<&BTreeMap<String, Value>>,
        check_scripts: bool,
    ) -> Result<Option<Value>, String> {
        let pkg = super::plain_manifest(path, name, version)?;
        let modules = path.join("node_modules");
        if !ordinary_manifest(&pkg)
            || pkg["dependencies"] != self.dependencies
            || !modules.symlink_metadata().map_err(io_error)?.is_dir()
        {
            return Ok(None);
        }
        let mut count = 0;
        for entry in fs::read_dir(&modules).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "EINVALIDLOCATION")?;
            let scoped;
            let members = if name.starts_with('@') {
                if !known_scope(children, &name) {
                    return Ok(None);
                }
                scoped = scope_members(&modules, &name)
                    .ok_or("EINVALIDLOCATION: changed private scope")?;
                scoped.as_slice()
            } else {
                std::slice::from_ref(&name)
            };
            for key in members {
                let Some(version) = children.get(key) else {
                    return Ok(None);
                };
                let expected = dependencies
                    .and_then(|deps| deps.get(key))
                    .unwrap_or(&Value::Null);
                let dir = modules.join(key);
                if !leaf_manifest(&dir, key, version)?.is_some_and(|pkg| {
                    ordinary_manifest(&pkg)
                        && &pkg["dependencies"] == expected
                        && (!check_scripts
                            || (no_runtime_entries(&pkg) && script_free_parent(&pkg, &dir)))
                }) {
                    return Ok(None);
                }
                count += 1;
            }
        }
        Ok((count == children.len()).then_some(pkg))
    }
}

// Never follow a broken link to authorize its replacement. Only an
// absent direct entry of this same physical package can be its target.
fn dangling_target(path: &Path) -> Option<PathBuf> {
    let modules = path.parent()?;
    let parent = modules.parent()?;
    if !cfg!(unix)
        || parent.canonicalize().ok()?.as_os_str() != parent.as_os_str()
        || !modules.symlink_metadata().ok()?.is_dir()
    {
        return None;
    }
    let raw = fs::read_link(path).ok()?;
    let file = raw.file_name()?;
    let target = parent.join(file);
    if raw.as_os_str() != target.as_os_str()
        && raw.as_os_str() != Path::new("..").join(file).as_os_str()
    {
        return None;
    }
    target
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        .then_some(raw)
}

fn unpinned(pkg: &Value) -> bool {
    pkg["integrity"].is_null() && pkg["_integrity"].is_null()
}

// A declared registry range is not proof of how an existing directory
// was installed. Leave explicit source markers and bundled trees alone.
fn ordinary_manifest(pkg: &Value) -> bool {
    [
        "resolved",
        "_resolved",
        "_from",
        "_requested",
        "_where",
        "link",
        "inBundle",
        "bundleDependencies",
        "bundledDependencies",
        "peerDependencies",
        "optionalDependencies",
    ]
    .iter()
    .all(|field| pkg[*field].is_null())
}

// A current standalone package can only be replaced if the prefix
// contains no dependency directory, not even an untracked symlink.
pub(super) fn standalone(path: &Path, pkg: &Value) -> bool {
    ordinary_manifest(pkg)
        && pkg["_integrity"].is_null()
        && no_runtime_entries(pkg)
        && path
            .join("node_modules")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// A registry response may abbreviate the scripts object. Check its
/// marker as well as the full declarations and reject any native build
/// file on disk, including a dangling link.
pub(super) fn script_free(pkg: &Value, path: Option<&Path>) -> bool {
    pkg["gypfile"] != true
        && modpkg_arborist::install_scripts::get_install_scripts(
            pkg,
            None,
            Some(true),
            pkg["hasInstallScript"] == true,
            None,
        )
        .is_empty()
        && path.is_none_or(|dir| {
            dir.join("binding.gyp")
                .symlink_metadata()
                .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        })
}

pub(super) fn script_free_parent(pkg: &Value, path: &Path) -> bool {
    ordinary_manifest(pkg)
        && unpinned(pkg)
        && pkg["bin"].is_null()
        && pkg["man"].is_null()
        && script_free(pkg, Some(path))
}

// A scope is part of one package name. Its physical directory must
// be absent or contain only validated retained members.
pub(super) fn direct_slot(name: &str, allow_scope: bool) -> bool {
    !name.contains('/')
        || (allow_scope
            && name.starts_with('@')
            && modpkg_validate_npm_package_name::validate(name).valid_for_new_packages
            && super::super::link::check(name).is_ok())
}

/// A named repair with scripts enabled can refresh the parent and add
/// missing plain branches if every existing sibling stays in its slot.
/// Return the number of distinct additions, not the number of requests.
pub(super) fn script_free_additions(
    prefix: &str,
    actual: &Tree,
    ideal: &Tree,
    repairs: &BTreeSet<(String, String)>,
) -> Option<usize> {
    if repairs.is_empty() {
        return None;
    }
    for (from, key) in repairs {
        let request = actual.inventory.get(from)?.edges_out.get(key)?;
        let added = ideal.inventory.get(&format!("{prefix}{key}"))?;
        if !direct_slot(key, true)
            || actual.inventory.get(&added.location).is_some()
            || actual.edge_error(request) != Some("MISSING")
            || !registry_request(ideal, added, from, key)
        {
            return None;
        }
    }
    let mut additions = 0;
    let mut names = BTreeSet::new();
    for (location, node) in ideal.inventory.iter() {
        let Some(name) = location.strip_prefix(prefix) else {
            continue;
        };
        // A missing direct version may coexist with a satisfying
        // private copy. Check both edges at the private location and
        // leave that copy out of the new placement count.
        if let Some((owner, key)) = name.split_once("/node_modules/") {
            let top = prefix.strip_suffix("/node_modules/")?;
            let installed = actual.inventory.get(location)?;
            let from = format!("{prefix}{owner}");
            let request = ideal.inventory.get(&from)?.edges_out.get(key)?;
            if !direct_slot(owner, true)
                || !direct_slot(key, true)
                || !repairs.contains(&(top.to_owned(), key.to_owned()))
                || !ideal.satisfied_by(request, installed)
                || installed.edges_in.len() != 1
                || !same_incoming(installed, node)
                || !registry_request(actual, installed, &from, key)
                || !staged_package(ideal, node)
                || !no_runtime_entries(&node.package)
                || !script_free(&node.package, None)
            {
                return None;
            }
            continue;
        }
        if !direct_slot(name, true) || !names.insert(name.to_ascii_lowercase()) {
            return None;
        }
        if let Some(old) = actual.inventory.get(location) {
            // A newer offer need not displace a satisfying sibling in a
            // named repair. The retention plan separately checks the
            // installed version against every request before moving it.
            if !node.package["bin"].is_null()
                || !ordinary_manifest(&old.package)
                || (old.version != node.version
                    && (!same_incoming(old, node)
                        || !registry_requests(actual, old)
                        || !staged_package(ideal, node)
                        || !old.package["bin"].is_null()
                        || !old.package["man"].is_null()
                        || !node.package["man"].is_null()
                        || !script_free(&old.package, None)
                        || !script_free(&node.package, None)))
            {
                return None;
            }
            continue;
        }
        // Each incoming request must be a known repair or come from
        // another new owner. Placement checks reachability and order.
        if !staged_package(ideal, node)
            || !node.package["man"].is_null()
            || !node.package["peerDependencies"].is_null()
            || !node.package["optionalDependencies"].is_null()
            || !script_free(&node.package, None)
            || !node.edges_in.iter().all(|edge| {
                repairs.contains(edge)
                    || (edge.0.starts_with(prefix) && actual.inventory.get(&edge.0).is_none())
            })
            // An existing sibling can satisfy a new request when its
            // registry slot is unchanged. The retention plan also checks
            // every incoming edge against the installed manifest.
            || !node.edges_out.iter().all(|(key, edge)| {
                let Some(to) = edge.to.as_deref() else {
                    return false;
                };
                to.strip_prefix(prefix) == Some(key.as_str())
                    && (actual.inventory.get(to).is_none()
                        || ideal.inventory.get(to).is_some_and(|target| {
                            registry_request(ideal, target, &node.location, key)
                        }))
            })
        {
            return None;
        }
        additions += 1;
    }
    Some(additions)
}

// A private repair can coexist with an invalid direct leaf only when
// no other package depends on it and its replacement stays in place.
fn independent_direct_leaf(top: &str, key: &str, actual: &Tree, ideal: &Tree) -> Option<()> {
    if !direct_slot(key, false) {
        return None;
    }
    let path = format!("{top}/node_modules/{key}");
    let old = actual.inventory.get(&path)?;
    let new = ideal.inventory.get(&path)?;
    let edge = actual.inventory.get(top)?.edges_out.get(key)?;
    (actual.edge_error(edge) == Some("INVALID")
        && old.edges_in.len() == 1
        && old.edges_out.is_empty()
        && new.edges_out.is_empty()
        && same_incoming(old, new)
        && unpinned(&old.package)
        && no_runtime_entries(&old.package)
        && no_runtime_entries(&new.package)
        && script_free(&new.package, None)
        && registry_request(ideal, new, top, key))
    .then_some(())
}

/// An incompatible direct version can leave a private request pointing
/// to the wrong package. One independent invalid direct leaf can also
/// require replacement. Return whether publication must recheck a
/// replacement as well as additions.
pub(super) fn script_free_conflict(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
    repairs: &BTreeSet<(String, String)>,
) -> Option<(Leaves, bool)> {
    let prefix = format!("{top}/node_modules/");
    let mut direct = None;
    for (from, key) in repairs {
        if from == top {
            // Direct-only repairs use invalid_script_free_leaves.
            if repairs.len() == 1 || direct.is_some() {
                return None;
            }
            independent_direct_leaf(top, key, actual, ideal)?;
            direct = Some(key);
            continue;
        }
        let location = format!("{from}/node_modules/{key}");
        let child = ideal.inventory.get(&location)?;
        if !direct_slot(from.strip_prefix(&prefix)?, true)
            || actual.inventory.get(&location).is_some()
            || !direct_slot(key, true)
            || !child.edges_out.is_empty()
            || !no_runtime_entries(&child.package)
            || !script_free(&child.package, None)
            || !registry_request(ideal, child, from, key)
        {
            return None;
        }
    }
    let (mut leaves, order) = plan_conflict(parent, top, actual, ideal, repairs)?;
    // Two owners of the same name need separate private copies.
    if !order.is_empty()
        || private_additions(&leaves) + usize::from(direct.is_some()) != repairs.len()
    {
        return None;
    }
    for (name, leaf) in &mut leaves {
        if direct == Some(name) {
            let Action::Replace {
                require_unpinned, ..
            } = &mut leaf.action
            else {
                return None;
            };
            *require_unpinned = true;
        } else if leaf.replacing() {
            return None;
        }
        // An owner offer may be newer. plan_conflict checks the same
        // incoming ranges and dependencies. Retain the installed owner
        // and verify the offered version in the staged subtree.
        if let Some(version) = leaf
            .nested
            .as_ref()
            .and_then(|children| children.staged_owner.as_ref())
        {
            leaf.action = Action::CheckedOffer(version.clone());
        }
        let node = ideal.inventory.get(&format!("{prefix}{name}"))?;
        if node.version.as_deref() != Some(leaf.staged_version())
            || !script_free(&node.package, None)
        {
            return None;
        }
    }
    script_free_files(parent, &leaves)
        .ok()?
        .then_some((leaves, direct.is_some()))
}

/// A complete private subtree can keep the same children under an
/// owner offer whose unchanged requests still accept those children.
/// A named update keeps satisfying directories, while update-all
/// checks every staged package and refreshes the entire branch.
pub(super) fn complete_private(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
) -> Option<Leaves> {
    let prefix = format!("{top}/node_modules/");
    let repairs: BTreeSet<_> = actual
        .inventory
        .get(top)?
        .edges_out
        .iter()
        .filter(|(_, edge)| actual.edge_error(edge) == Some("INVALID"))
        .map(|(key, _)| (top.to_owned(), key.clone()))
        .collect();
    if repairs.len() > 1 {
        return None;
    }
    let (mut leaves, order) = plan_conflict(parent, top, actual, ideal, &repairs)?;
    if !order.is_empty()
        || !leaves.values().any(|leaf| leaf.nested.is_some())
        || !script_free_files(parent, &leaves).ok()?
    {
        return None;
    }
    for (name, leaf) in &mut leaves {
        let path = format!("{prefix}{name}");
        let node = ideal.inventory.get(&path)?;
        if let Action::Replace {
            require_unpinned, ..
        } = &mut leaf.action
        {
            // Changing an invalid direct version must not retire the
            // private copy that satisfies a separate owner's request.
            if !repairs.contains(&(top.to_owned(), name.clone()))
                || node.edges_in.len() != 1
                || !node.edges_out.is_empty()
                || !no_runtime_entries(&node.package)
            {
                return None;
            }
            *require_unpinned = true;
        }
        if let Some(children) = &leaf.nested {
            // missing_conflicts has checked the installed and offered
            // versions against the same request. A newer private offer
            // must occupy the identical slot, never add or remove one.
            if !children.installed.keys().eq(children.staged.keys()) {
                return None;
            }
            if let Some(version) = &children.staged_owner {
                leaf.action = Action::CheckedOffer(version.clone());
            }
            for key in children.installed.keys() {
                let child = ideal.inventory.get(&format!("{path}/node_modules/{key}"))?;
                if !no_runtime_entries(&child.package) || !script_free(&child.package, None) {
                    return None;
                }
            }
        }
        if node.version.as_deref() != Some(leaf.staged_version())
            || !same_runtime_entries(&node.package, &leaf.dependencies)
            || !script_free(&node.package, None)
        {
            return None;
        }
    }
    Some(leaves)
}

/// Read the archive manifest separately. A new owner may have ordinary
/// dependencies only when the registry supplied the identical requests.
pub(super) fn script_free_archive(pkg: &Value, dir: &Path, planned: &Node) -> bool {
    script_free_parent(pkg, dir)
        && if planned.edges_out.is_empty() {
            no_runtime_entries(pkg)
        } else {
            pkg["dependencies"] == planned.package["dependencies"]
                && pkg["dependencies"]
                    .as_object()
                    .is_some_and(|deps| deps.len() == planned.edges_out.len())
        }
}

/// A flat set of production leaves can contain invalid requests.
/// Keep the valid siblings for named updates. Validate all remaining
/// requests and both physical trees before retiring any package.
pub(super) fn invalid_script_free_leaves(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
) -> Option<(Leaves, Leaves, Placement)> {
    let root = actual.inventory.get(top)?;
    let next = ideal.inventory.get(top)?;
    if root.edges_out.len() != next.edges_out.len()
        || root.package["dependencies"] != next.package["dependencies"]
        || root.package["dependencies"].as_object()?.len() != root.edges_out.len()
    {
        return None;
    }
    let prefix = format!("{top}/node_modules/");
    let mut leaves = Leaves::new();
    let mut added = Leaves::new();
    let mut invalid = false;
    let mut names = BTreeSet::new();
    // A direct owner may also request hoists absent from the parent
    // manifest. Prefer a direct request, then an invalid request, so a
    // broader sibling range cannot mask a needed replacement.
    // checked_invalid_requests validates every edge to each slot.
    let mut requests: BTreeMap<_, _> = root.edges_out.keys().map(|name| (name, top)).collect();
    for edge in root.edges_out.values() {
        let Some(owner) = edge.to.as_deref().and_then(|to| actual.inventory.get(to)) else {
            continue;
        };
        for (name, child) in &owner.edges_out {
            if root.edges_out.contains_key(name) {
                continue;
            }
            match actual.edge_error(child) {
                Some("INVALID") => {
                    requests.insert(name, owner.location.as_str());
                }
                None => {
                    requests.entry(name).or_insert(owner.location.as_str());
                }
                _ => return None,
            }
        }
    }
    for (name, from) in requests {
        let before = actual.inventory.get(from)?.edges_out.get(name)?;
        let after = ideal.inventory.get(from)?.edges_out.get(name)?;
        let path = format!("{prefix}{name}");
        let new = ideal.inventory.get(&path)?;
        if !direct_slot(name, true)
            || super::super::link::check(name).is_err()
            || !before.prod()
            || before.raw_spec != before.spec
            || before.override_key.is_some()
            || before.spec != after.spec
            || !names.insert(name.to_ascii_lowercase())
            || !registry_request(ideal, new, from, name)
            || !staged_package(ideal, new)
            || !script_free(&new.package, None)
        {
            return None;
        }
        let Some(old) = actual.inventory.get(&path) else {
            if before.to.is_some()
                || actual.edge_error(before) != Some("MISSING")
                || new.edges_in.len() != 1
                || !new.edges_out.is_empty()
                || !no_runtime_entries(&new.package)
            {
                return None;
            }
            added.insert(
                name.clone(),
                Leaf {
                    version: new.version.clone()?,
                    dependencies: new.package["dependencies"].clone(),
                    hoisted: true,
                    nested: None,
                    action: Action::Keep,
                },
            );
            continue;
        };
        if old.version.is_none()
            && matches!(old.errors.as_slice(), [error] if error.code == "ENOENT")
            && from == top
            && !name.contains('/')
            && old.target.is_none()
            && old.edges_out.is_empty()
            && old.edges_in.len() == 1
            && before.to == after.to
            && actual.edge_error(before) == Some("INVALID")
            && same_incoming(old, new)
            && new.edges_out.is_empty()
            && no_runtime_entries(&new.package)
        {
            let raw = dangling_target(&parent.join("node_modules").join(name))?;
            invalid = true;
            leaves.insert(
                name.clone(),
                Leaf {
                    version: new.version.clone()?,
                    dependencies: new.package["dependencies"].clone(),
                    hoisted: true,
                    nested: None,
                    action: Action::Dangling(raw),
                },
            );
            continue;
        }
        if before.to != after.to
            || old.package_name() != name
            || old.target.is_some()
            || !old.errors.is_empty()
            || !same_incoming(old, new)
            || modpkg_node_semver::SemVer::parse(old.version.as_deref()?).is_err()
            || !checked_invalid_requests(&prefix, root, actual, old, new)
        {
            return None;
        }
        let action = match actual.edge_error(before) {
            Some("INVALID") if old.version != new.version => {
                invalid = true;
                Action::Replace {
                    version: new.version.clone()?,
                    require_unpinned: true,
                }
            }
            None if registry_request(actual, old, from, name) => {
                if old.version == new.version {
                    Action::Keep
                } else {
                    // Both versions satisfy the same direct request. Only
                    // update-all publishes the separately checked offer.
                    Action::CheckedOffer(new.version.clone()?)
                }
            }
            _ => return None,
        };
        leaves.insert(
            name.clone(),
            Leaf {
                version: old.version.clone()?,
                dependencies: old.package["dependencies"].clone(),
                hoisted: true,
                nested: None,
                action,
            },
        );
    }
    // A broken child may coexist with other direct broken links or
    // unchanged, script-free leaves. Do not mix these repairs with
    // missing placements, scoped paths, hoists or version upgrades.
    if leaves.values().any(Leaf::dangling)
        && (!added.is_empty()
            || leaves.len() != root.edges_out.len()
            || leaves.iter().any(|(name, leaf)| {
                name.contains('/')
                    || !matches!(leaf.action, Action::Keep | Action::Dangling(_))
                    || !empty_dependencies(&leaf.dependencies)
            }))
    {
        return None;
    }
    if !invalid || !script_free_files(parent, &leaves).ok()? {
        return None;
    }
    let order = if added.is_empty() {
        Placement::new()
    } else {
        let order = hoisted_order(&prefix, actual, ideal, &leaves)?;
        if added.len() != order.len() || !added.keys().all(|name| order.contains_key(name)) {
            return None;
        }
        check_missing(&parent.join("node_modules"), &leaves, &order)?;
        order
    };
    Some((leaves, added, order))
}

// An invalid flat leaf may be shared by other installed direct
// packages. Each requester must still satisfy the same direct request
// and retain its declarations and physical destinations. staged_package
// verifies every ideal request, including any newer owner offer.
fn checked_invalid_requests(
    prefix: &str,
    root: &Node,
    actual: &Tree,
    old: &Node,
    new: &Node,
) -> bool {
    if old.edges_out.is_empty() {
        return new.edges_out.is_empty()
            && no_runtime_entries(&old.package)
            && no_runtime_entries(&new.package)
            && old.edges_in.iter().all(|(from, _)| {
                from == root.location.as_str()
                    || from
                        .strip_prefix(prefix)
                        .is_some_and(|name| root.edges_out.contains_key(name))
            });
    }
    let Some(deps) = old.package["dependencies"].as_object() else {
        return false;
    };
    old.edges_in.len() == 1
        && registry_request(actual, old, &root.location, old.package_name())
        && deps.len() == old.edges_out.len()
        && deps.len() == new.edges_out.len()
        && same_runtime_entries(&old.package, &old.package["dependencies"])
        && same_runtime_entries(&new.package, &old.package["dependencies"])
        && deps.iter().all(|(name, spec)| {
            let (Some(before), Some(after)) = (old.edges_out.get(name), new.edges_out.get(name))
            else {
                return false;
            };
            before.prod()
                && before.override_key.is_none()
                && before.raw_spec == before.spec
                && spec.as_str() == Some(before.spec.as_str())
                && before.spec == after.spec
                && before.to.as_deref() == Some(format!("{prefix}{name}").as_str())
                && before.to == after.to
                && match actual.edge_error(before) {
                    Some("INVALID") => root.edges_out.get(name).is_none_or(|direct| {
                        before.to == direct.to && actual.edge_error(direct) == Some("INVALID")
                    }),
                    None => before
                        .to
                        .as_deref()
                        .and_then(|path| actual.inventory.get(path))
                        .is_some_and(|target| {
                            // A broader owner request may accept the invalid
                            // direct version. A shared valid sibling must
                            // satisfy both installed requests.
                            registry_request(actual, target, &old.location, name)
                                && root.edges_out.get(name).is_none_or(|direct| {
                                    before.to == direct.to
                                        && (actual.edge_error(direct) == Some("INVALID")
                                            || registry_request(
                                                actual,
                                                target,
                                                &root.location,
                                                name,
                                            ))
                                })
                        }),
                    _ => false,
                }
        })
}

/// Update-all can replace a whole graph without running hooks when
/// every member is a plain, script-free registry package. A version
/// change requires a verified offer and stable requests.
pub(super) fn script_free_leaves(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
) -> Option<Leaves> {
    // This path never needs to resolve an installed command.
    for edge in actual.inventory.get(top)?.edges_out.values() {
        let child = actual.inventory.get(edge.to.as_deref()?)?;
        if !child.package["bin"].is_null() {
            return None;
        }
    }
    let mut leaves = reachable_siblings(parent, top, actual, false)?;
    if !complete_leaves(parent, top, actual, ideal, Some(&mut leaves), false) {
        return None;
    }
    check_update_offers(parent, top, actual, ideal, &mut leaves)?;
    script_free_files(parent, &leaves).ok()?.then_some(leaves)
}

/// In a partial update-all, npm also refreshes every existing unpinned
/// sibling. Keep installed and absent members separate so publication can
/// recheck the exact contents of both directories before swapping them.
pub(super) fn partial_script_free(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
) -> Option<(Leaves, Leaves, Placement)> {
    let prefix = format!("{top}/node_modules/");
    let mut repairs = BTreeSet::new();
    let mut invalid = false;
    for (from, node) in actual.inventory.iter() {
        if from != top && !from.starts_with(&prefix) {
            continue;
        }
        for edge in node.edges_out.values() {
            if !edge.prod() {
                return None;
            }
            match actual.edge_error(edge) {
                Some(reason @ ("MISSING" | "INVALID")) => {
                    invalid |= reason == "INVALID";
                    repairs.insert((from.to_owned(), edge.name.clone()));
                }
                None => {}
                _ => return None,
            }
        }
    }
    if invalid {
        // A private request currently resolves to an incompatible
        // sibling. Publish the complete tree only after validating the
        // same narrow conflict accepted by the named repair path.
        let (installed, _) = script_free_conflict(parent, top, actual, ideal, &repairs)?;
        for (name, leaf) in &installed {
            let Some(nested) = &leaf.nested else { continue };
            // A private sibling retained during a named repair also
            // needs an independent, script-free offer in a whole-tree swap.
            for key in nested.installed.keys() {
                let path = format!("{prefix}{name}/node_modules/{key}");
                let candidate = ideal.inventory.get(&path)?;
                if !no_runtime_entries(&candidate.package) || !script_free(&candidate.package, None)
                {
                    return None;
                }
            }
        }
        return Some((installed, Leaves::new(), Placement::new()));
    }
    let count = script_free_additions(&prefix, actual, ideal, &repairs)?;
    let (mut installed, order) = plan(parent, &prefix, actual, ideal)?;
    if count == 0 || order.len() != count || !script_free_files(parent, &installed).ok()? {
        return None;
    }
    check_update_offers(parent, top, actual, ideal, &mut installed)?;
    let mut added = Leaves::new();
    for name in order.keys() {
        let node = ideal.inventory.get(&format!("{prefix}{name}"))?;
        added.insert(
            name.clone(),
            Leaf {
                version: node.version.clone()?,
                dependencies: node.package["dependencies"].clone(),
                hoisted: true,
                nested: None,
                action: Action::Keep,
            },
        );
    }
    Some((installed, added, order))
}

fn check_update_offers(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
    leaves: &mut Leaves,
) -> Option<()> {
    let prefix = format!("{top}/node_modules/");
    let mut checked = BTreeSet::new();
    let mut transitive_offer = false;
    for (name, leaf) in leaves.iter_mut() {
        let path = format!("{prefix}{name}");
        let old = actual.inventory.get(&path)?;
        let new = ideal.inventory.get(&path)?;
        if new.version.as_deref() != Some(leaf.staged_version()) {
            // Scope members were checked while enumerating their directory.
            if name.starts_with('@') || !matches!(leaf.action, Action::Keep) {
                return None;
            }
            if let Some(children) = &leaf.nested {
                // Preserve the independently checked private placements.
                // Only the direct owner offer changes in this slot.
                if old.edges_in.len() != 1
                    || !registry_request(actual, old, top, name)
                    || !same_incoming(old, new)
                    || !children.installed.keys().eq(children.staged.keys())
                {
                    return None;
                }
                leaf.action = Action::CheckedOffer(new.version.clone()?);
            } else {
                transitive_offer |= !old.edges_in.iter().any(|(from, _)| from == top);
                *leaf = checked_leaf(
                    &parent.join("node_modules").join(name),
                    &prefix,
                    name,
                    actual,
                    ideal,
                    &mut checked,
                    false,
                )?;
            }
        }
        if old.version.as_deref() != Some(leaf.version.as_str())
            || new.version.as_deref() != Some(leaf.staged_version())
            || !registry_requests(actual, old)
            || !staged_package(ideal, new)
            || leaf
                .dependencies
                .as_object()
                .map_or(0, serde_json::Map::len)
                != new.edges_out.len()
            || !script_free(&new.package, None)
            || !same_runtime_entries(&new.package, &leaf.dependencies)
        {
            return None;
        }
    }
    if transitive_offer {
        require_reachable(&prefix, actual, leaves)?;
    }
    Some(())
}

/// A whole-tree swap also refreshes existing private packages. Count
/// those records separately from additions to retained directories.
pub(super) fn private_replacements(leaves: &Leaves) -> usize {
    leaves
        .values()
        .filter_map(|leaf| leaf.nested.as_ref())
        .map(|children| children.staged.len())
        .sum()
}

pub(super) fn private_additions(leaves: &Leaves) -> usize {
    leaves
        .values()
        .filter_map(|leaf| leaf.nested.as_ref())
        .map(|children| children.missing().count())
        .sum()
}

/// Load the actual manifests, since registry packuments can omit hooks.
pub(super) fn script_free_files(parent: &Path, leaves: &Leaves) -> Result<bool, String> {
    script_free_files_using(parent, leaves, &Leaves::new(), false)
}

pub(super) fn script_free_staged_files(
    parent: &Path,
    leaves: &Leaves,
    added: &Leaves,
) -> Result<bool, String> {
    script_free_files_using(parent, leaves, added, true)
}

fn script_free_files_using(
    parent: &Path,
    leaves: &Leaves,
    added: &Leaves,
    staged: bool,
) -> Result<bool, String> {
    let modules = parent.join("node_modules");
    if !modules.symlink_metadata().map_err(io_error)?.is_dir() {
        return Ok(false);
    }
    let mut count = 0;
    for entry in fs::read_dir(&modules).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "EINVALIDLOCATION")?;
        let scoped;
        let members = if name.starts_with('@') {
            if !known_scope(leaves, &name) && !known_scope(added, &name) {
                return Ok(false);
            }
            scoped = scope_members(&modules, &name).ok_or("EINVALIDLOCATION: changed scope")?;
            scoped.as_slice()
        } else {
            std::slice::from_ref(&name)
        };
        for key in members {
            let Some(leaf) = leaves.get(key).or_else(|| added.get(key)) else {
                return Ok(false);
            };
            let path = modules.join(key);
            if !staged && leaf.dangling() {
                if !leaf.matches(&path, key)? {
                    return Ok(false);
                }
                count += 1;
                continue;
            }
            let version = if staged {
                leaf.staged_version()
            } else {
                &leaf.version
            };
            let package = if let Some(nested) = &leaf.nested
                && (staged || nested.empty_directory || !nested.installed.is_empty())
            {
                let children = if staged {
                    &nested.staged
                } else {
                    &nested.installed
                };
                // A child archive can declare a hook omitted from metadata.
                leaf.nested_manifest(&path, key, version, children, None, true)?
            } else {
                leaf_manifest(&path, key, version)?
            };
            if !package.is_some_and(|pkg| {
                same_runtime_entries(&pkg, &leaf.dependencies) && script_free_parent(&pkg, &path)
            }) {
                return Ok(false);
            }
            count += 1;
        }
    }
    Ok(count == leaves.len() + added.len())
}

pub(super) fn no_runtime_entries(pkg: &Value) -> bool {
    same_runtime_entries(pkg, &Value::Null)
}

fn empty_dependencies(deps: &Value) -> bool {
    deps.is_null() || deps.as_object().is_some_and(serde_json::Map::is_empty)
}

fn same_runtime_entries(pkg: &Value, expected: &Value) -> bool {
    [
        "bin",
        "man",
        "optionalDependencies",
        "peerDependencies",
        "bundleDependencies",
        "bundledDependencies",
    ]
    .iter()
    .all(|field| pkg[*field].is_null())
        && ((empty_dependencies(expected) && empty_dependencies(&pkg["dependencies"]))
            || (expected.is_object() && &pkg["dependencies"] == expected))
}

fn registry_requests(tree: &Tree, node: &Node) -> bool {
    !node.edges_in.is_empty()
        && node
            .edges_in
            .iter()
            .all(|(from, key)| registry_request(tree, node, from, key))
}

fn registry_request(tree: &Tree, node: &Node, from: &str, key: &str) -> bool {
    tree.inventory
        .get(from)
        .and_then(|owner| owner.edges_out.get(key))
        .is_some_and(|edge| {
            edge.prod()
                && edge.override_key.is_none()
                && edge.raw_spec == edge.spec
                && key == node.package_name()
                && edge.to.as_deref() == Some(node.location.as_str())
                && node
                    .version
                    .as_deref()
                    .is_some_and(|v| modpkg_node_semver::satisfies(v, &edge.spec))
                && tree.edge_valid(edge)
        })
}

// Never replace an unrecognized command, a directory link or a local
// override. The individual targets are checked by owned_local_paths.
fn bin_entries(modules: &Path) -> Option<BTreeSet<PathBuf>> {
    let path = modules.join(".bin");
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(BTreeSet::new()),
        Ok(info) if info.is_dir() => fs::read_dir(path)
            .ok()?
            .map(|entry| Some(entry.ok()?.path()))
            .collect(),
        _ => None,
    }
}

fn known_commands(modules: &Path, leaves: &Leaves) -> bool {
    let expected = leaves
        .values()
        .filter_map(Leaf::commands)
        .flat_map(|commands| commands.owned.iter().cloned())
        .collect();
    bin_entries(modules) == Some(expected)
}

// A named update can replace the parent while retaining every resolved
// dependency. Only replace children with missing executables, and only
// when generated paths are disjoint. Recheck membership before moving.
pub(super) fn complete_siblings(
    parent: &Path,
    top: &str,
    tree: &Tree,
    link: bool,
) -> Option<Leaves> {
    let owner = tree.inventory.get(top)?;
    let modules = parent.join("node_modules");

    if !ordinary_manifest(&owner.package) || !modules.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let mut entries = bin_entries(&modules)?;
    let mut leaves = Leaves::new();
    let mut destinations = BTreeMap::new();
    for edge in owner.edges_out.values() {
        let child = tree.inventory.get(edge.to.as_deref()?)?;
        if child.target.is_some()
            || !child.errors.is_empty()
            || child.edges_out.values().any(|request| {
                !request.prod()
                    || !tree.edge_valid(request)
                    || request.to.as_deref()
                        != Some(format!("{top}/node_modules/{}", request.name).as_str())
            })
            || child.location != format!("{top}/node_modules/{}", edge.name)
            || !registry_requests(tree, child)
            || !ordinary_manifest(&child.package)
        {
            return None;
        }
        let bin = &child.package["bin"];
        let mut action = Action::Keep;
        if !bin.is_null() {
            let dir = modules.join(&edge.name);
            if edge.name.contains('/')
                || super::super::link::check(&edge.name).is_err()
                || !dir.symlink_metadata().ok()?.is_dir()
            {
                return None;
            }
            // Include the platform's generated .cmd and .ps1 wrappers.
            let paths = modpkg_bin_links::get_paths(&dir, &child.package, false, false).ok()?;
            if paths.is_empty() {
                return None;
            }
            let owned = modpkg_bin_links::owned_local_paths(&dir, &child.package).ok()?;
            if owned.iter().any(|path| !entries.remove(path)) {
                return None;
            }
            if !owned.is_empty() {
                let root = dir.canonicalize().ok()?;
                for (_, target) in modpkg_bin_links::bins(&child.package) {
                    let file = dir.join(target).canonicalize().ok()?;
                    if !file.starts_with(&root) || !file.is_file() {
                        return None;
                    }
                }
            }
            action = Action::Executable(Commands {
                manifest: bin.clone(),
                missing: owned.len() != paths.len(),
                link,
                owned,
            });
            for path in paths {
                let name = path
                    .file_name()?
                    .to_str()?
                    .trim_end_matches([' ', '.'])
                    .to_lowercase();
                if name.is_empty()
                    || destinations
                        .insert(name, &edge.name)
                        .is_some_and(|other| other != &edge.name)
                {
                    return None;
                }
            }
        }
        leaves.insert(
            edge.name.clone(),
            Leaf {
                version: child.version.clone()?,
                dependencies: child.package["dependencies"].clone(),
                hoisted: true,
                nested: None,
                action,
            },
        );
    }
    if destinations.is_empty()
        && !modules
            .join(".bin")
            .symlink_metadata()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return None;
    }
    (!leaves.is_empty() && entries.is_empty()).then_some(leaves)
}

/// A complete tree can include hoisted dependencies that have no direct
/// request from the parent. Follow only valid production requests within
/// this node_modules directory. Never adopt unrelated directory entries.
pub(super) fn reachable_siblings(
    parent: &Path,
    top: &str,
    tree: &Tree,
    link: bool,
) -> Option<Leaves> {
    let mut leaves = complete_siblings(parent, top, tree, link)?;
    let mut pending = Vec::new();
    for edge in tree.inventory.get(top)?.edges_out.values() {
        let child = tree.inventory.get(edge.to.as_deref()?)?;
        pending.extend(child.edges_out.values());
    }
    while let Some(edge) = pending.pop() {
        let target = edge.to.as_deref()?;
        if !edge.prod()
            || target != format!("{top}/node_modules/{}", edge.name)
            || !tree.edge_valid(edge)
        {
            return None;
        }
        if leaves.contains_key(&edge.name) {
            continue;
        }
        let child = tree.inventory.get(target)?;
        if !direct_slot(&edge.name, true)
            || super::super::link::check(&edge.name).is_err()
            || child.target.is_some()
            || !child.errors.is_empty()
            || !child.package["bin"].is_null()
            || !registry_requests(tree, child)
            || !ordinary_manifest(&child.package)
        {
            return None;
        }
        pending.extend(child.edges_out.values());
        leaves.insert(
            edge.name.clone(),
            Leaf {
                version: child.version.clone()?,
                dependencies: child.package["dependencies"].clone(),
                hoisted: true,
                nested: None,
                action: Action::Keep,
            },
        );
    }
    Some(leaves)
}

// Only compare same-version sources for a complete, ordinary set of
// dependencies. Replacing a parent with undeclared entries or links
// could otherwise discard files outside the selected graph.
pub(super) fn complete_leaves(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
    mut siblings: Option<&mut Leaves>,
    checked_bin_dir: bool,
) -> bool {
    let named_complete = siblings.is_some();
    let Some(old) = actual.inventory.get(top) else {
        return false;
    };
    let Some(new) = ideal.inventory.get(top) else {
        return false;
    };
    let Some(deps) = old.package["dependencies"].as_object() else {
        return false;
    };
    if old.package["dependencies"] != new.package["dependencies"]
        || deps.len() != old.edges_out.len()
        || deps.len() != new.edges_out.len()
        || !ordinary_manifest(&old.package)
    {
        return false;
    }
    let modules = parent.join("node_modules");
    if !modules.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let Ok(entries) = fs::read_dir(&modules) else {
        return false;
    };
    let mut count = 0;
    let prefix = format!("{top}/node_modules/");
    let mut checked = BTreeSet::new();
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let Ok(name) = entry.file_name().into_string() else {
            return false;
        };
        if (named_complete || checked_bin_dir)
            && name == ".bin"
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        if name.starts_with('@') {
            let Some(known) = siblings
                .as_deref_mut()
                .filter(|leaves| known_scope(leaves, &name))
            else {
                return false;
            };
            let Some(keys) = scope_members(&modules, &name) else {
                return false;
            };
            for key in keys {
                let Some(member) = known.get_mut(&key) else {
                    return false;
                };
                let Some(verified) = checked_leaf(
                    &modules.join(&key),
                    &prefix,
                    &key,
                    actual,
                    ideal,
                    &mut checked,
                    false,
                ) else {
                    return false;
                };
                *member = verified;
                count += 1;
            }
            continue;
        }
        if !siblings.as_deref().map_or_else(
            || deps.contains_key(&name),
            |known| known.contains_key(&name),
        ) || super::super::link::check(&name).is_err()
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
            || !entry
                .path()
                .join("package.json")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
            || !entry
                .path()
                .join("node_modules")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return false;
        }
        let path = format!("{top}/node_modules/{name}");
        let Some(before) = actual.inventory.get(&path) else {
            return false;
        };
        let Some(after) = ideal.inventory.get(&path) else {
            return false;
        };
        // An older sibling stays only when both graphs agree on the
        // incoming requests and the same outgoing declarations resolve
        // to the same physical packages, even around a cycle.
        if before.version != after.version
            && (!siblings
                .as_deref()
                .is_some_and(|leaves| contains(leaves, &name))
                || !same_incoming(before, after))
        {
            return false;
        }
        if !ordinary_manifest(&before.package)
            || before.package["bin"] != after.package["bin"]
            || ((!before.edges_out.is_empty() || !after.edges_out.is_empty())
                && (!named_complete
                    || !stable_requests(&prefix, actual, ideal, before, after, &mut checked)))
            || !registry_requests(actual, before)
            || !staged_registry(ideal, after)
        {
            return false;
        }
        count += 1;
    }
    count == siblings.map_or(deps.len(), |leaves| leaves.len())
}

fn same_incoming(before: &Node, after: &Node) -> bool {
    before.edges_in == after.edges_in
        || (before.edges_in.len() == after.edges_in.len()
            && before.edges_in.iter().collect::<BTreeSet<_>>()
                == after.edges_in.iter().collect::<BTreeSet<_>>())
}

fn staged_package(ideal: &Tree, node: &Node) -> bool {
    node.package["bin"].is_null() && staged_registry(ideal, node)
}

fn staged_registry(ideal: &Tree, node: &Node) -> bool {
    node.target.is_none()
        && node.errors.is_empty()
        && node.package["integrity"].is_string()
        && node.package["bundleDependencies"].is_null()
        && node.package["bundledDependencies"].is_null()
        && registry_requests(ideal, node)
}

// Arborist's dependency queue orders nodes by physical depth, then
// by path using English collation. A shared package or cycle occupies
// one queue slot.
#[derive(Eq, PartialEq)]
struct Owner(String);

impl Ord for Owner {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0
            .contains("/node_modules/")
            .cmp(&other.0.contains("/node_modules/"))
            .then_with(|| modpkg_arborist::printable::compare_english(&self.0, &other.0))
            .then_with(|| self.0.cmp(&other.0))
    }
}

impl PartialOrd for Owner {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

pub(super) type Placement = BTreeMap<String, usize>;

// A missing node_modules directory has no retained owners to queue.
// Order the parent's requests first, then visit newly placed owners.
pub(super) fn fresh_placement(prefix: &str, actual: &Tree, ideal: &Tree) -> Option<Placement> {
    placement(
        prefix,
        actual,
        ideal,
        &Leaves::new(),
        BTreeSet::new(),
        0,
        true,
    )
}

fn hoisted_order(prefix: &str, actual: &Tree, ideal: &Tree, leaves: &Leaves) -> Option<Placement> {
    let mut pending = BTreeSet::new();
    let mut grouped = false;
    for (name, leaf) in leaves {
        if leaf.nested.is_some() {
            continue;
        }
        let Some(deps) = leaf.dependencies.as_object() else {
            continue;
        };
        let mut missing = deps
            .keys()
            .filter(|key| !leaves.contains_key(*key))
            .peekable();
        if missing.peek().is_some() {
            pending.insert(Owner(name.clone()));
        }
        for key in missing {
            let child = ideal.inventory.get(&format!("{prefix}{key}"))?;
            grouped |= !child.edges_out.is_empty();
        }
    }
    // A missing transitive branch must validate completely. A plan
    // already supported for direct repairs can use the existing physical
    // traversal if the tree has nested placements.
    placement(prefix, actual, ideal, leaves, pending, 0, true)
        .or_else(|| (!grouped).then(Placement::new))
}

fn placement(
    prefix: &str,
    actual: &Tree,
    ideal: &Tree,
    leaves: &Leaves,
    mut pending: BTreeSet<Owner>,
    mut nested_count: usize,
    allow_scopes: bool,
) -> Option<Placement> {
    let mut order = Placement::new();
    // The current parent is one physical level shallower than the
    // retained siblings. Process its direct requests before the queue.
    let top = prefix.strip_suffix("/node_modules/")?;
    let mut node = ideal.inventory.get(top)?;
    loop {
        let mut requests: Vec<_> = node.edges_out.iter().collect();
        requests.sort_by(|(a, _), (b, _)| modpkg_arborist::printable::compare_english(a, b));
        for (key, edge) in requests {
            let path = format!("{prefix}{key}");
            if node.package["dependencies"][key].as_str() != Some(edge.spec.as_str())
                || !edge.prod()
                || edge.raw_spec != edge.spec
                || edge.override_key.is_some()
            {
                return None;
            }
            if edge.to.as_deref() != Some(path.as_str()) {
                // A freshly staged owner can carry its own conflicting
                // child without changing a single retained directory.
                let owner = node.location.strip_prefix(prefix)?;
                let nested = format!("{owner}/node_modules/{key}");
                let location = format!("{prefix}{nested}");
                if edge.to.as_deref() != Some(location.as_str()) {
                    return None;
                }
                // For retained owners, missing_conflicts already verified
                // the physical child and queued any outgoing requests.
                if let Some(leaf) = leaves.get(owner) {
                    leaf.nested.as_ref()?.staged.get(key)?;
                    continue;
                }
                let child = ideal.inventory.get(&location)?;
                if !order.contains_key(owner)
                    || !leaves.contains_key(key)
                    || key.contains('/')
                    || super::super::link::check(key).is_err()
                    || ideal.satisfied_by(edge, ideal.inventory.get(&path)?)
                    || actual.inventory.get(&location).is_some()
                    || child.edges_in.len() != 1
                    || !staged_package(ideal, child)
                {
                    return None;
                }
                nested_count += 1;
                if !child.edges_out.is_empty() {
                    pending.insert(Owner(nested));
                }
                continue;
            }
            if leaves.contains_key(key) || order.contains_key(key) {
                continue;
            }
            let child = ideal.inventory.get(&path)?;
            if !direct_slot(key, allow_scopes)
                || actual.inventory.get(&path).is_some()
                || child
                    .edges_in
                    .iter()
                    .any(|(from, _)| from != top && !from.starts_with(prefix))
                || !staged_package(ideal, child)
            {
                return None;
            }
            order.insert(key.clone(), order.len());
            if !child.edges_out.is_empty() {
                pending.insert(Owner(key.clone()));
            }
        }
        let Some(Owner(name)) = pending.pop_first() else {
            break;
        };
        node = ideal.inventory.get(&format!("{prefix}{name}"))?;
    }
    // No unrelated fresh branches or nested placements may piggyback on
    // the retained owners. Publication rechecks physical membership.
    let new_nodes = ideal
        .inventory
        .iter()
        .filter(|(loc, _)| loc.starts_with(prefix) && actual.inventory.get(loc).is_none())
        .count();
    (new_nodes == order.len() + nested_count).then_some(order)
}

// A physical leaf may rely on a sibling in the same node_modules.
// Preserve valid resolutions and allow absent siblings to be filled
// from the staged tree. Never redirect a previously resolved edge.
fn stable_requests(
    prefix: &str,
    actual: &Tree,
    ideal: &Tree,
    old: &Node,
    new: &Node,
    checked: &mut BTreeSet<String>,
) -> bool {
    if old.edges_out.is_empty() && new.edges_out.is_empty() {
        return true;
    }
    let Some(deps) = old.package["dependencies"].as_object() else {
        return false;
    };
    if old.package["dependencies"] != new.package["dependencies"]
        || deps.len() != old.edges_out.len()
        || deps.len() != new.edges_out.len()
    {
        return false;
    }
    deps.iter().all(|(name, spec)| {
        let (Some(before), Some(after)) = (old.edges_out.get(name), new.edges_out.get(name)) else {
            return false;
        };
        let target = format!("{prefix}{name}");
        if after.to.as_deref() != Some(target.as_str())
            || ![before, after].iter().all(|edge| {
                edge.prod()
                    && edge.override_key.is_none()
                    && Some(edge.spec.as_str()) == spec.as_str()
                    && edge.raw_spec == edge.spec
            })
        {
            return false;
        }
        if let Some(installed) = before.to.as_deref() {
            // Both incoming requests are checked by registry_requests.
            return installed == target && actual.edge_valid(before) && ideal.edge_valid(after);
        }
        if actual.edge_error(before) != Some("MISSING") || actual.inventory.get(&target).is_some() {
            return false;
        }
        // staged_package validates all incoming requests. Repeating that
        // scan for every owner is quadratic for a shared missing hoist.
        // Cache only successful scans in this immutable pair of trees.
        if checked.contains(&target) {
            return true;
        }
        let Some(child) = ideal.inventory.get(&target) else {
            return false;
        };
        if !staged_package(ideal, child) {
            return false;
        }
        if child.edges_in.len() > 1 {
            checked.insert(target);
        }
        true
    })
}

// Conflicting versions can place several children below one retained
// sibling. Require the same physical resolutions in both graphs and only
// terminal children so moving the directory cannot hide a new subtree.
fn nested_request(
    prefix: &str,
    actual: &Tree,
    ideal: &Tree,
    old: &Node,
    new: &Node,
) -> Option<Nested> {
    let deps = old.package["dependencies"].as_object()?;
    let nested_path = |path: &str| {
        path.strip_prefix(&old.location)
            .is_some_and(|tail| tail.starts_with("/node_modules/"))
    };
    if deps.is_empty()
        || old.edges_out.len() != deps.len()
        || new.edges_out.len() != deps.len()
        // Avoid path allocation for owners with only hoisted requests.
        || !old.edges_out.values().any(|edge| edge.to.as_deref().is_some_and(nested_path))
        || old.package["dependencies"] != new.package["dependencies"]
    {
        return None;
    }
    let mut nested = Nested::default();
    let mut seen = BTreeSet::new();
    for (key, spec) in deps {
        if deps.len() > 1 && !seen.insert(key.to_ascii_lowercase()) {
            return None;
        }
        if key.contains('/') {
            // Keep a scoped private copy only when restoring a missing
            // direct version of that same name. check_missing separately
            // authorizes the physical destination in the parent.
            let top = prefix.strip_suffix("/node_modules/")?;
            let request = actual.inventory.get(top)?.edges_out.get(key)?;
            let direct = ideal.inventory.get(&format!("{prefix}{key}"))?;
            if !direct_slot(key, true)
                || actual.edge_error(request) != Some("MISSING")
                || !registry_request(ideal, direct, top, key)
            {
                return None;
            }
        }
        super::super::link::check(key).ok()?;
        let path = old.edges_out.get(key)?.to.as_deref()?;
        if !nested_path(path) {
            // Only an existing sibling at the same shared location can
            // stay outside the retained directory. Missing or redirected
            // requests require a different placement plan.
            if path.strip_prefix(prefix) != Some(key.as_str()) {
                return None;
            }
            for (tree, owner) in [(actual, old), (ideal, new)] {
                let sibling = tree.inventory.get(path)?;
                if !registry_request(tree, sibling, &owner.location, key)
                    || spec.as_str() != Some(owner.edges_out.get(key)?.spec.as_str())
                {
                    return None;
                }
            }
            continue;
        }
        let location = format!("{}/node_modules/{key}", old.location);
        for (tree, owner) in [(actual, old), (ideal, new)] {
            let edge = owner.edges_out.get(key)?;
            let child = tree.inventory.get(&location)?;
            if edge.to.as_deref() != Some(location.as_str())
                || spec.as_str() != Some(edge.spec.as_str())
                || child.target.is_some()
                || !child.errors.is_empty()
                || child.edges_in.len() != 1
                || !child.edges_out.is_empty()
                || !child.package["bin"].is_null()
                || !child.package["bundleDependencies"].is_null()
                || !child.package["bundledDependencies"].is_null()
                || !registry_requests(tree, child)
            {
                return None;
            }
        }
        let installed = actual.inventory.get(&location)?;
        if !ideal.satisfied_by(new.edges_out.get(key)?, installed) {
            return None;
        }
        nested
            .installed
            .insert(key.clone(), installed.version.clone()?);
        nested.staged.insert(
            key.clone(),
            ideal.inventory.get(&location)?.version.clone()?,
        );
    }
    Some(nested)
}

// The preserved physical child can be older than the staged copy.
// Its satisfying version is retained, so it must not appear as changed.
pub(super) fn contains(leaves: &Leaves, path: &str) -> bool {
    let Some((owner, name)) = path.split_once("/node_modules/") else {
        return leaves.get(path).is_some_and(Leaf::retained);
    };
    leaves
        .get(owner)
        .and_then(|leaf| leaf.nested.as_ref())
        .is_some_and(|children| children.installed.contains_key(name))
}

// Each conflicting request sees a different version at its parent's
// level. New children can depend on hoisted packages, but no existing
// valid request may change its destination.
fn missing_conflicts(
    prefix: &str,
    actual: &Tree,
    ideal: &Tree,
    old: &Node,
    next: &Node,
    repairs: &BTreeSet<(String, String)>,
) -> Option<Nested> {
    if old.edges_out.len() != next.edges_out.len() {
        return None;
    }
    let mut children = Nested::default();
    let mut seen = BTreeSet::new();
    for (key, before) in &old.edges_out {
        let after = next.edges_out.get(key)?;
        let shared = format!("{prefix}{key}");
        if !before.prod()
            || before.override_key.is_some()
            || before.raw_spec != before.spec
            || before.spec != after.spec
            || !direct_slot(key, true)
            || !seen.insert(key.to_ascii_lowercase())
        {
            return None;
        }
        if key.contains('/') && !repairs.is_empty() {
            let (from, name) = repairs.first()?;
            let top = prefix.strip_suffix("/node_modules/")?;
            if repairs.len() != 1
                || old.edges_out.len() != 1
                || name != key
                || (from != &old.location && from != top)
            {
                return None;
            }
        }
        super::super::link::check(key).ok()?;
        let location = format!("{}/node_modules/{key}", old.location);
        if before.to.as_deref() == Some(shared.as_str()) && before.to == after.to {
            if !ideal.edge_valid(after) {
                return None;
            }
            // A shared invalid request is counted by the replacement
            // at the direct slot, never as another nested attachment.
            if actual.edge_valid(before)
                || (actual.edge_error(before) == Some("INVALID")
                    && repairs.contains(&(old.location.clone(), key.clone())))
            {
                continue;
            }
            return None;
        }
        if actual.edge_error(before) == Some("MISSING")
            && after.to.as_deref() == Some(shared.as_str())
            && repairs.contains(&(old.location.clone(), key.clone()))
        {
            // The owner's hoisted requests are queued by plan_conflict.
            continue;
        }
        let child = ideal.inventory.get(&location)?;
        if key == old.package_name()
            || after.to.as_deref() != Some(location.as_str())
            || child.edges_in.len() != 1
            || !staged_package(ideal, child)
        {
            return None;
        }
        if let Some(installed) = actual.inventory.get(&location) {
            if before.to != after.to
                || !child.edges_out.is_empty()
                || installed.target.is_some()
                || !installed.errors.is_empty()
                || installed.edges_in.len() != 1
                || !installed.edges_out.is_empty()
                || !registry_requests(actual, installed)
                || !ideal.satisfied_by(after, installed)
            {
                return None;
            }
            children
                .installed
                .insert(key.clone(), installed.version.clone()?);
        } else if before.to.as_deref() != Some(shared.as_str())
            || !repairs.contains(&(old.location.clone(), key.clone()))
            || !actual.inventory.get(&shared)?.edges_out.is_empty()
            || actual.edge_error(before) != Some("INVALID")
        {
            return None;
        } else if !child.edges_out.is_empty() {
            children
                .staged_dependencies
                .insert(key.clone(), child.package["dependencies"].clone());
        }
        children.staged.insert(key.clone(), child.version.clone()?);
    }
    Some(children)
}

fn check_scope_repair(
    top: &str,
    actual: &Tree,
    ideal: &Tree,
    repairs: &BTreeSet<(String, String)>,
    members: &mut [String],
) -> Option<()> {
    let Some((from, key)) = repairs.first() else {
        return Some(());
    };
    let prefix = format!("{top}/node_modules/");
    // Every physical scope must contain the conflicting direct slot
    // or an owner participating in the repair. plan_conflict checks
    // the exact paths of both packages before allowing a transfer.
    if from == top {
        // A direct replacement must have a retained private copy.
        let root = actual.inventory.get(top)?;
        let request = root.edges_out.get(key)?;
        if repairs.len() != 1
            || !direct_slot(key, true)
            || actual.edge_error(request) != Some("INVALID")
        {
            return None;
        }
        let has_copy = |owner: &str| {
            let path = format!("{prefix}{owner}/node_modules/{key}");
            actual.inventory.get(&path).is_some()
        };
        let conflict = if members.contains(key) {
            root.edges_out
                .keys()
                .any(|name| direct_slot(name, true) && has_copy(name))
        } else {
            members
                .iter()
                .any(|name| root.edges_out.contains_key(name) && has_copy(name))
        };
        if !conflict {
            return None;
        }
        let direct = actual.inventory.get(&format!("{prefix}{key}"))?;
        return direct.edges_out.is_empty().then_some(());
    }
    // A conflicting direct scope member can force one private copy
    // below its owner. Transfer the entire validated private scope.
    if key.starts_with('@') {
        let owner = from.strip_prefix(&prefix)?;
        if repairs.len() != 1
            || !direct_slot(owner, true)
            || !direct_slot(key, true)
            || !members.iter().any(|name| name == key || name == owner)
        {
            return None;
        }
        let child = ideal.inventory.get(&format!("{from}/node_modules/{key}"))?;
        return child.edges_out.is_empty().then_some(());
    }
    // Multiple members can need the same private version. Check each
    // physical owner without scanning the entire scope per request.
    members.sort_unstable();
    for (source, child_name) in repairs {
        let owner = source.strip_prefix(&prefix)?;
        if !direct_slot(child_name, false)
            || members
                .binary_search_by(|member| member.as_str().cmp(owner))
                .is_err()
        {
            return None;
        }
        let path = format!("{source}/node_modules/{child_name}");
        if !ideal.inventory.get(&path)?.edges_out.is_empty() {
            return None;
        }
    }
    Some(())
}

pub(super) fn plan_conflict(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
    repairs: &BTreeSet<(String, String)>,
) -> Option<(Leaves, Placement)> {
    let prefix = format!("{top}/node_modules/");
    let root = actual.inventory.get(top)?;
    let next_root = ideal.inventory.get(top)?;
    let modules = parent.join("node_modules");
    if root.edges_out.len() != next_root.edges_out.len()
        || !ordinary_manifest(&root.package)
        || !modules.symlink_metadata().ok()?.is_dir()
    {
        return None;
    }
    // Scope membership is relevant only to the private request when
    // the other repair is an independent unscoped leaf. Keep both in
    // the replacement and final count checks below.
    let private;
    let scoped_repairs = if repairs.len() == 2
        && let Some((from, name)) = repairs.first()
        && from == top
        && let Some(request @ (owner, key)) = repairs.last()
        && owner
            .strip_prefix(&prefix)
            .is_some_and(|slot| slot.starts_with('@') || key.starts_with('@'))
        && name != key
        && independent_direct_leaf(top, name, actual, ideal).is_some()
    {
        private = BTreeSet::from([request.clone()]);
        &private
    } else {
        repairs
    };
    let mut leaves = Leaves::new();
    let mut seen = BTreeSet::new();
    let mut count = 0;
    let mut invalid = 0;
    let mut invalid_owner = None;
    let mut hoists = 0;
    let mut pending = BTreeSet::new();
    let mut entries = fs::read_dir(&modules).ok()?;
    let mut scoped = Vec::new().into_iter();
    loop {
        let name = if let Some(member) = scoped.next() {
            member
        } else {
            let Some(entry) = entries.next() else { break };
            let name = entry.ok()?.file_name().into_string().ok()?;
            if name.starts_with('@') {
                let mut members = scope_members(&modules, &name)?;
                check_scope_repair(top, actual, ideal, scoped_repairs, &mut members)?;
                scoped = members.into_iter();
                continue;
            }
            name
        };
        if !seen.insert(name.to_ascii_lowercase()) {
            return None;
        }
        super::super::link::check(&name).ok()?;
        let path = format!("{prefix}{name}");
        let old = actual.inventory.get(&path)?;
        let next = ideal.inventory.get(&path)?;
        // An invalid direct owner can have private or shared packages
        // hoisted beside it. Validate every incoming request before
        // deciding whether the entry belongs to the replacement set.
        let (from, before, after) = if let Some(before) = root.edges_out.get(&name) {
            (top, before, next_root.edges_out.get(&name)?)
        } else {
            // A hoisted chain may be several edges away from the
            // invalid request. All owners must still be validated
            // siblings in both complete physical graphs.
            if repairs.len() != 1
                || repairs.first()?.0 != top
                || !same_incoming(old, next)
                || !old.edges_in.iter().all(|(from, key)| {
                    from.strip_prefix(&prefix)
                        .is_some_and(|owner| !owner.contains('/'))
                        && registry_request(actual, old, from, key)
                })
            {
                return None;
            }
            let (owner, _) = old.edges_in.first()?;
            hoists += 1;
            (
                owner.as_str(),
                actual.inventory.get(owner)?.edges_out.get(&name)?,
                ideal.inventory.get(owner)?.edges_out.get(&name)?,
            )
        };
        let replace = from == top && actual.edge_error(before) == Some("INVALID");
        if replace {
            // Validate the same request and physical destination before
            // replacing its owner. Non-leaf repairs need an ownership
            // check after validating the entire physical sibling set.
            if !repairs.contains(&(top.to_owned(), name.clone()))
                || !before.prod()
                || before.raw_spec != before.spec
                || before.override_key.is_some()
                || before.to != after.to
                || before.spec != after.spec
                || old.package_name() != name
                || !same_incoming(old, next)
                || old.version == next.version
                || modpkg_node_semver::SemVer::parse(old.version.as_deref()?).is_err()
            {
                return None;
            }
            if !old.edges_out.is_empty() {
                // Do not combine branch pruning with other repairs.
                if repairs.len() != 1 {
                    return None;
                }
                invalid_owner = Some(path);
            }
            // A shared leaf can be invalid only for the root. Count
            // repairs per request and keep other requests valid at the
            // same placement before and after replacing that leaf.
            for request @ (from, key) in &old.edges_in {
                if repairs.contains(request) {
                    invalid += 1;
                } else if !registry_request(actual, old, from, key)
                    || actual.inventory.get(from)?.edges_out.get(key)?.spec
                        != ideal.inventory.get(from)?.edges_out.get(key)?.spec
                {
                    return None;
                }
            }
        } else if !registry_request(actual, old, from, &name) {
            return None;
        } else if old.version != next.version {
            // A shared sibling can stay installed only if the very
            // same registry requests still accept its older version.
            if !same_incoming(old, next) || !registry_requests(actual, old) {
                return None;
            }
            for (from, key) in &old.edges_in {
                if actual.inventory.get(from)?.edges_out.get(key)?.spec
                    != ideal.inventory.get(from)?.edges_out.get(key)?.spec
                {
                    return None;
                }
            }
        }
        if old.target.is_some()
            || !old.errors.is_empty()
            || !registry_request(ideal, next, from, &name)
            || old.package["dependencies"] != next.package["dependencies"]
            || !staged_package(ideal, next)
        {
            return None;
        }
        let mut children = missing_conflicts(&prefix, actual, ideal, old, next, scoped_repairs)?;
        let dir = modules.join(&name);
        // A direct version outside its range can coexist with a
        // satisfying private copy. When this is the only repair, the
        // owner and private offers have the same checked requests and
        // placements as in a complete tree. Keep their versions separate.
        let transfer = children.needs_transfer();
        let owner_offer = transfer
            || (!children.staged.is_empty()
                && (repairs.is_empty()
                    || (repairs.len() == 1
                        && repairs.first().is_some_and(|(from, key)| {
                            from == top && children.installed.contains_key(key)
                        }))));
        let scoped_replacement = replace && name.starts_with('@');
        if scoped_replacement {
            // The replacement is a script-free leaf. Its sibling's
            // satisfying private copy stays at a separate location.
            if old.edges_in.len() != 1
                || !old.edges_out.is_empty()
                || !next.edges_out.is_empty()
                || !no_runtime_entries(&next.package)
                || !script_free_parent(&old.package, &dir)
                || !script_free(&next.package, None)
            {
                return None;
            }
        } else if name.starts_with('@')
            && !owner_offer
            && (old.version != next.version || children.installed != children.staged)
        {
            return None;
        }
        if children.installed.is_empty() && transfer {
            if !dir.symlink_metadata().ok()?.is_dir() {
                return None;
            }
            children.empty_directory = match dir.join("node_modules").symlink_metadata() {
                Ok(meta) if meta.is_dir() => true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                _ => return None,
            };
        }
        if old.version != next.version && owner_offer {
            children.staged_owner = Some(next.version.clone()?);
        }
        count += children.missing().count();
        for key in children.staged_dependencies.keys() {
            pending.insert(Owner(format!("{name}/node_modules/{key}")));
        }
        let leaf = Leaf {
            version: old.version.clone()?,
            dependencies: old.package["dependencies"].clone(),
            hoisted: true,
            action: if replace {
                Action::Replace {
                    version: next.version.clone()?,
                    require_unpinned: scoped_replacement,
                }
            } else {
                Action::Keep
            },
            nested: (!children.staged.is_empty()).then_some(children),
        };
        if !leaf.matches(&dir, &name).ok()? {
            return None;
        }
        leaves.insert(name, leaf);
    }
    if hoists != 0 && invalid_owner.is_none() {
        return None;
    }
    if let Some(owner) = invalid_owner {
        // The global parent is being replaced. Its direct requests no
        // longer keep the invalid owner's private dependencies alive.
        // Restrict pruning to complete, plain, flat registry graphs.
        if leaves.len() != root.edges_out.len() + hoists
            || leaves.values().any(|leaf| leaf.nested.is_some())
        {
            return None;
        }
        let mut retired = actual.invalid_replacement_set(top);
        // A valid outside request can keep the entire branch out of
        // the prune set. The direct owner itself must still change to
        // satisfy the root. Its other requests accept both versions.
        retired.insert(owner);
        for path in retired {
            let old = actual.inventory.get(&path)?;
            let next = ideal.inventory.get(&path)?;
            if !same_incoming(old, next) || !unpinned(&old.package) {
                return None;
            }
            leaves.get_mut(path.strip_prefix(&prefix)?)?.action = Action::Replace {
                version: next.version.clone()?,
                require_unpinned: true,
            };
        }
    }
    // A broken conflict can coexist with missing direct dependencies
    // or hoists. Each such request must be absent in the actual graph
    // and resolve to a validated direct placement in the ideal graph.
    let mut missing = 0;
    let mut direct = 0;
    for (from, key) in repairs {
        let old = actual.inventory.get(from)?.edges_out.get(key)?;
        if actual.edge_error(old) != Some("MISSING") {
            continue;
        }
        let new = ideal.inventory.get(from)?.edges_out.get(key)?;
        let path = format!("{prefix}{key}");
        if old.spec != new.spec
            || old.raw_spec != old.spec
            || old.override_key.is_some()
            || new.to.as_deref() != Some(path.as_str())
            || actual.inventory.get(&path).is_some()
        {
            return None;
        }
        if from == top {
            direct += 1;
        } else {
            let owner = from.strip_prefix(&prefix)?;
            leaves.get(owner)?;
            pending.insert(Owner(owner.to_owned()));
        }
        missing += 1;
    }
    // Direct replacements keep their incoming placements. A separate
    // nested conflict may therefore be repaired in the same parent move.
    if (invalid == 0
        && count == 0
        && (!repairs.is_empty() || !leaves.values().any(|leaf| leaf.nested.is_some())))
        || leaves.len() + direct != root.edges_out.len() + hoists
        || invalid + count + missing != repairs.len()
    {
        return None;
    }
    if pending.is_empty() && missing == 0 {
        return Some((leaves, Placement::new()));
    }
    let order = placement(&prefix, actual, ideal, &leaves, pending, count, false)?;
    check_missing(&modules, &leaves, &order)?;
    Some((leaves, order))
}

// Enumerate only real directories. An empty scope is not an installed
// package and cannot authorize a parent replacement.
fn scope_members(modules: &Path, scope: &str) -> Option<Vec<String>> {
    let dir = modules.join(scope);
    if !dir.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let key = format!("{scope}/{}", entry.file_name().into_string().ok()?);
        if !direct_slot(&key, true) || !entry.file_type().ok()?.is_dir() {
            return None;
        }
        names.push(key);
    }
    (!names.is_empty()).then_some(names)
}

fn checked_leaf(
    dir: &Path,
    prefix: &str,
    key: &str,
    actual: &Tree,
    ideal: &Tree,
    checked: &mut BTreeSet<String>,
    allow_private: bool,
) -> Option<Leaf> {
    let path = format!("{prefix}{key}");
    let old = actual.inventory.get(&path)?;
    let new = ideal.inventory.get(&path)?;
    let top = prefix.strip_suffix("/node_modules/")?;
    // Only a direct owner can retain a satisfying private placement
    // when the root is missing a different version of the same name.
    let nested = if allow_private && old.edges_in.len() == 1 {
        nested_request(prefix, actual, ideal, old, new)
    } else {
        None
    };
    if old.target.is_some()
        || !old.errors.is_empty()
        || !same_incoming(old, new)
        || !registry_requests(actual, old)
        || !old.edges_in.iter().all(|(from, name)| {
            (from == top
                || from
                    .strip_prefix(prefix)
                    .is_some_and(|slot| direct_slot(slot, true)))
                && ideal
                    .inventory
                    .get(from)
                    .and_then(|owner| owner.edges_out.get(name))
                    .is_some_and(|edge| ideal.satisfied_by(edge, old))
        })
        || !staged_package(ideal, new)
        || !same_runtime_entries(&new.package, &old.package["dependencies"])
        || (nested.is_none() && !stable_requests(prefix, actual, ideal, old, new, checked))
        || !script_free(&new.package, None)
        || !script_free_parent(&old.package, dir)
    {
        return None;
    }
    let leaf = Leaf {
        version: old.version.clone()?,
        dependencies: old.package["dependencies"].clone(),
        hoisted: true,
        nested,
        action: if old.version == new.version {
            Action::Keep
        } else {
            Action::CheckedOffer(new.version.clone()?)
        },
    };
    leaf.matches(dir, key).ok()?.then_some(leaf)
}

/// Retain only validated ordinary directories and their checked children.
pub(super) fn plan(
    parent: &Path,
    prefix: &str,
    actual: &Tree,
    ideal: &Tree,
) -> Option<(Leaves, Placement)> {
    let modules = parent.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let mut leaves = Leaves::new();
    let mut checked = BTreeSet::new();
    let mut transitive_scope = false;
    let hoisted = actual
        .inventory
        .iter()
        .any(|(loc, node)| loc.starts_with(prefix) && !node.edges_out.is_empty());
    for entry in fs::read_dir(&modules).ok()? {
        let entry = entry.ok()?;
        let key = entry.file_name().into_string().ok()?;
        if key.starts_with('@') {
            for name in scope_members(&modules, &key)? {
                let top = prefix.strip_suffix("/node_modules/")?;
                let old = actual.inventory.get(&format!("{prefix}{name}"))?;
                let direct = old.edges_in.iter().any(|(from, _)| from == top);
                transitive_scope |= !direct;
                let leaf = checked_leaf(
                    &modules.join(&name),
                    prefix,
                    &name,
                    actual,
                    ideal,
                    &mut checked,
                    direct,
                )?;
                leaves.insert(name, leaf);
            }
            continue;
        }
        super::super::link::check(&key).ok()?;
        let location = format!("{prefix}{key}");
        let old = actual.inventory.get(&location)?;
        let new = ideal.inventory.get(&location)?;
        let version = old.version.as_ref()?;
        let leaf = Leaf {
            version: version.clone(),
            dependencies: old.package["dependencies"].clone(),
            hoisted,
            action: Action::Keep,
            nested: nested_request(prefix, actual, ideal, old, new),
        };
        // A satisfying owner may predate the latest offer. Only fill
        // missing packages when its requests, placements and incoming
        // owners are unchanged and every ideal edge accepts the old copy.
        if old.target.is_some()
            || !old.errors.is_empty()
            || (hoisted && (!registry_requests(actual, old) || !registry_requests(ideal, new)))
            || (!old.edges_out.is_empty()
                && old.version != new.version
                && (!same_incoming(old, new) || !staged_package(ideal, new)))
            || (leaf.nested.is_none()
                && !stable_requests(prefix, actual, ideal, old, new, &mut checked))
            || !new.package["bin"].is_null()
            || new.edges_in.is_empty()
            || !new.edges_in.iter().all(|(from, name)| {
                ideal
                    .inventory
                    .get(from)
                    .and_then(|node| node.edges_out.get(name))
                    .is_some_and(|edge| edge.prod() && ideal.satisfied_by(edge, old))
            })
            || !leaf.matches(&entry.path(), &key).ok()?
        {
            return None;
        }
        leaves.insert(key, leaf);
    }
    if transitive_scope {
        require_reachable(prefix, actual, &leaves)?;
    }
    let order = hoisted_order(prefix, actual, ideal, &leaves)?;
    check_missing(&modules, &leaves, &order)?;
    Some((leaves, order))
}

fn require_reachable(prefix: &str, actual: &Tree, leaves: &Leaves) -> Option<()> {
    let top = prefix.strip_suffix("/node_modules/")?;
    let owner = actual.inventory.get(top)?;
    let roots = owner.edges_out.iter().filter_map(|(name, edge)| {
        (edge.prod()
            && edge.to.as_deref() == Some(format!("{prefix}{name}").as_str())
            && actual.edge_valid(edge))
        .then_some(name)
    });
    all_reachable(leaves, roots).then_some(())
}

// A cycle has incoming requests even when it is disconnected. Follow
// only validated retained slots, never a missing or nested branch.
fn all_reachable<'a>(leaves: &'a Leaves, roots: impl Iterator<Item = &'a String>) -> bool {
    let mut pending: Vec<_> = roots.collect();
    let mut seen = BTreeSet::new();
    while let Some(name) = pending.pop() {
        let Some(leaf) = leaves.get(name) else {
            continue;
        };
        if !seen.insert(name) || leaf.nested.is_some() {
            continue;
        }
        if let Some(requests) = leaf.dependencies.as_object() {
            pending.extend(requests.keys());
        }
    }
    seen.len() == leaves.len()
}

fn known_scope<T>(leaves: &BTreeMap<String, T>, scope: &str) -> bool {
    let prefix = format!("{scope}/");
    leaves
        .range(prefix.clone()..)
        .next()
        .is_some_and(|(key, _)| key.starts_with(&prefix))
}

fn check_missing(modules: &Path, leaves: &Leaves, order: &Placement) -> Option<()> {
    let mut missing = BTreeMap::new();
    let direct = leaves
        .values()
        .filter(|leaf| leaf.nested.is_none())
        .filter_map(|leaf| leaf.dependencies.as_object())
        .flat_map(|deps| deps.keys())
        .filter(|key| !leaves.contains_key(*key));
    for name in direct.chain(order.keys()) {
        // A shared child needs only one filesystem check. Distinct
        // spellings can collide on a case-insensitive volume.
        if let Some(previous) = missing.insert(name.to_ascii_lowercase(), name) {
            if previous != name {
                return None;
            }
            continue;
        }
        if !direct_slot(name, order.contains_key(name)) || super::super::link::check(name).is_err()
        {
            return None;
        }
        // Never inspect a child through an untracked scope. Publication
        // rechecks the entire directory before moving any sibling.
        let mut slot = name.as_str();
        if let Some((scope, _)) = name.split_once('/') {
            if known_scope(leaves, scope) {
                if !modules.join(scope).symlink_metadata().ok()?.is_dir() {
                    return None;
                }
            } else {
                slot = scope;
            }
        }
        if !modules
            .join(slot)
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return None;
        }
    }
    Some(())
}

/// Remove only disposable staged copies, then move the original sibling
/// directories into the new tree. Keep both trees recoverable on rollback.
pub(super) fn publish(
    base: &Path,
    target: &Path,
    source: &Path,
    leaves: &Leaves,
) -> Result<(), String> {
    publish_with(base, target, source, leaves, |from, to| {
        fs::rename(from, to)
    })
}

/// Verify the original membership and staged command targets again
/// immediately before replacing or moving any installed directory.
pub(super) fn validate_publication(
    target: &Path,
    source: &Path,
    leaves: &Leaves,
) -> Result<(), String> {
    let installed = target.join("node_modules");
    let staged = source.join("node_modules");
    for dir in [target, source, &installed, &staged] {
        if !dir.symlink_metadata().map_err(io_error)?.is_dir() {
            return Err("EINVALIDLOCATION: unexpected global subtree".into());
        }
    }
    let commands = || leaves.values().filter_map(Leaf::commands);
    let has_commands = commands().next().is_some();
    let link = commands().any(|bin| bin.link);
    if has_commands && !known_commands(&installed, leaves) {
        return Err("EEXIST: global bin directory changed".into());
    }
    let mut remaining = leaves.len();
    for entry in fs::read_dir(&installed).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let key = entry
            .file_name()
            .into_string()
            .map_err(|_| "EINVALIDLOCATION")?;
        if key == ".bin" && has_commands && entry.file_type().map_err(io_error)?.is_dir() {
            continue;
        }
        if key.starts_with('@') {
            if !known_scope(leaves, &key) {
                return Err("EEXIST: untracked global scope".into());
            }
            let names = scope_members(&installed, &key).ok_or("EINVALIDLOCATION: changed scope")?;
            if !staged
                .join(&key)
                .symlink_metadata()
                .map_err(io_error)?
                .is_dir()
            {
                return Err("EINVALIDLOCATION: changed staged scope".into());
            }
            for name in names {
                let leaf = leaves.get(&name).ok_or("EEXIST: global scope changed")?;
                let disposable = staged.join(&name);
                let verified = leaf.matches_scoped_offer(&disposable, &name)?;
                if !verified
                    && matches!(
                        leaf.action,
                        Action::CheckedOffer(_) | Action::Replace { .. }
                    )
                {
                    return Err("EMANIFESTMISMATCH: unexpected scoped offer".into());
                }
                if !verified || !leaf.matches(&installed.join(&name), &name)? {
                    return Err("EINVALIDLOCATION: changed scope member".into());
                }
                remaining = remaining
                    .checked_sub(1)
                    .ok_or("EEXIST: global scope changed")?;
            }
            continue;
        }
        let leaf = leaves.get(&key).ok_or("EEXIST: global subtree changed")?;
        if !leaf.matches(&entry.path(), &key)? {
            return Err("EEXIST: global subtree changed".into());
        }
        // These flat replacements were selected from the registry
        // manifest. Verify the extracted directory and declarations
        // before moving the installed parent or any edited sibling.
        if let Action::Replace { version, .. } = &leaf.action
            && !leaf_manifest(&staged.join(&key), &key, version)?.is_some_and(|pkg| {
                ordinary_manifest(&pkg) && pkg["dependencies"] == leaf.dependencies
            })
        {
            return Err("EMANIFESTMISMATCH: unexpected replacement package".into());
        }
        remaining = remaining
            .checked_sub(1)
            .ok_or("EEXIST: global subtree changed")?;
    }
    if remaining != 0 {
        return Err("ENOENT: global subtree changed".into());
    }
    // The original links are inside the parent being replaced. Preserve
    // their exact targets, including the contents of Windows launchers.
    if link {
        let bin = staged.join(".bin");
        if !bin.symlink_metadata().map_err(io_error)?.is_dir() {
            return Err("EINVALIDLOCATION: unexpected staged bin directory".into());
        }
        for existing in commands().flat_map(|commands| &commands.owned) {
            let next = bin.join(existing.file_name().ok_or("EINVALIDLOCATION")?);
            #[cfg(unix)]
            let same = fs::read_link(existing).map_err(io_error)?
                == fs::read_link(next).map_err(io_error)?;
            #[cfg(windows)]
            let same = next.symlink_metadata().map_err(io_error)?.is_file()
                && fs::read(existing).map_err(io_error)? == fs::read(next).map_err(io_error)?;
            #[cfg(not(any(unix, windows)))]
            let same = false;
            if !same {
                return Err("EEXIST: command target changed".into());
            }
        }
    }
    Ok(())
}

fn publish_with(
    base: &Path,
    target: &Path,
    source: &Path,
    leaves: &Leaves,
    mut move_leaf: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    validate_publication(target, source, leaves)?;
    let installed = target.join("node_modules");
    let staged = source.join("node_modules");
    let commands = || leaves.values().filter_map(Leaf::commands);
    // With linking disabled, npm removes launchers of replaced packages
    // without regenerating them. Transfer only existing, owned launchers
    // of retained siblings. Never synthesize a link from its declaration.
    let keep_commands = || {
        commands()
            .filter(|bin| !bin.link && !bin.missing)
            .flat_map(|bin| &bin.owned)
    };
    if keep_commands().next().is_some() {
        fs::create_dir(staged.join(".bin")).map_err(io_error)?;
    }
    let retained = || {
        leaves
            .iter()
            .filter(|(_, leaf)| leaf.retained())
            .map(|(key, _)| key)
    };
    let backup = tempfile::tempdir_in(base).map_err(io_error)?;
    let detached = backup.path().join("children");
    for key in retained() {
        let leaf = &leaves[key];
        if let Some(children) = &leaf.nested
            && children.needs_transfer()
        {
            if leaf
                .nested_manifest(
                    &staged.join(key),
                    key,
                    children.staged_owner.as_deref().unwrap_or(&leaf.version),
                    &children.staged,
                    Some(&children.staged_dependencies),
                    false,
                )?
                .is_none()
            {
                return Err("EMANIFESTMISMATCH: unexpected nested dependency".into());
            }
            let branch = detached.join(key);
            fs::create_dir_all(branch.parent().ok_or("EINVALIDLOCATION")?).map_err(io_error)?;
            fs::rename(staged.join(key).join("node_modules"), branch).map_err(io_error)?;
        }
        fs::remove_dir_all(staged.join(key)).map_err(io_error)?;
    }
    let old = backup.path().join("previous");
    fs::rename(target, &old).map_err(io_error)?;
    let mut moved = Vec::with_capacity(leaves.len());
    let mut placed = false;
    let result = (|| {
        fs::rename(source, target)?;
        placed = true;
        for command in keep_commands() {
            let name = command
                .file_name()
                .ok_or_else(|| std::io::Error::other("invalid command"))?;
            let previous_bin = old.join("node_modules/.bin");
            let current_bin = installed.join(".bin");
            let previous = previous_bin.join(name);
            let current = current_bin.join(name);
            if !previous_bin.symlink_metadata()?.is_dir()
                || !current_bin.symlink_metadata()?.is_dir()
                || !current
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(std::io::Error::other("global command changed"));
            }
            move_leaf(&previous, &current)?;
            moved.push((previous, current));
        }
        for key in retained() {
            let previous = old.join("node_modules").join(key);
            let current = installed.join(key);
            if let Some((scope, _)) = key.split_once('/')
                && (!old
                    .join("node_modules")
                    .join(scope)
                    .symlink_metadata()?
                    .is_dir()
                    || !installed.join(scope).symlink_metadata()?.is_dir()
                    || !current
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
            {
                return Err(std::io::Error::other("global scope changed"));
            }
            move_leaf(&previous, &current)?;
            moved.push((previous, current));
            if let Some(nested) = &leaves[key].nested
                && nested.needs_transfer()
            {
                let children = installed.join(key).join("node_modules");
                let branch = detached.join(key);
                if nested.installed.is_empty() && !nested.empty_directory {
                    move_leaf(&branch, &children)?;
                    moved.push((branch, children));
                } else {
                    // Retain the existing directory, including local edits.
                    // Journal each addition for rollback in reverse order.
                    if !children.symlink_metadata()?.is_dir() {
                        return Err(std::io::Error::other("global subtree changed"));
                    }
                    for key in nested.missing() {
                        // A sole scoped addition moves the directory as one
                        // unit. Never traverse an existing destination scope.
                        let name = key.split_once('/').map_or(key.as_str(), |(scope, _)| scope);
                        let dst = children.join(name);
                        if !dst
                            .symlink_metadata()
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                        {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::AlreadyExists,
                                "global child appeared",
                            ));
                        }
                        let src = branch.join(name);
                        move_leaf(&src, &dst)?;
                        moved.push((src, dst));
                    }
                }
            }
        }
        Ok::<_, std::io::Error>(())
    })();
    if let Err(err) = result {
        let recover = || {
            for (previous, current) in moved.into_iter().rev() {
                fs::rename(current, previous)?;
            }
            if placed {
                fs::rename(target, source)?;
            }
            fs::rename(&old, target)
        };
        if let Err(rollback) = recover() {
            return Err(format!(
                "{err}. Rollback failed ({rollback}). Recover files from {}",
                backup.keep().display()
            ));
        }
        return Err(io_error(err));
    }
    backup.close().map_err(io_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn disconnected_flat_cycle_cannot_authorize_a_transitive_offer() {
        check_cycle_reachability("a", "b");
    }

    #[test]
    fn disconnected_scoped_cycle_cannot_authorize_a_partial_repair() {
        check_cycle_reachability("@scope/a", "@scope/b");
    }

    fn check_cycle_reachability(a: &str, b: &str) {
        let leaf = |name: &str| Leaf {
            version: "1.0.0".into(),
            dependencies: json!({(name):"1"}),
            hoisted: true,
            nested: None,
            action: Action::Keep,
        };
        let leaves = Leaves::from([
            ("keep".into(), leaf("missing")),
            (a.into(), leaf(b)),
            (b.into(), leaf(a)),
        ]);
        let mut roots = vec!["keep".to_owned()];
        assert!(!all_reachable(&leaves, roots.iter()));
        roots.push(a.into());
        assert!(all_reachable(&leaves, roots.iter()));
    }

    #[test]
    fn scoped_slots_require_explicit_support_and_a_single_valid_name() {
        assert!(direct_slot("@scope/tool", true));
        assert!(!direct_slot("@scope/tool", false));
        for name in [
            "@scope/../tool",
            "@scope/tool/node_modules/child",
            "@scope/.bin",
            "@scope/node_modules",
            "tool/child",
        ] {
            assert!(!direct_slot(name, true), "{name}");
        }
    }

    #[test]
    fn script_free_registry_refresh_rejects_implicit_and_declared_hooks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let ordinary = json!({"scripts":{"test":"test"}});
        assert!(script_free(&ordinary, Some(path)));
        assert!(!script_free(&json!({"hasInstallScript":true}), None));
        assert!(!script_free(&json!({"gypfile":true}), None));
        for event in ["preinstall", "install", "postinstall"] {
            assert!(!script_free(
                &json!({"scripts":{(event):"run"}}),
                Some(path)
            ));
        }
        fs::write(path.join("binding.gyp"), "{}").unwrap();
        assert!(!script_free(&ordinary, Some(path)));
    }

    #[test]
    fn script_free_files_rechecks_staged_hooks_and_directory_membership() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("node_modules/keep");
        fs::create_dir_all(&child).unwrap();
        let leaves = Leaves::from([(
            "keep".into(),
            Leaf {
                version: "1.0.0".into(),
                dependencies: Value::Null,
                hoisted: true,
                nested: None,
                action: Action::Keep,
            },
        )]);
        let file = child.join("package.json");
        let mut package = json!({"name":"keep","version":"1.0.0"});
        fs::write(&file, package.to_string()).unwrap();
        assert!(script_free_files(root, &leaves).unwrap());
        let extra = root.join("node_modules/extra");
        fs::create_dir(&extra).unwrap();
        assert!(!script_free_files(root, &leaves).unwrap());
        fs::remove_dir(extra).unwrap();
        package["scripts"] = json!({"postinstall":"run"});
        fs::write(file, package.to_string()).unwrap();
        assert!(!script_free_files(root, &leaves).unwrap());
    }

    #[test]
    fn disabled_link_transfer_restores_existing_commands_on_later_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let pkg = json!({"name":"tool","version":"1.0.0","bin":{"tool":"bin.js"}});
        for root in [&target, &source] {
            let path = root.join("node_modules/tool");
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("package.json"), pkg.to_string()).unwrap();
            fs::write(path.join("bin.js"), "#!/usr/bin/env node\n").unwrap();
        }
        let path = target.join("node_modules/tool");
        let mut links = modpkg_bin_links::BinLinks::default();
        links.link(&path, &pkg, false, false, false).unwrap();
        let owned = modpkg_bin_links::owned_local_paths(&path, &pkg).unwrap();
        assert!(!owned.is_empty());
        let leaves = Leaves::from([(
            "tool".into(),
            Leaf {
                version: "1.0.0".into(),
                dependencies: Value::Null,
                hoisted: true,
                nested: None,
                action: Action::Executable(Commands {
                    manifest: pkg["bin"].clone(),
                    owned: owned.clone(),
                    missing: false,
                    link: false,
                }),
            },
        )]);
        let mut moved = 0;
        let error = publish_with(base, &target, &source, &leaves, |from, to| {
            if to == path {
                return Err(std::io::Error::other("injected failure"));
            }
            moved += 1;
            fs::rename(from, to)
        })
        .unwrap_err();
        assert!(error.contains("injected failure"), "{error}");
        assert_eq!(moved, owned.len());
        assert_eq!(
            modpkg_bin_links::owned_local_paths(&path, &pkg).unwrap(),
            owned
        );
    }

    #[test]
    fn shared_hoist_checks_all_incoming_requests_before_reuse() {
        use modpkg_arborist::{Arborist, Shrinkwrap};
        let tree = |installed: bool, invalid: bool| {
            let mut packages = json!({"":{}});
            for n in 0..128 {
                let range = if invalid && n == 127 { "2" } else { "1" };
                packages[format!("node_modules/owner-{n}")] = json!({
                    "version":"1.0.0","dependencies":{"shared":range}
                });
            }
            if installed {
                packages["node_modules/shared"] = json!({
                    "version":"1.0.0", "integrity":"sha512-fixture"
                });
            }
            let lock =
                Shrinkwrap::from_json(json!({"lockfileVersion":3, "packages":packages})).unwrap();
            Arborist::load_from_shrinkwrap(lock, None).unwrap()
        };
        let actual = tree(false, false);
        for invalid in [false, true] {
            let ideal = tree(true, invalid);
            let mut checked = BTreeSet::new();
            for n in 0..128 {
                let path = format!("node_modules/owner-{n}");
                let old = actual.inventory.get(&path).unwrap();
                let new = ideal.inventory.get(&path).unwrap();
                assert_eq!(
                    stable_requests("node_modules/", &actual, &ideal, old, new, &mut checked),
                    !invalid
                );
                assert_eq!(checked.len(), usize::from(!invalid));
                if invalid {
                    break;
                }
            }
        }
    }

    #[test]
    fn same_version_cannot_authorize_a_non_registry_sibling() {
        use modpkg_arborist::{Arborist, Shrinkwrap};
        for request in [
            "^1",
            "file:../util",
            "npm:util@1",
            "https://example.test/util.tgz",
            "github:user/repo",
        ] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3, "packages":{
                    "":{"dependencies":{"util":request}},
                    "node_modules/util":{"version":"1.0.0"}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let node = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(registry_requests(&tree, node), request == "^1", "{request}");
        }
        for field in [
            "resolved",
            "_resolved",
            "_from",
            "_requested",
            "link",
            "inBundle",
            "bundleDependencies",
        ] {
            let mut pkg = json!({"name":"util","version":"1.0.0"});
            pkg[field] = json!("file:../util");
            assert!(!ordinary_manifest(&pkg), "{field}");
        }
    }

    #[test]
    fn scoped_publication_distinguishes_the_offer_from_the_retained_version() {
        let tmp = tempfile::tempdir().unwrap();
        let installed = tmp.path().join("old");
        let staged = tmp.path().join("new");
        let key = "@scope/keep";
        let write = |base: &Path, version: &str| {
            let dir = base.join("node_modules").join(key);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("package.json"),
                json!({"name":key,"version":version}).to_string(),
            )
            .unwrap();
        };
        let leaves = Leaves::from([(
            key.to_owned(),
            Leaf {
                version: "1.0.0".into(),
                dependencies: Value::Null,
                hoisted: true,
                nested: None,
                action: Action::CheckedOffer("1.1.0".into()),
            },
        )]);
        write(&installed, "1.0.0");
        write(&staged, "1.0.0");
        assert_eq!(
            script_free_staged_files(&staged, &leaves, &Leaves::new()).unwrap_err(),
            "EMANIFESTMISMATCH"
        );
        assert!(validate_publication(&installed, &staged, &leaves).is_err());
        write(&staged, "1.1.0");
        assert!(script_free_staged_files(&staged, &leaves, &Leaves::new()).unwrap());
        assert_eq!(
            script_free_files(&staged, &leaves).unwrap_err(),
            "EMANIFESTMISMATCH"
        );
        validate_publication(&installed, &staged, &leaves).unwrap();
        write(&installed, "1.1.0");
        assert!(validate_publication(&installed, &staged, &leaves).is_err());
    }

    #[test]
    fn scoped_publication_rechecks_membership_and_rolls_back_prior_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("outer");
        let staged = tmp.path().join("next");
        let mut leaves = Leaves::new();
        let modules = target.join("node_modules");
        let scope = modules.join("@scope");
        for name in ["@scope/a", "@scope/b"] {
            for root in [&target, &staged] {
                let dir = root.join("node_modules").join(name);
                fs::create_dir_all(&dir).unwrap();
                fs::write(
                    dir.join("package.json"),
                    json!({"name":name, "version":"1.0.0"}).to_string(),
                )
                .unwrap();
            }
            fs::write(modules.join(name).join("edit"), name).unwrap();
            leaves.insert(
                name.to_owned(),
                Leaf {
                    version: "1.0.0".into(),
                    dependencies: Value::Null,
                    hoisted: true,
                    nested: None,
                    action: Action::Keep,
                },
            );
        }
        let order = Placement::from([("@scope/tool".into(), 0)]);
        assert!(check_missing(&modules, &leaves, &order).is_some());
        let tool = scope.join("tool");
        fs::create_dir(&tool).unwrap();
        assert!(check_missing(&modules, &leaves, &order).is_none());
        assert!(validate_publication(&target, &staged, &leaves).is_err());
        fs::remove_dir(&tool).unwrap();
        fs::create_dir(staged.join("node_modules/@scope/tool")).unwrap();
        #[cfg(unix)]
        for dir in [&scope, &staged.join("node_modules/@scope")] {
            let saved = tmp.path().join("saved");
            fs::rename(dir, &saved).unwrap();
            std::os::unix::fs::symlink(&saved, dir).unwrap();
            assert!(validate_publication(&target, &staged, &leaves).is_err());
            fs::remove_file(dir).unwrap();
            fs::rename(saved, dir).unwrap();
        }
        let mut moved = 0;
        let result = publish_with(tmp.path(), &target, &staged, &leaves, |from, to| {
            moved += 1;
            if moved == 2 {
                return Err(std::io::Error::other("interrupted scope transfer"));
            }
            fs::rename(from, to)
        });
        assert!(result.is_err());
        assert_eq!(moved, 2);
        assert!(!tool.exists());
        for name in leaves.keys() {
            assert_eq!(
                fs::read_to_string(modules.join(name).join("edit")).unwrap(),
                name.as_str()
            );
        }
    }

    #[test]
    fn scoped_additions_never_use_an_untracked_or_linked_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let modules = tmp.path();
        let leaves = Leaves::new();
        let order = Placement::from([("@scope/tool".into(), 0)]);
        assert!(check_missing(modules, &leaves, &order).is_some());
        let scope = modules.join("@scope");
        fs::create_dir(&scope).unwrap();
        assert!(check_missing(modules, &leaves, &order).is_none());
        #[cfg(unix)]
        {
            fs::remove_dir(&scope).unwrap();
            std::os::unix::fs::symlink("missing", &scope).unwrap();
            assert!(check_missing(modules, &leaves, &order).is_none());
        }
    }

    #[test]
    fn missing_hoisted_names_must_be_distinct_on_case_insensitive_volumes() {
        let modules = tempfile::tempdir().unwrap();
        let parent = |dependencies| Leaf {
            version: "1.0.0".into(),
            dependencies,
            hoisted: true,
            action: Action::Keep,
            nested: None,
        };
        let mut leaves = Leaves::from([
            ("one".into(), parent(json!({"util":"1","wrappy":"1"}))),
            ("two".into(), parent(json!({"util":"^1.0.0"}))),
        ]);
        assert!(check_missing(modules.path(), &leaves, &Placement::new()).is_some());
        let shared = Placement::from([("util".into(), 0), ("alpha".into(), 1)]);
        assert!(check_missing(modules.path(), &leaves, &shared).is_some());
        let conflicting = Placement::from([("Util".into(), 1)]);
        assert!(check_missing(modules.path(), &leaves, &conflicting).is_none());
        fs::write(modules.path().join("alpha"), "unmanaged").unwrap();
        assert!(check_missing(modules.path(), &leaves, &shared).is_none());
        leaves.insert("two".into(), parent(json!({"Util":"1"})));
        assert!(check_missing(modules.path(), &leaves, &Placement::new()).is_none());
        leaves.remove("two");
        fs::create_dir(modules.path().join("wrappy")).unwrap();
        assert!(check_missing(modules.path(), &leaves, &Placement::new()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn dangling_child_requires_an_unchanged_link_and_an_absent_direct_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let modules = root.join("node_modules");
        fs::create_dir(&modules).unwrap();
        let path = modules.join("keep");
        let raw = Path::new("../missing");
        std::os::unix::fs::symlink(raw, &path).unwrap();
        let leaf = Leaf {
            version: "1.0.0".into(),
            dependencies: Value::Null,
            hoisted: true,
            action: Action::Dangling(raw.to_owned()),
            nested: None,
        };
        assert!(leaf.matches(&path, "keep").unwrap());
        let target = root.join("missing");
        std::os::unix::fs::symlink("elsewhere", &target).unwrap();
        assert!(!leaf.matches(&path, "keep").unwrap());
        fs::remove_file(&target).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(!leaf.matches(&path, "keep").unwrap());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("../other", &path).unwrap();
        assert!(!leaf.matches(&path, "keep").unwrap());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("../../external", &path).unwrap();
        assert!(dangling_target(&path).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn scoped_private_child_rejects_a_redirected_completely_populated_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("keep");
        let modules = parent.join("node_modules");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&modules).unwrap();
        fs::create_dir_all(outside.join("util")).unwrap();
        let deps = json!({"@scope/util":"1"});
        fs::write(
            parent.join("package.json"),
            json!({"name":"keep", "version":"1.0.0","dependencies":deps}).to_string(),
        )
        .unwrap();
        fs::write(
            outside.join("util/package.json"),
            json!({"name":"@scope/util","version":"1.0.0"}).to_string(),
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside, modules.join("@scope")).unwrap();
        let leaf = Leaf {
            version: "1.0.0".into(),
            dependencies: deps,
            hoisted: true,
            nested: Some(Nested {
                installed: BTreeMap::from([("@scope/util".into(), "1.0.0".into())]),
                ..Nested::default()
            }),
            action: Action::Keep,
        };
        let error = leaf.matches(&parent, "keep").unwrap_err();
        assert!(error.contains("changed private scope"), "{error}");
    }

    #[test]
    fn nested_retention_rechecks_directory_membership_and_child_source() {
        let tmp = tempfile::tempdir().unwrap();
        let installed = tmp.path().join("keep");
        let modules = installed.join("node_modules");
        let child = modules.join("util");
        fs::create_dir_all(&child).unwrap();
        let keep = json!({"name":"keep","version":"1.0.0","dependencies":{"util":"1"}});
        fs::write(installed.join("package.json"), keep.to_string()).unwrap();
        let leaf = Leaf {
            version: "1.0.0".to_owned(),
            dependencies: keep["dependencies"].clone(),
            hoisted: true,
            action: Action::Keep,
            nested: Some(Nested {
                installed: BTreeMap::from([("util".into(), "1.0.0".into())]),
                ..Nested::default()
            }),
        };
        let mut util = json!({"name":"util","version":"1.0.0"});
        fs::write(child.join("package.json"), util.to_string()).unwrap();
        assert!(leaf.matches(&installed, "keep").unwrap());
        let checked = || {
            leaf.nested_manifest(
                &installed,
                "keep",
                "1.0.0",
                &leaf.nested.as_ref().unwrap().installed,
                None,
                true,
            )
            .unwrap()
        };
        assert_eq!(checked(), Some(keep));
        fs::write(child.join("binding.gyp"), "{}").unwrap();
        assert!(checked().is_none());
        fs::remove_file(child.join("binding.gyp")).unwrap();
        let mut hook = util.clone();
        hook["scripts"] = json!({"postinstall":"echo unexpected"});
        fs::write(child.join("package.json"), hook.to_string()).unwrap();
        assert!(checked().is_none());
        fs::write(child.join("package.json"), util.to_string()).unwrap();
        fs::create_dir(modules.join("extra")).unwrap();
        assert!(!leaf.matches(&installed, "keep").unwrap());
        fs::remove_dir(modules.join("extra")).unwrap();
        util["_resolved"] = json!("file:../util");
        fs::write(child.join("package.json"), util.to_string()).unwrap();
        assert!(!leaf.matches(&installed, "keep").unwrap());
        #[cfg(unix)]
        {
            let moved = tmp.path().join("moved");
            fs::rename(&child, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, &child).unwrap();
            assert!(leaf.matches(&installed, "keep").is_err());
        }
    }

    #[test]
    fn replacement_checks_both_manifests_before_moving_the_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let old = json!({"name":"tool","version":"2.0.0","dependencies":{"keep":"1"}});
        let next = json!({"name":"tool","version":"1.0.0","dependencies":{"keep":"1"}});
        let leaves = Leaves::from([(
            "tool".into(),
            Leaf {
                version: "2.0.0".into(),
                dependencies: old["dependencies"].clone(),
                hoisted: true,
                action: Action::Replace {
                    version: "1.0.0".into(),
                    require_unpinned: true,
                },
                nested: None,
            },
        )]);
        for root in [&target, &source] {
            fs::create_dir_all(root.join("node_modules/tool")).unwrap();
        }
        let installed = target.join("node_modules/tool/package.json");
        let staged = source.join("node_modules/tool/package.json");
        fs::write(&installed, old.to_string()).unwrap();
        fs::write(&staged, next.to_string()).unwrap();
        validate_publication(&target, &source, &leaves).unwrap();
        for (field, value) in [
            ("name", json!("other")),
            ("version", json!("3.0.0")),
            ("dependencies", json!({"keep":"2"})),
            ("_resolved", json!("file:../other")),
        ] {
            let mut changed = next.clone();
            changed[field] = value;
            fs::write(&staged, changed.to_string()).unwrap();
            let err = publish_with(base, &target, &source, &leaves, |_, _| {
                panic!("unexpected move")
            })
            .unwrap_err();
            assert!(err.contains("EMANIFESTMISMATCH"), "{err}");
            assert_eq!(fs::read_to_string(&installed).unwrap(), old.to_string());
        }
        fs::write(&staged, next.to_string()).unwrap();
        for field in ["integrity", "_integrity"] {
            let mut changed = old.clone();
            changed[field] = json!("source-marker");
            fs::write(&installed, changed.to_string()).unwrap();
            let err = publish_with(base, &target, &source, &leaves, |_, _| {
                panic!("unexpected move")
            })
            .unwrap_err();
            assert!(err.contains("EEXIST"), "{err}");
            assert_eq!(fs::read_to_string(&installed).unwrap(), changed.to_string());
        }
    }

    #[test]
    fn changed_staged_owner_version_aborts_before_moving_nested_children() {
        reject_changed_nested_manifest(Some("1.1.0"), "1");
    }

    #[test]
    fn changed_staged_grandchild_request_aborts_before_moving_the_owner() {
        reject_changed_nested_manifest(None, "2");
    }

    fn reject_changed_nested_manifest(staged_owner: Option<&str>, alpha: &str) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let owner = json!({"name":"keep","version":"1.0.0","dependencies":{"util":"1"}});
        for root in [&target, &source] {
            let path = root.join("node_modules/keep");
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("package.json"), owner.to_string()).unwrap();
        }
        let child = source.join("node_modules/keep/node_modules/util");
        fs::create_dir_all(&child).unwrap();
        let pkg = json!({"name":"util","version":"1.0.0","dependencies":{"alpha":alpha}});
        fs::write(child.join("package.json"), pkg.to_string()).unwrap();
        let leaves = Leaves::from([(
            "keep".into(),
            Leaf {
                version: "1.0.0".into(),
                dependencies: owner["dependencies"].clone(),
                hoisted: true,
                action: Action::Keep,
                nested: Some(Nested {
                    staged_owner: staged_owner.map(str::to_owned),
                    staged: BTreeMap::from([("util".into(), "1.0.0".into())]),
                    staged_dependencies: BTreeMap::from([("util".into(), json!({"alpha":"1"}))]),
                    ..Nested::default()
                }),
            },
        )]);
        let err = publish_with(base, &target, &source, &leaves, |_, _| {
            panic!("unexpected move")
        })
        .unwrap_err();
        assert!(err.contains("EMANIFESTMISMATCH"), "{err}");
        assert!(target.join("node_modules/keep/package.json").is_file());
        assert!(!target.join("node_modules/keep/node_modules").exists());
        assert!(child.join("package.json").is_file());
    }

    #[test]
    fn changed_hoisted_request_aborts_before_moving_any_sibling() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let mut leaves = Leaves::new();
        for key in ["keep", "util"] {
            let dependencies = if key == "keep" {
                json!({"util":"1"})
            } else {
                Value::Null
            };
            leaves.insert(
                key.to_owned(),
                Leaf {
                    version: "1.0.0".to_owned(),
                    dependencies: dependencies.clone(),
                    action: Action::Keep,
                    nested: None,
                    hoisted: true,
                },
            );
            for root in [&target, &source] {
                let leaf = root.join("node_modules").join(key);
                fs::create_dir_all(&leaf).unwrap();
                let mut pkg = json!({"name":key,"version":"1.0.0","dependencies":dependencies});
                if root == &target && key == "keep" {
                    pkg["dependencies"]["util"] = json!("2");
                }
                fs::write(leaf.join("package.json"), pkg.to_string()).unwrap();
            }
        }
        let err = publish_with(base, &target, &source, &leaves, |_, _| {
            panic!("unexpected move")
        })
        .unwrap_err();
        assert!(err.contains("global subtree changed"), "{err}");
        for root in [&target, &source] {
            for key in leaves.keys() {
                assert!(
                    root.join("node_modules")
                        .join(key)
                        .join("package.json")
                        .is_file()
                );
            }
        }
    }

    #[test]
    fn partial_transfer_rolls_back_new_leaves_without_replacing_existing_edits() {
        partial_transfer_for("keep");
    }

    #[test]
    fn scoped_private_owner_rollback_preserves_edits_after_partial_transfer() {
        partial_transfer_for("@scope/keep");
    }

    fn partial_transfer_for(owner: &str) {
        for fail_at in [3, 4] {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path();
            let target = base.join("installed");
            let source = base.join("staged");
            let deps = json!({"old":"1","a":"1","b":"1"});
            let mut leaves = Leaves::new();
            for key in [owner, "z"] {
                let dependencies = if key == owner {
                    deps.clone()
                } else {
                    Value::Null
                };
                let nested = (key == owner).then(|| Nested {
                    installed: BTreeMap::from([("old".into(), "1.0.0".into())]),
                    staged: BTreeMap::from([
                        ("old".into(), "1.1.0".into()),
                        ("a".into(), "1.0.0".into()),
                        ("b".into(), "1.0.0".into()),
                    ]),
                    ..Nested::default()
                });
                for root in [&target, &source] {
                    let package = root.join("node_modules").join(key);
                    fs::create_dir_all(&package).unwrap();
                    fs::write(
                        package.join("package.json"),
                        json!({"name":key,"version":"1.0.0","dependencies":dependencies})
                            .to_string(),
                    )
                    .unwrap();
                    if let Some(children) = &nested {
                        let expected = if root == &target {
                            &children.installed
                        } else {
                            &children.staged
                        };
                        for (name, version) in expected {
                            let child = package.join("node_modules").join(name);
                            fs::create_dir_all(&child).unwrap();
                            fs::write(
                                child.join("package.json"),
                                json!({"name":name,"version":version}).to_string(),
                            )
                            .unwrap();
                        }
                    }
                }
                leaves.insert(
                    key.into(),
                    Leaf {
                        version: "1.0.0".into(),
                        dependencies,
                        nested,
                        hoisted: true,
                        action: Action::Keep,
                    },
                );
            }
            let existing = target.join("node_modules").join(owner).join("node_modules");
            fs::write(existing.join("old/edit"), "preserve").unwrap();
            let mut moves = 0;
            let error = publish_with(base, &target, &source, &leaves, |from, to| {
                moves += 1;
                if moves == fail_at {
                    return Err(std::io::Error::other("partial transfer"));
                }
                fs::rename(from, to)
            })
            .unwrap_err();
            assert!(error.contains("partial transfer"), "{error}");
            assert_eq!(moves, fail_at);
            assert_eq!(fs::read_dir(&existing).unwrap().count(), 1);
            assert_eq!(
                fs::read_to_string(existing.join("old/edit")).unwrap(),
                "preserve"
            );
            assert!(
                leaves[owner]
                    .matches(&target.join("node_modules").join(owner), owner)
                    .unwrap()
            );
            assert!(target.join("node_modules/z/package.json").is_file());
        }
    }

    #[test]
    fn failing_second_move_restores_parent_and_both_siblings() {
        failed_transfer(0, 2);
    }

    #[test]
    fn nested_attachment_rolls_back_before_and_after_moving_the_new_child() {
        failed_transfer(1, 2);
        failed_transfer(1, 3);
    }

    #[test]
    fn rollback_restores_two_owners_after_one_or_both_children_move() {
        failed_transfer(2, 3);
        failed_transfer(2, 4);
        failed_transfer(2, 5);
    }

    #[test]
    fn rollback_restores_an_empty_private_directory_before_and_after_attachment() {
        failed_transfer_with_directory(1, 2, true);
        failed_transfer_with_directory(1, 3, true);
    }

    fn failed_transfer(owners: usize, fail_at: usize) {
        failed_transfer_with_directory(owners, fail_at, false);
    }

    fn failed_transfer_with_directory(owners: usize, fail_at: usize, empty_directory: bool) {
        failed_transfer_for(["a", "b", "c"], owners, fail_at, empty_directory);
    }

    #[test]
    fn rollback_restores_a_scoped_private_owner_before_and_after_attaching_its_child() {
        for empty in [true, false] {
            for fail_at in [2, 3] {
                failed_transfer_for(["@scope/a", "b", "c"], 1, fail_at, empty);
            }
        }
    }

    #[test]
    fn rollback_restores_both_scoped_private_owners_after_an_attachment_fails() {
        for fail_at in [4, 5] {
            failed_transfer_for(["@scope/a", "@scope/b", "c"], 2, fail_at, false);
        }
    }

    fn failed_transfer_for(keys: [&str; 3], owners: usize, fail_at: usize, empty_directory: bool) {
        failed_transfer_with_child(keys, owners, fail_at, empty_directory, "c");
    }

    #[test]
    fn scoped_private_child_rolls_back_its_entire_scope_after_attachment() {
        for empty in [true, false] {
            for fail_at in [2, 3] {
                failed_transfer_with_child(["a", "b", "c"], 1, fail_at, empty, "@scope/c");
            }
        }
    }

    #[test]
    fn scoped_private_child_rollback_restores_both_members_of_one_scope() {
        for empty in [true, false] {
            for fail_at in [2, 3] {
                failed_transfer_with_child(
                    ["@scope/a", "@scope/c", "z"],
                    1,
                    fail_at,
                    empty,
                    "@scope/c",
                );
            }
        }
    }

    #[test]
    fn scoped_private_child_rollback_restores_both_separate_scopes() {
        for empty in [true, false] {
            for fail_at in [2, 3] {
                failed_transfer_with_child(
                    ["@a/owner", "@c/util", "z"],
                    1,
                    fail_at,
                    empty,
                    "@c/util",
                );
            }
        }
    }

    fn failed_transfer_with_child(
        keys: [&str; 3],
        owners: usize,
        fail_at: usize,
        empty_directory: bool,
        child_name: &str,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let mut leaves = Leaves::new();
        for (index, key) in keys.into_iter().enumerate() {
            let with_child = index < owners;
            let mut pkg = json!({"name":key,"version":"1.0.0"});
            if with_child {
                pkg["dependencies"] = json!({(child_name):"2"});
                let staged_child = source
                    .join("node_modules")
                    .join(key)
                    .join("node_modules")
                    .join(child_name);
                fs::create_dir_all(&staged_child).unwrap();
                fs::write(
                    staged_child.join("package.json"),
                    json!({"name":child_name,"version":"2.0.0"}).to_string(),
                )
                .unwrap();
            }
            leaves.insert(
                key.to_owned(),
                Leaf {
                    version: "1.0.0".to_owned(),
                    dependencies: pkg["dependencies"].clone(),
                    action: Action::Keep,
                    nested: with_child.then(|| Nested {
                        empty_directory,
                        staged: BTreeMap::from([(child_name.into(), "2.0.0".into())]),
                        ..Nested::default()
                    }),
                    hoisted: owners > 0,
                },
            );
            for root in [&target, &source] {
                let leaf = root.join("node_modules").join(key);
                fs::create_dir_all(&leaf).unwrap();
                fs::write(leaf.join("package.json"), pkg.to_string()).unwrap();
            }
            if with_child && empty_directory {
                fs::create_dir(target.join("node_modules").join(key).join("node_modules")).unwrap();
            }
            fs::write(target.join("node_modules").join(key).join("edit"), key).unwrap();
        }
        fs::write(target.join("old"), "old").unwrap();
        fs::write(source.join("new"), "new").unwrap();
        let mut count = 0;
        let err = publish_with(base, &target, &source, &leaves, |from, to| {
            count += 1;
            if count == fail_at {
                return Err(std::io::Error::other("injected transfer failure"));
            }
            fs::rename(from, to)
        })
        .unwrap_err();
        assert!(err.contains("injected transfer failure"), "{err}");
        assert_eq!(count, fail_at);
        assert!(target.join("old").is_file());
        assert!(!target.join("new").exists());
        assert!(source.join("new").is_file());
        for key in leaves.keys() {
            let children = target.join("node_modules").join(key).join("node_modules");
            if empty_directory && leaves[key].nested.is_some() {
                assert_eq!(fs::read_dir(children).unwrap().count(), 0);
            } else {
                assert!(!children.exists());
            }
            assert_eq!(
                fs::read_to_string(target.join("node_modules").join(key).join("edit")).unwrap(),
                *key
            );
        }
        assert_eq!(fs::read_dir(base).unwrap().count(), 2);
    }
}

//! A named global update can replace a parent without upgrading its
//! satisfying siblings. Preserve the existing directories and local edits.
use super::{io_error, leaf_manifest};
use modpkg_arborist::{Node, Tree};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Default)]
struct Nested {
    installed: BTreeMap<String, String>,
    staged: BTreeMap<String, String>,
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

pub(super) struct Leaf {
    version: String,
    dependencies: Value,
    hoisted: bool,
    nested: Option<Nested>,
    repair_bin: Option<Value>,
    terminal: Option<String>,
}

pub(super) type Leaves = BTreeMap<String, Leaf>;

impl Leaf {
    fn matches(&self, path: &Path, name: &str) -> Result<bool, String> {
        if let Some(bin) = &self.repair_bin {
            let pkg = super::checked_manifest(path, name, &self.version, bin)?;
            return Ok(ordinary_manifest(&pkg)
                && pkg["dependencies"] == self.dependencies
                && path
                    .join("node_modules")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        }
        if let Some(children) = &self.nested
            && !children.installed.is_empty()
        {
            return self.matches_nested(path, name, &children.installed);
        }
        Ok(
            leaf_manifest(path, name, &self.version)?.is_some_and(|pkg| {
                pkg["dependencies"] == self.dependencies
                    && (!self.hoisted || ordinary_manifest(&pkg))
            }),
        )
    }

    fn matches_nested(
        &self,
        path: &Path,
        name: &str,
        children: &BTreeMap<String, String>,
    ) -> Result<bool, String> {
        let pkg = super::plain_manifest(path, name, &self.version)?;
        let modules = path.join("node_modules");
        if !ordinary_manifest(&pkg)
            || pkg["dependencies"] != self.dependencies
            || !modules.symlink_metadata().map_err(io_error)?.is_dir()
        {
            return Ok(false);
        }
        let mut count = 0;
        for entry in fs::read_dir(&modules).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let key = entry
                .file_name()
                .into_string()
                .map_err(|_| "EINVALIDLOCATION")?;
            let Some(version) = children.get(&key) else {
                return Ok(false);
            };
            if !leaf_manifest(&entry.path(), &key, version)?
                .is_some_and(|pkg| ordinary_manifest(&pkg) && pkg["dependencies"].is_null())
            {
                return Ok(false);
            }
            count += 1;
        }
        Ok(count == children.len())
    }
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

// A failed unlink can leave an empty .bin directory. Never follow
// directory links or replace a directory that still contains a shim.
fn empty_bin(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

// A missing executable warrants replacement at the same version.
// Keep non-executable siblings and restrict publication to the one
// executable dependency. Validate all members again before moving.
pub(super) fn missing_bins(parent: &Path, top: &str, tree: &Tree) -> Option<Leaves> {
    let owner = tree.inventory.get(top)?;
    let modules = parent.join("node_modules");
    let bin = modules.join(".bin");
    if !ordinary_manifest(&owner.package)
        || !modules.symlink_metadata().ok()?.is_dir()
        || !(bin
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            || empty_bin(&bin))
    {
        return None;
    }
    let mut leaves = Leaves::new();
    let mut executable = false;
    for edge in owner.edges_out.values() {
        let child = tree.inventory.get(edge.to.as_deref()?)?;
        if child.target.is_some()
            || !child.errors.is_empty()
            || !child.edges_out.is_empty()
            || child.location != format!("{top}/node_modules/{}", edge.name)
            || !registry_requests(tree, child)
            || !ordinary_manifest(&child.package)
        {
            return None;
        }
        let bin = &child.package["bin"];
        if !bin.is_null() {
            if executable || modpkg_bin_links::bins(&child.package).is_empty() {
                return None;
            }
            executable = true;
        }
        leaves.insert(
            edge.name.clone(),
            Leaf {
                version: child.version.clone()?,
                dependencies: child.package["dependencies"].clone(),
                hoisted: true,
                nested: None,
                terminal: None,
                repair_bin: (!bin.is_null()).then(|| bin.clone()),
            },
        );
    }
    executable.then_some(leaves)
}

// Only compare same-version sources for a complete, ordinary set of
// direct dependencies. Replacing a parent with undeclared entries or
// links could otherwise discard files outside the selected graph.
pub(super) fn complete_leaves(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
    named_bin: bool,
) -> bool {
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
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let Ok(name) = entry.file_name().into_string() else {
            return false;
        };
        if named_bin && name == ".bin" && empty_bin(&entry.path()) {
            continue;
        }
        if !deps.contains_key(&name)
            || super::super::link::check(&name).is_err()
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
        if !ordinary_manifest(&before.package)
            || before.version != after.version
            || before.package["bin"] != after.package["bin"]
            || !before.edges_out.is_empty()
            || !after.edges_out.is_empty()
            || !registry_requests(actual, before)
            || !staged_registry(ideal, after)
        {
            return false;
        }
        count += 1;
    }
    count == deps.len()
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

// A missing package can itself require a new hoisted leaf. Both must
// come from the fresh registry tree without redirecting any other edge.
fn missing_terminal(prefix: &str, actual: &Tree, ideal: &Tree, owner: &Node) -> Option<String> {
    if owner.edges_in.len() != 1 || owner.edges_out.len() != 1 {
        return None;
    }
    let (name, edge) = owner.edges_out.iter().next()?;
    let target = format!("{prefix}{name}");
    if edge.to.as_deref() != Some(target.as_str())
        || actual.inventory.get(&target).is_some()
        || owner.package["dependencies"][name].as_str() != Some(edge.spec.as_str())
    {
        return None;
    }
    let terminal = ideal.inventory.get(&target)?;
    (terminal.edges_in.len() == 1
        && terminal.edges_out.is_empty()
        && staged_package(ideal, terminal))
    .then(|| name.clone())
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
    leaf: &mut Leaf,
) -> bool {
    if old.edges_out.is_empty() && new.edges_out.is_empty() {
        return true;
    }
    let Some(deps) = old.package["dependencies"].as_object() else {
        return false;
    };
    if old.version != new.version
        || old.package["dependencies"] != new.package["dependencies"]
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
        actual.edge_error(before) == Some("MISSING")
            && actual.inventory.get(&target).is_none()
            && ideal.inventory.get(&target).is_some_and(|child| {
                if !staged_package(ideal, child) {
                    return false;
                }
                if child.edges_out.is_empty() {
                    return true;
                }
                leaf.terminal = missing_terminal(prefix, actual, ideal, child);
                deps.len() == 1 && leaf.terminal.is_some()
            })
    })
}

// A version conflict can put a single dependency below a retained
// sibling. Require the same physical resolution in both graphs and
// a terminal child so moving the directory cannot hide a new subtree.
fn nested_request(actual: &Tree, ideal: &Tree, old: &Node, new: &Node) -> Option<Nested> {
    let deps = old.package["dependencies"].as_object()?;
    if deps.len() != 1
        || old.edges_out.len() != 1
        || new.edges_out.len() != 1
        || old.version != new.version
        || old.package["dependencies"] != new.package["dependencies"]
    {
        return None;
    }
    let (key, spec) = deps.iter().next()?;
    if key.contains('/') {
        return None;
    }
    super::super::link::check(key).ok()?;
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
    Some(Nested {
        installed: BTreeMap::from([(key.clone(), installed.version.clone()?)]),
        ..Nested::default()
    })
}

// The preserved physical child can be older than the staged copy.
// Its satisfying version is retained, so it must not appear as changed.
pub(super) fn contains(leaves: &Leaves, path: &str) -> bool {
    let Some((owner, name)) = path.split_once("/node_modules/") else {
        return leaves
            .get(path)
            .is_some_and(|leaf| leaf.repair_bin.is_none());
    };
    leaves
        .get(owner)
        .and_then(|leaf| leaf.nested.as_ref())
        .is_some_and(|children| children.installed.contains_key(name))
}

// Each conflicting request sees a different version at its parent's
// level. Only attach new terminal nodes, never redirect a valid edge.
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
            || key.contains('/')
            || !seen.insert(key.to_ascii_lowercase())
        {
            return None;
        }
        super::super::link::check(key).ok()?;
        let location = format!("{}/node_modules/{key}", old.location);
        if actual.edge_valid(before) && before.to.as_deref() == Some(shared.as_str()) {
            if after.to != before.to || !ideal.edge_valid(after) {
                return None;
            }
            continue;
        }
        let child = ideal.inventory.get(&location)?;
        if key == old.package_name()
            || after.to.as_deref() != Some(location.as_str())
            || child.edges_in.len() != 1
            || !child.edges_out.is_empty()
            || !staged_package(ideal, child)
        {
            return None;
        }
        if let Some(installed) = actual.inventory.get(&location) {
            if before.to != after.to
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
        }
        children.staged.insert(key.clone(), child.version.clone()?);
    }
    Some(children)
}

pub(super) fn plan_conflict(
    parent: &Path,
    top: &str,
    actual: &Tree,
    ideal: &Tree,
    repairs: &BTreeSet<(String, String)>,
) -> Option<Leaves> {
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
    let mut leaves = Leaves::new();
    let mut seen = BTreeSet::new();
    let mut count = 0;
    for entry in fs::read_dir(&modules).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        if !seen.insert(name.to_ascii_lowercase()) {
            return None;
        }
        super::super::link::check(&name).ok()?;
        let path = format!("{prefix}{name}");
        let old = actual.inventory.get(&path)?;
        let next = ideal.inventory.get(&path)?;
        if old.target.is_some()
            || !old.errors.is_empty()
            || !registry_request(actual, old, top, &name)
            || !registry_request(ideal, next, top, &name)
            || old.version != next.version
            || old.package["dependencies"] != next.package["dependencies"]
            || !staged_package(ideal, next)
        {
            return None;
        }
        let children = missing_conflicts(&prefix, actual, ideal, old, next, repairs)?;
        count += children.missing().count();
        let leaf = Leaf {
            version: old.version.clone()?,
            dependencies: old.package["dependencies"].clone(),
            hoisted: true,
            terminal: None,
            repair_bin: None,
            nested: (!children.staged.is_empty()).then_some(children),
        };
        if !leaf.matches(&entry.path(), &name).ok()? {
            return None;
        }
        leaves.insert(name, leaf);
    }
    (leaves.len() == root.edges_out.len() && count == repairs.len()).then_some(leaves)
}

/// Retain only validated ordinary directories and their checked children.
pub(super) fn plan(parent: &Path, prefix: &str, actual: &Tree, ideal: &Tree) -> Option<Leaves> {
    let modules = parent.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let mut leaves = Leaves::new();
    let hoisted = actual
        .inventory
        .iter()
        .any(|(loc, node)| loc.starts_with(prefix) && !node.edges_out.is_empty());
    for entry in fs::read_dir(&modules).ok()? {
        let entry = entry.ok()?;
        let key = entry.file_name().into_string().ok()?;
        super::super::link::check(&key).ok()?;
        let location = format!("{prefix}{key}");
        let old = actual.inventory.get(&location)?;
        let new = ideal.inventory.get(&location)?;
        let version = old.version.as_ref()?;
        let mut leaf = Leaf {
            version: version.clone(),
            dependencies: old.package["dependencies"].clone(),
            hoisted,
            repair_bin: None,
            terminal: None,
            nested: nested_request(actual, ideal, old, new),
        };
        if old.target.is_some()
            || !old.errors.is_empty()
            || (hoisted && (!registry_requests(actual, old) || !registry_requests(ideal, new)))
            || (leaf.nested.is_none()
                && !stable_requests(prefix, actual, ideal, old, new, &mut leaf))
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
    if leaves.values().any(|leaf| leaf.terminal.is_some())
        && ideal
            .inventory
            .iter()
            .filter(|(path, _)| path.starts_with(prefix) && actual.inventory.get(path).is_none())
            .count()
            != 2
    {
        return None;
    }
    check_missing(&modules, &leaves)?;
    Some(leaves)
}

pub(super) fn terminal(leaves: &Leaves) -> Option<&str> {
    leaves.values().find_map(|leaf| leaf.terminal.as_deref())
}

fn check_missing(modules: &Path, leaves: &Leaves) -> Option<()> {
    let mut missing = BTreeMap::new();
    for leaf in leaves.values().filter(|leaf| leaf.nested.is_none()) {
        let Some(deps) = leaf.dependencies.as_object() else {
            continue;
        };
        for name in deps
            .keys()
            .chain(&leaf.terminal)
            .filter(|key| !leaves.contains_key(*key))
        {
            // Publication rechecks directory membership before moving
            // anything. A late arrival will invalidate the entire plan.
            if name.contains('/')
                || super::super::link::check(name).is_err()
                // Two unresolved spellings may refer to one destination
                // on a case-insensitive filesystem. Never merge them.
                || missing.insert(name.to_ascii_lowercase(), name).is_some_and(|other| other != name)
                || !modules
                    .join(name)
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return None;
            }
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

fn publish_with(
    base: &Path,
    target: &Path,
    source: &Path,
    leaves: &Leaves,
    mut move_leaf: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let installed = target.join("node_modules");
    let staged = source.join("node_modules");
    for dir in [target, source, &installed, &staged] {
        if !dir.symlink_metadata().map_err(io_error)?.is_dir() {
            return Err("EINVALIDLOCATION: unexpected global subtree".into());
        }
    }
    let mut remaining = leaves.len();
    for entry in fs::read_dir(&installed).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let key = entry
            .file_name()
            .into_string()
            .map_err(|_| "EINVALIDLOCATION")?;
        if key == ".bin"
            && leaves.values().any(|leaf| leaf.repair_bin.is_some())
            && empty_bin(&entry.path())
        {
            continue;
        }
        let leaf = leaves.get(&key).ok_or("EEXIST: global subtree changed")?;
        if !leaf.matches(&entry.path(), &key)? {
            return Err("EEXIST: global subtree changed".into());
        }
        remaining = remaining
            .checked_sub(1)
            .ok_or("EEXIST: global subtree changed")?;
    }
    if remaining != 0 {
        return Err("ENOENT: global subtree changed".into());
    }
    let retained = || {
        leaves
            .iter()
            .filter(|(_, leaf)| leaf.repair_bin.is_none())
            .map(|(key, _)| key)
    };
    let backup = tempfile::tempdir_in(base).map_err(io_error)?;
    let detached = backup.path().join("children");
    for key in retained() {
        let leaf = &leaves[key];
        if let Some(children) = &leaf.nested
            && children.needs_transfer()
        {
            if !leaf.matches_nested(&staged.join(key), key, &children.staged)? {
                return Err("EMANIFESTMISMATCH: unexpected nested dependency".into());
            }
            fs::create_dir_all(&detached).map_err(io_error)?;
            fs::rename(staged.join(key).join("node_modules"), detached.join(key))
                .map_err(io_error)?;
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
        for key in retained() {
            let previous = old.join("node_modules").join(key);
            let current = installed.join(key);
            move_leaf(&previous, &current)?;
            moved.push((previous, current));
            if let Some(nested) = &leaves[key].nested
                && nested.needs_transfer()
            {
                let children = installed.join(key).join("node_modules");
                let branch = detached.join(key);
                if nested.installed.is_empty() {
                    move_leaf(&branch, &children)?;
                    moved.push((branch, children));
                } else {
                    // Retain the existing directory, including local edits.
                    // Journal each addition for rollback in reverse order.
                    if !children.symlink_metadata()?.is_dir() {
                        return Err(std::io::Error::other("global subtree changed"));
                    }
                    for name in nested.missing() {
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
    fn missing_hoisted_names_must_be_distinct_on_case_insensitive_volumes() {
        let modules = tempfile::tempdir().unwrap();
        let parent = |dependencies| Leaf {
            version: "1.0.0".into(),
            dependencies,
            hoisted: true,
            repair_bin: None,
            terminal: None,
            nested: None,
        };
        let mut leaves = Leaves::from([
            ("one".into(), parent(json!({"util":"1","wrappy":"1"}))),
            ("two".into(), parent(json!({"util":"^1.0.0"}))),
        ]);
        assert!(check_missing(modules.path(), &leaves).is_some());
        leaves.insert("two".into(), parent(json!({"Util":"1"})));
        assert!(check_missing(modules.path(), &leaves).is_none());
        leaves.remove("two");
        fs::create_dir(modules.path().join("wrappy")).unwrap();
        assert!(check_missing(modules.path(), &leaves).is_none());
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
            repair_bin: None,
            terminal: None,
            nested: Some(Nested {
                installed: BTreeMap::from([("util".into(), "1.0.0".into())]),
                ..Nested::default()
            }),
        };
        let mut util = json!({"name":"util","version":"1.0.0"});
        fs::write(child.join("package.json"), util.to_string()).unwrap();
        assert!(leaf.matches(&installed, "keep").unwrap());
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
                    repair_bin: None,
                    terminal: None,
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
        for fail_at in [3, 4] {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path();
            let target = base.join("installed");
            let source = base.join("staged");
            let deps = json!({"old":"1","a":"1","b":"1"});
            let mut leaves = Leaves::new();
            for key in ["keep", "z"] {
                let dependencies = if key == "keep" {
                    deps.clone()
                } else {
                    Value::Null
                };
                let nested = (key == "keep").then(|| Nested {
                    installed: BTreeMap::from([("old".into(), "1.0.0".into())]),
                    staged: BTreeMap::from([
                        ("old".into(), "1.1.0".into()),
                        ("a".into(), "1.0.0".into()),
                        ("b".into(), "1.0.0".into()),
                    ]),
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
                        repair_bin: None,
                        terminal: None,
                    },
                );
            }
            let existing = target.join("node_modules/keep/node_modules");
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
                leaves["keep"]
                    .matches(&target.join("node_modules/keep"), "keep")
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

    fn failed_transfer(owners: usize, fail_at: usize) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let mut leaves = Leaves::new();
        for (index, key) in ["a", "b", "c"].into_iter().enumerate() {
            let with_child = index < owners;
            let mut pkg = json!({"name":key,"version":"1.0.0"});
            if with_child {
                pkg["dependencies"] = json!({"c":"2"});
                let staged_child = source.join("node_modules").join(key).join("node_modules/c");
                fs::create_dir_all(&staged_child).unwrap();
                fs::write(
                    staged_child.join("package.json"),
                    json!({"name":"c","version":"2.0.0"}).to_string(),
                )
                .unwrap();
            }
            leaves.insert(
                key.to_owned(),
                Leaf {
                    version: "1.0.0".to_owned(),
                    dependencies: pkg["dependencies"].clone(),
                    repair_bin: None,
                    terminal: None,
                    nested: with_child.then(|| Nested {
                        staged: BTreeMap::from([("c".into(), "2.0.0".into())]),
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
            assert!(
                !target
                    .join("node_modules")
                    .join(key)
                    .join("node_modules")
                    .exists()
            );
            assert_eq!(
                fs::read_to_string(target.join("node_modules").join(key).join("edit")).unwrap(),
                *key
            );
        }
        assert_eq!(fs::read_dir(base).unwrap().count(), 2);
    }
}

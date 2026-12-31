//! Filtered package actions from npm/cli workspaces/arborist/lib/diff.js.
use crate::{Error, Flags, Node, Tree};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

/// A flat view of the package actions in a filtered Arborist diff.
/// Locations are project-relative and sorted within each action.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FilteredDiff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub unchanged: Vec<String>,
}

// npm's diffNode reads the flags already assigned to each Node.
// loadVirtual keeps the lock's flags unless #checkRootEdges rejected
// them. Fresh install graphs derive their own flags from reachability.
fn diff_flags(tree: &Tree) -> Result<indexmap::IndexMap<&str, Flags>, Error> {
    if tree.inventory.virtual_inspection
        || tree.inventory.scanned_packages && tree.supplied_virtual_root
    {
        tree.virtual_flags()
    } else {
        Ok(tree.calc_dep_flags(Flags::default()))
    }
}

// Membership is by node identity. A detached node with the same path and
// metadata must not be accepted as a filter from either tree.
fn selected<'a>(
    actual: &'a Tree,
    ideal: &'a Tree,
    filters: &[&'a Node],
    boundary: impl Fn(&Node) -> bool,
) -> Result<HashSet<&'a str>, Error> {
    let mut locations = HashSet::new();
    let mut pending = Vec::new();
    for &node in filters {
        let owner = [ideal, actual]
            .into_iter()
            .find(|tree| {
                tree.inventory
                    .get(&node.location)
                    .is_some_and(|n| std::ptr::eq(n, node))
            })
            .ok_or_else(|| {
                Error::new(
                    "EINVALIDFILTER",
                    "invalid filterNode: outside idealTree/actualTree",
                )
            })?;
        // The project's outgoing edges belong to its physical target
        // when the root is itself a link. Only a declared dependency
        // selects a link when the filter names its target.
        if let Some(root) = owner.root() {
            let project = owner.link("").map_or(root, |link| link.target());
            for edge in project.edges_out.values() {
                let to = edge.to.as_deref().and_then(|loc| owner.inventory.get(loc));
                let Some(child) = to else {
                    continue;
                };
                let direct = child.location == node.location;
                if direct || child.target.as_ref() == Some(&node.location) {
                    locations.insert(child.location.as_str());
                    if let Some(target) = child.target.as_deref() {
                        locations.insert(target);
                    }
                    break;
                }
            }
        }
        pending.push(node);
    }

    // Expand each target once on both sides. A removed edge is only visible
    // in the actual tree, and a newly added edge only in the ideal tree.
    let mut visited = HashSet::new();
    while let Some(node) = pending.pop() {
        locations.insert(node.location.as_str());
        let location = node.target.as_deref().unwrap_or(&node.location);
        locations.insert(location);
        if boundary(node) || !visited.insert(location) {
            continue;
        }
        for tree in [ideal, actual] {
            if let Some(member) = tree.inventory.get(location) {
                for edge in member.edges_out.values() {
                    let to = edge.to.as_deref();
                    if let Some(child) = to.and_then(|loc| tree.inventory.get(loc)) {
                        pending.push(child);
                    }
                }
            }
        }
    }

    // Include direct extraneous children without following their dependencies.
    // An inspected virtual graph keeps the lock's extraneous bit unless
    // #checkRootEdges invalidated it. Keep physical prune selection separate.
    let recorded = (actual.inventory.virtual_inspection && !actual.inventory.scanned_packages)
        .then(|| actual.virtual_flags())
        .transpose()?;
    let mut flags = None;
    for (loc, node) in actual.inventory.iter() {
        let candidate = node.in_node_modules().is_some_and(|p| visited.contains(p));
        if !candidate || locations.contains(loc) {
            continue;
        }
        if let Some(all) = &recorded {
            if !all[loc].extraneous {
                continue;
            }
        } else if node.package["extraneous"] != true {
            let all = flags.get_or_insert_with(|| actual.calc_dep_flags(Flags::default()));
            if !all[loc].extraneous {
                continue;
            }
        }
        locations.insert(loc);
    }
    Ok(locations)
}

// Diff.allChildren visits package children of the owner and of each
// immediate fsChild. It does not recurse through another filesystem top.
// Decide visibility per tree: adding a workspace can change the physical
// parent of an existing workspace without changing its dependency paths.
pub(super) fn visible_child(tree: &Tree, node: &Node, blocked: impl Fn(&Node) -> bool) -> bool {
    let mut current = node;
    while let Some(parent) = current.in_node_modules() {
        if parent.is_empty() {
            return true;
        }
        let Some(owner) = tree.inventory.get(parent) else {
            return false;
        };
        if owner.in_node_modules().is_some() {
            // diffNode discards an inert ideal parent before descending.
            // Its actual children still participate as removals.
            if blocked(owner) {
                return false;
            }
            current = owner;
            continue;
        }
        if tree.is_project_root(owner) {
            return true;
        }
        let Some(container) = tree.fs_parent_of(parent) else {
            return false;
        };
        if tree.is_project_root(container) {
            return true;
        }
        // allChildren flattens one physical directory. Its package
        // container still has to survive the filter and ideal omissions.
        if blocked(container) {
            return false;
        }
        current = container;
    }
    false
}

pub(super) fn changed(
    actual: &Tree,
    ideal: &Tree,
    a: &Node,
    b: &Node,
    dir: &Path,
) -> Result<bool, Error> {
    // The project root is a traversal container, never an install action.
    if a.location.is_empty() && b.location.is_empty() {
        return Ok(false);
    }
    let old = actual.link(&a.location).map_or(a, |link| link.target());
    let new = ideal.link(&b.location).map_or(b, |link| link.target());
    let previous = actual.diff_metadata(a);
    let desired = ideal.diff_metadata(b);
    let old_patch = previous["patched"].get("integrity");
    let new_patch = desired["patched"].get("integrity");
    if !crate::node::same_node_value(old.package.get("version"), new.package.get("version"))
        || a.target != b.target
        || !crate::node::same_node_value(old_patch, new_patch)
        || desired["patchRemoved"] == true
        || (b.target.is_none() && !super::same_diff_source(a, b, dir))
    {
        return Ok(true);
    }
    let bins = ideal
        .bin_paths(b, dir, ideal.inventory.global_root.is_some())
        .map_err(|e| Error::new("EIO", e.to_string()))?;
    Ok(bins.iter().any(|path| !path.exists()))
}

// Skip the graph walk in ordinary trees without a possible non-root
// bundler. A workspace is a top node but is not the project root.
fn has_bundle_ancestor(tree: &Tree, node: &Node) -> bool {
    node.location.match_indices("/node_modules/").any(|(i, _)| {
        tree.inventory
            .get(&node.location[..i])
            .is_some_and(|parent| {
                parent.package.get("bundleDependencies").is_some()
                    || parent.package.get("bundledDependencies").is_some()
            })
    })
}

impl Tree {
    pub(crate) fn in_dependency_bundle(&self, node: &Node) -> bool {
        has_bundle_ancestor(self, node)
            && self
                .bundler(&node.location)
                .is_some_and(|owner| !owner.location.is_empty())
    }
}

// npm transfers direct and transitive bundled children to an unchanged
// ideal parent before walking it. Keep both input trees immutable here.
pub(super) fn transferred_parent<'a>(
    actual: &'a Tree,
    ideal: &'a Tree,
    node: &Node,
    dir: &Path,
    blocked: &impl Fn(&Node) -> bool,
) -> Result<Option<(&'a Node, &'a Node)>, Error> {
    if !has_bundle_ancestor(ideal, node) {
        return Ok(None);
    }
    let Some(owner) = actual.bundler(&node.location) else {
        return Ok(None);
    };
    // diffNode visits package children, never a project root or an
    // fsChild container. A parent can itself be bundled by the project:
    // the outermost bundler and the node doing the swap then differ.
    for (i, _) in node.location.match_indices("/node_modules/") {
        if i < owner.location.len() {
            continue;
        }
        let location = &node.location[..i];
        let Some(next) = ideal.inventory.get(location) else {
            continue;
        };
        if next.in_node_modules().is_none() || !declares_bundle(next) || blocked(next) {
            continue;
        }
        let Some(parent) = actual.inventory.get(location) else {
            continue;
        };
        if visible_child(ideal, next, blocked) && !changed(actual, ideal, parent, next, dir)? {
            return Ok(Some((parent, next)));
        }
    }
    Ok(None)
}

fn declares_bundle(next: &Node) -> bool {
    let declarations = next
        .package
        .get("bundleDependencies")
        .unwrap_or(&next.package["bundledDependencies"]);
    // npm checks the length after PackageJson.syncNormalize. A true
    // declaration expands to dependency names, which may be empty.
    match declarations {
        serde_json::Value::Bool(true) => match &next.package["dependencies"] {
            serde_json::Value::Object(map) => !map.is_empty(),
            serde_json::Value::Array(items) => !items.is_empty(),
            _ => false,
        },
        serde_json::Value::Array(items) => !items.is_empty(),
        serde_json::Value::Object(map) => !map.is_empty(),
        _ => false,
    }
}

// A changed declaration or bundler needs a projected graph. npm moves
// direct bundled children with their entire subtrees, then resolves
// them alongside the ideal siblings. Do not keep edges from an actual
// sibling that was removed, or lose requests from an added sibling.
fn projected_members(actual: &Tree, ideal: &Tree, parent: &Node) -> HashSet<String> {
    let prefix = format!("{}/node_modules/", parent.location);
    let moved: HashSet<_> = actual
        .inventory
        .iter()
        .filter(|(_, node)| node.in_node_modules() == Some(parent.location.as_str()))
        .filter(|(loc, _)| actual.bundler(loc).is_some())
        .map(|(_, node)| node.name.as_str())
        .collect();
    let mut inventory = crate::Inventory::default();
    inventory.add(parent.clone());
    for (tree, transferred) in [(actual, true), (ideal, false)] {
        for (loc, node) in tree.inventory.iter() {
            let Some(slot) = loc.strip_prefix(&prefix) else {
                continue;
            };
            let name = slot.split_once("/node_modules/").map_or(slot, |(n, _)| n);
            if moved.contains(name) == transferred {
                inventory.add(node.clone());
            }
        }
    }
    let mut projected = Tree::from_inventory(inventory, ideal.legacy_peer_deps);
    projected.resolve_edges();
    projected
        .bundle_members(false)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

pub(super) fn bundled_after_transfer<'a>(
    actual: &Tree,
    ideal: &Tree,
    owner: &Node,
    parent: &'a Node,
    loc: &str,
    projections: &mut HashMap<&'a str, Option<HashSet<String>>>,
) -> bool {
    let key = parent.location.as_str();
    let members = projections.entry(key).or_insert_with(|| {
        // getAction distinguishes inBundle from inDepBundle. A child
        // transferred under a project bundle is still an installation.
        if let Some(outer) = ideal.bundler(key) {
            return outer.location.is_empty().then(HashSet::new);
        }
        let same = ["bundleDependencies", "bundledDependencies"]
            .iter()
            .all(|&key| owner.package[key] == parent.package[key])
            && owner.package["dependencies"] == parent.package["dependencies"];
        (!same || actual.bundler(key).is_some()).then(|| projected_members(actual, ideal, parent))
    });
    members.as_ref().is_none_or(|set| set.contains(loc))
}

impl FilteredDiff {
    /// Prune inspects a single installed graph. It has no new ideal edges.
    pub(crate) fn installed_scope<'a>(
        tree: &'a Tree,
        filters: &[&'a Node],
        boundary: impl Fn(&Node) -> bool,
    ) -> Result<HashSet<&'a str>, Error> {
        selected(tree, tree, filters, boundary)
    }

    /// Evaluate npm's CHANGE predicate for a package present in both trees.
    /// Callers traversing an existing selection handle additions and removals
    /// separately, without allocating a second, unfiltered diff.
    pub fn changes_at(
        actual: &Tree,
        ideal: &Tree,
        location: &str,
        dir: &Path,
    ) -> Result<bool, Error> {
        match (
            actual.inventory.get(location),
            ideal.inventory.get(location),
        ) {
            (Some(a), Some(b)) => changed(actual, ideal, a, b, dir),
            _ => Ok(false),
        }
    }

    /// Compare installed package locations reachable from filters belonging
    /// to either graph. An empty filter selects all packages. The project
    /// path supplies the base for npm's executable presence check.
    pub fn calculate(
        actual: &Tree,
        ideal: &Tree,
        filters: &[&Node],
        dir: &Path,
    ) -> Result<Self, Error> {
        Self::calculate_with_omit(actual, ideal, filters, dir, Flags::default())
    }

    /// Apply npm's omit policy to the ideal side of the comparison.
    /// Omitted nodes already present on disk become removals. The input
    /// graphs remain reusable for a later comparison with different flags.
    pub fn calculate_with_omit(
        actual: &Tree,
        ideal: &Tree,
        filters: &[&Node],
        dir: &Path,
        omit: Flags,
    ) -> Result<Self, Error> {
        let flags = (omit.dev || omit.peer || omit.optional)
            .then(|| diff_flags(ideal))
            .transpose()?;
        let omitted = |node: &Node| {
            flags.as_ref().is_some_and(|all| {
                ideal.should_omit_at(&node.location, all[node.location.as_str()], omit)
            })
        };
        let scope = if filters.is_empty() {
            None
        } else {
            Some(selected(actual, ideal, filters, |_| false)?)
        };
        let excluded = |node: &Node| {
            scope
                .as_ref()
                .is_some_and(|set| !set.contains(node.location.as_str()))
        };
        let blocked = |node: &Node| excluded(node) || node.inert() || omitted(node);
        let paths: BTreeSet<_> = actual
            .inventory
            .iter()
            .chain(ideal.inventory.iter())
            .filter(|(_, node)| node.in_node_modules().is_some() && !excluded(node))
            .map(|(loc, _)| loc)
            .collect();
        let mut result = Self::default();
        let mut projections = HashMap::new();
        let mut replaced = HashSet::new();
        let mut omitted_transfers = HashSet::new();
        let mut actual_flags = None;
        for loc in paths {
            if !omitted_transfers.is_empty()
                && loc
                    .match_indices("/node_modules/")
                    .any(|(i, _)| omitted_transfers.contains(&loc[..i]))
            {
                continue;
            }
            let old = actual
                .inventory
                .get(loc)
                .filter(|n| visible_child(actual, n, excluded));
            // Parent paths precede their descendants in the ordered set.
            // Replacing an ideal child with the actual bundled child also
            // detaches every ideal-only descendant of that slot.
            if old.is_none()
                && !replaced.is_empty()
                && loc
                    .match_indices("/node_modules/")
                    .any(|(i, _)| replaced.contains(&loc[..i]))
            {
                continue;
            }
            let desired = ideal
                .inventory
                .get(loc)
                .filter(|n| visible_child(ideal, n, blocked));
            let new = desired.filter(|node| !node.inert() && !omitted(node));
            let transfer = match old {
                Some(node) => transferred_parent(actual, ideal, node, dir, &blocked)?,
                None => None,
            };
            let bucket = match (old, new, transfer) {
                (None, None, _) => continue,
                (Some(node), _, Some((owner, parent))) => {
                    // diffNode transfers the actual child before applying
                    // shouldOmit. An omitted transferred node no longer has
                    // an actual counterpart to remove, nor children to visit.
                    if flags.is_some() && actual_flags.is_none() {
                        actual_flags = Some(diff_flags(actual)?);
                    }
                    let skip = actual_flags
                        .as_ref()
                        .is_some_and(|all| actual.should_omit_at(loc, all[loc], omit));
                    if node.inert() || skip {
                        omitted_transfers.insert(loc);
                        continue;
                    }
                    if desired.is_some() && node.in_node_modules() == Some(owner.location.as_str())
                    {
                        replaced.insert(loc);
                    }
                    if bundled_after_transfer(actual, ideal, owner, parent, loc, &mut projections) {
                        &mut result.unchanged
                    } else {
                        &mut result.added
                    }
                }
                (Some(_), None, _) => &mut result.removed,
                (None, Some(node), _) if ideal.in_dependency_bundle(node) => &mut result.unchanged,
                (None, Some(_), _) => &mut result.added,
                (Some(a), Some(b), _) if changed(actual, ideal, a, b, dir)? => &mut result.changed,
                (Some(_), Some(_), _) => &mut result.unchanged,
            };
            bucket.push(loc.to_owned());
        }
        Ok(result)
    }
}

/// A branch of npm's Diff. Indices refer to the arena returned by
/// FilteredDiff::branches. The project root is always at index zero.
#[derive(Debug)]
pub struct DiffBranch<'a> {
    pub location: &'a str,
    pub action: Option<DiffAction>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub leaves: Vec<usize>,
    pub unchanged: Vec<&'a str>,
    pub removed: Vec<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffAction {
    Add,
    Change,
    Remove,
}

impl FilteredDiff {
    /// Promote changes past unchanged parents. File-system containers
    /// need no action of their own. A removal belongs to its parent, not
    /// to the removed branch's own list. No recursive walk is required.
    pub fn branches(&self) -> Vec<DiffBranch<'_>> {
        self.ordered_branches(None)
    }

    /// npm visits the actual children before new ideal children, including
    /// filesystem containers after the direct children at each level.
    pub fn branches_in_install_order(&self, actual: &Tree, ideal: &Tree) -> Vec<DiffBranch<'_>> {
        let mut children: HashMap<&str, indexmap::IndexSet<&str>> = HashMap::new();
        for tree in [actual, ideal] {
            let project = tree
                .link("")
                .map_or("", |root| root.target().location.as_str());
            let mut indirect: HashMap<&str, Vec<&str>> = HashMap::new();
            for (loc, node) in tree.inventory.iter() {
                let Some(parent) = node.in_node_modules() else {
                    continue;
                };
                if parent == project {
                    children.entry("").or_default().insert(loc);
                } else if tree
                    .inventory
                    .get(parent)
                    .is_some_and(|n| n.in_node_modules().is_some())
                {
                    children.entry(parent).or_default().insert(loc);
                } else {
                    indirect.entry(parent).or_default().push(loc);
                }
            }
            // allChildren appends each fsChild's packages as a group,
            // even when the lock lists those packages in another order.
            if !indirect.is_empty() {
                for (loc, _) in tree.inventory.iter() {
                    let Some(packages) = indirect.remove(loc) else {
                        continue;
                    };
                    if let Some(parent) = tree.fs_parent_of(loc) {
                        let owner = if tree.is_project_root(parent) {
                            ""
                        } else {
                            parent.location.as_str()
                        };
                        children.entry(owner).or_default().extend(packages);
                    }
                }
            }
        }
        let mut order = HashMap::new();
        let mut stack = vec![""];
        while let Some(path) = stack.pop() {
            order.insert(path, order.len());
            if let Some(kids) = children.remove(path) {
                stack.extend(kids.into_iter().rev());
            }
        }
        self.ordered_branches(Some(&order))
    }

    fn ordered_branches(&self, order: Option<&HashMap<&str, usize>>) -> Vec<DiffBranch<'_>> {
        let mut index = std::collections::BTreeMap::new();
        for (action, locations) in [
            (DiffAction::Add, &self.added),
            (DiffAction::Change, &self.changed),
            (DiffAction::Remove, &self.removed),
        ] {
            for path in locations {
                index.insert(path.as_str(), Some(action));
            }
        }
        for path in &self.unchanged {
            index.entry(path.as_str()).or_insert(None);
        }
        let mut nodes = vec![DiffBranch {
            location: "",
            action: None,
            parent: None,
            children: Vec::new(),
            leaves: Vec::new(),
            removed: Vec::new(),
            unchanged: Vec::new(),
        }];
        let mut changed = std::collections::HashMap::new();
        for (location, action) in index {
            let mut parent = 0;
            let mut path = location;
            while let Some((ancestor, _)) = path.rsplit_once('/') {
                if let Some(&id) = changed.get(ancestor) {
                    parent = id;
                    break;
                }
                path = ancestor;
            }
            let Some(action) = action else {
                nodes[parent].unchanged.push(location);
                continue;
            };
            if action == DiffAction::Remove {
                nodes[parent].removed.push(location);
            }
            let id = nodes.len();
            changed.insert(location, id);
            nodes[parent].children.push(id);
            nodes.push(DiffBranch {
                location,
                action: Some(action),
                parent: Some(parent),
                children: Vec::new(),
                leaves: Vec::new(),
                removed: Vec::new(),
                unchanged: Vec::new(),
            });
        }
        if let Some(order) = order {
            let locations = nodes.iter().map(|n| n.location).collect::<Vec<_>>();
            let rank = |path: &str| order.get(path).copied().unwrap_or(usize::MAX);
            for node in &mut nodes {
                node.children.sort_by_key(|&id| rank(locations[id]));
                node.unchanged.sort_by_key(|loc| rank(loc));
                node.removed.sort_by_key(|loc| rank(loc));
            }
        }
        // All descendants follow their parent in lexical path order.
        for id in (0..nodes.len()).rev() {
            let (head, tail) = nodes.split_at_mut(id + 1);
            let node = &mut head[id];
            if node.children.is_empty() {
                node.leaves.push(id);
            }
            for child in &node.children {
                let child = &tail[*child - id - 1];
                node.leaves.extend_from_slice(&child.leaves);
                node.unchanged.extend_from_slice(&child.unchanged);
                node.removed.extend_from_slice(&child.removed);
            }
        }
        nodes
    }
}

// npm/cli 7acc3775 test/diff.js "check versions (even if all other
// metadata is missing)" with lib/diff.js diffNode's inert parent case.
#[cfg(test)]
mod inert_tests {
    use super::{FilteredDiff, Path};
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    // npm/cli 7acc3775 lib/diff.js allChildren and diffNode. A selected
    // fsChild does not reopen a filtered or inert package container.
    #[test]
    fn physical_child_dependencies_follow_their_package_container() {
        let host = "node_modules/host";
        let physical = "node_modules/host/physical";
        let leaf = "node_modules/host/physical/node_modules/leaf";
        let alias = "node_modules/alias";
        let make = |populated: bool| {
            let mut packages = json!({"":{"name":"project"}});
            if populated {
                packages[""]["dependencies"] = json!({"alias":format!("file:{physical}")});
                packages[host] = json!({"version":"1.0.0"});
                packages[physical] = json!({
                    "name":"physical","version":"1.0.0","dependencies":{"leaf":"1"}
                });
                packages[leaf] = json!({"version":"1.0.0"});
                packages[alias] = json!({"link":true,"resolved":physical});
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap()
        };
        let dir = Path::new(".");
        let empty = make(false);
        let actual = make(true);
        let mut ideal = make(true);
        let filters = [ideal.inventory.get(alias).unwrap()];
        let selected = FilteredDiff::calculate(&actual, &ideal, &filters, dir).unwrap();
        assert_eq!(selected.unchanged, [alias]);
        let added = FilteredDiff::calculate(&empty, &ideal, &filters, dir).unwrap();
        assert_eq!(added.added, [alias]);

        ideal.inventory.nodes[physical].failed_optional = true;
        let pass = FilteredDiff::calculate(&actual, &ideal, &[], dir).unwrap();
        assert_eq!(pass.unchanged, [alias, host, leaf]);
        ideal.inventory.nodes[host].failed_optional = true;
        let remove = FilteredDiff::calculate(&actual, &ideal, &[], dir).unwrap();
        assert_eq!(remove.removed, [host, leaf]);
        let add = FilteredDiff::calculate(&empty, &ideal, &[], dir).unwrap();
        assert_eq!(add.added, [alias]);
    }

    #[test]
    fn only_inert_ideal_nodes_hide_their_branch() {
        let parent = "node_modules/foo";
        let child = "node_modules/foo/node_modules/bar";
        let make = |inert, version: &str| {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{
                    "":{"name":"project","dependencies":{"foo":"*"}},
                    (parent):{"version":version,"dependencies":{"bar":"*"}},
                    (child):{"version":"1.0.0"}
                }
            }))
            .unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            tree.inventory
                .nodes
                .get_mut(parent)
                .unwrap()
                .failed_optional = inert;
            tree
        };
        for old in [false, true] {
            let actual = make(old, "1.0.0");
            for next in [false, true] {
                for version in ["1.0.0", "2.0.0"] {
                    let ideal = make(next, version);
                    let diff = FilteredDiff::calculate(&actual, &ideal, &[], Path::new("."));
                    let diff = diff.unwrap();
                    assert!(diff.added.is_empty());
                    if next {
                        assert_eq!(diff.removed, [parent, child]);
                        assert!(diff.unchanged.is_empty());
                        assert!(diff.changed.is_empty());
                    } else if version == "1.0.0" {
                        assert_eq!(diff.unchanged, [parent, child]);
                        assert!(diff.removed.is_empty());
                        assert!(diff.changed.is_empty());
                    } else {
                        assert_eq!(diff.changed, [parent]);
                        assert_eq!(diff.unchanged, [child]);
                        assert!(diff.removed.is_empty());
                    }
                }
            }
        }
    }
}

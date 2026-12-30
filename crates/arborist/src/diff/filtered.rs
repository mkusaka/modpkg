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
    // Most children of a visited package are already selected by an
    // edge. Compute flags only for an unmarked, unselected candidate.
    let mut flags = None;
    for (loc, node) in actual.inventory.iter() {
        let candidate = node.in_node_modules().is_some_and(|p| visited.contains(p));
        if !candidate || locations.contains(loc) {
            continue;
        }
        if node.package["extraneous"] != true {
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

fn changed(actual: &Tree, ideal: &Tree, a: &Node, b: &Node, dir: &Path) -> Result<bool, Error> {
    changed_with_metadata(actual, ideal, a, b, dir, &a.package)
}

pub(super) fn changed_with_metadata(
    actual: &Tree,
    ideal: &Tree,
    a: &Node,
    b: &Node,
    dir: &Path,
    metadata: &serde_json::Value,
) -> Result<bool, Error> {
    // The project root is a traversal container, never an install action.
    if a.location.is_empty() && b.location.is_empty() {
        return Ok(false);
    }
    let old = actual.link(&a.location).map_or(a, |link| link.target());
    let new = ideal.link(&b.location).map_or(b, |link| link.target());
    if old.version() != new.version()
        || a.target != b.target
        || super::patch_integrity(metadata) != super::patch_integrity(&b.package)
        || b.package["patchRemoved"] == true
        || (b.target.is_none() && !super::same_diff_source(a, b))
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
fn retained_bundle(
    actual: &Tree,
    ideal: &Tree,
    node: &Node,
    dir: &Path,
    blocked: &impl Fn(&Node) -> bool,
) -> Result<bool, Error> {
    if !has_bundle_ancestor(ideal, node) {
        return Ok(false);
    }
    let Some(owner) = actual.bundler(&node.location) else {
        return Ok(false);
    };
    let Some(next) = ideal.inventory.get(&owner.location) else {
        return Ok(false);
    };
    let declarations = next
        .package
        .get("bundleDependencies")
        .unwrap_or(&next.package["bundledDependencies"]);
    // npm checks the length after PackageJson.syncNormalize. A true
    // declaration expands to dependency names, which may be empty.
    let bundled = match declarations {
        serde_json::Value::Bool(true) => next.package["dependencies"]
            .as_object()
            .is_some_and(|deps| !deps.is_empty()),
        serde_json::Value::Array(items) => !items.is_empty(),
        serde_json::Value::Object(map) => !map.is_empty(),
        _ => false,
    };
    Ok(!owner.location.is_empty()
        && !blocked(next)
        && visible_child(ideal, next, blocked)
        && bundled
        && !changed(actual, ideal, owner, next, dir)?)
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
            .then(|| ideal.calc_dep_flags(Flags::default()));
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
        for loc in paths {
            let old = actual
                .inventory
                .get(loc)
                .filter(|n| visible_child(actual, n, excluded));
            let desired = ideal
                .inventory
                .get(loc)
                .filter(|n| visible_child(ideal, n, blocked));
            let new = desired.filter(|node| !node.inert() && !omitted(node));
            let bucket = match (old, new) {
                (None, None) => continue,
                (Some(node), next)
                    if (desired.is_none() || next.is_some())
                        && retained_bundle(actual, ideal, node, dir, &blocked)? =>
                {
                    // diffNode moves the actual child before comparing
                    // slots. It replaces even an existing ideal child.
                    // A moved child no longer bundled by its new parent
                    // becomes an addition if no sibling can require it.
                    let unbundled = node
                        .in_node_modules()
                        .and_then(|parent| ideal.inventory.get(parent))
                        .is_some_and(|parent| {
                            let loc = &parent.location;
                            !parent.bundles(&node.name)
                                && node.edges_in.iter().all(|(from, _)| from == loc)
                                && !ideal.in_dependency_bundle(parent)
                        });
                    if unbundled {
                        &mut result.added
                    } else {
                        &mut result.unchanged
                    }
                }
                (Some(_), None) => &mut result.removed,
                (None, Some(node)) if ideal.in_dependency_bundle(node) => &mut result.unchanged,
                (None, Some(_)) => &mut result.added,
                (Some(a), Some(b)) if changed(actual, ideal, a, b, dir)? => &mut result.changed,
                (Some(_), Some(_)) => &mut result.unchanged,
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

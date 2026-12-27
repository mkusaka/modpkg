//! Filtered package actions from npm/cli workspaces/arborist/lib/diff.js.
use crate::{Error, Flags, Node, Tree};
use std::collections::{BTreeSet, HashSet};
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
        // Only select a root link if a root dependency actually points to it.
        if let Some(root) = owner.root() {
            for edge in root.edges_out.values() {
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
        if !visited.insert(location) {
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
    let flags = actual.calc_dep_flags(Flags::default());
    for (loc, node) in actual.inventory.iter() {
        if node.in_node_modules().is_some_and(|p| visited.contains(p))
            && (node.package["extraneous"] == true || flags[loc].extraneous)
        {
            locations.insert(loc);
        }
    }
    Ok(locations)
}

fn changed(actual: &Tree, ideal: &Tree, a: &Node, b: &Node, dir: &Path) -> Result<bool, Error> {
    let old = actual.link(&a.location).map_or(a, |link| link.target());
    let new = ideal.link(&b.location).map_or(b, |link| link.target());
    if old.version() != new.version()
        || a.target != b.target
        || a.package["patched"]["integrity"] != b.package["patched"]["integrity"]
        || b.package["patchRemoved"] == true
        || (b.target.is_none() && !super::same_source(&a.package, &b.package))
    {
        return Ok(true);
    }
    let bins = ideal
        .bin_paths(b, dir, false)
        .map_err(|e| Error::new("EIO", e.to_string()))?;
    Ok(bins.iter().any(|path| !path.exists()))
}

impl FilteredDiff {
    /// Compare installed package locations reachable from filters belonging
    /// to either graph. An empty filter selects all packages. The project
    /// path supplies the base for npm's executable presence check.
    pub fn calculate(
        actual: &Tree,
        ideal: &Tree,
        filters: &[&Node],
        dir: &Path,
    ) -> Result<Self, Error> {
        let scope = if filters.is_empty() {
            None
        } else {
            Some(selected(actual, ideal, filters)?)
        };
        let paths: BTreeSet<_> = actual
            .inventory
            .iter()
            .chain(ideal.inventory.iter())
            .filter(|(loc, node)| {
                node.in_node_modules().is_some()
                    && scope.as_ref().is_none_or(|set| set.contains(*loc))
            })
            .map(|(loc, _)| loc)
            .collect();
        let mut result = Self::default();
        for loc in paths {
            let old = actual.inventory.get(loc).filter(|n| !n.inert());
            let new = ideal.inventory.get(loc).filter(|n| !n.inert());
            let bucket = match (old, new) {
                (None, None) => continue,
                (Some(_), None) => &mut result.removed,
                (None, Some(node)) if ideal.is_archive_member(node) => &mut result.unchanged,
                (None, Some(_)) => &mut result.added,
                (Some(a), Some(b)) if changed(actual, ideal, a, b, dir)? => &mut result.changed,
                (Some(_), Some(_)) => &mut result.unchanged,
            };
            bucket.push(loc.to_owned());
        }
        Ok(result)
    }
}

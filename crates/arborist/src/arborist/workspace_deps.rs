//! Dependency filters from lib/arborist/index.js, keyed by inventory location.
use crate::{EdgeType, Flags, Tree};
use indexmap::IndexSet;
use std::collections::HashSet;

impl Tree {
    /// Select the workspace targets and their dependencies. An extraneous
    /// child belongs to its parent but does not seed another traversal.
    pub fn workspace_dependency_set(
        &self,
        names: &[&str],
        include_root: bool,
        warn: impl FnMut(&str, &str),
    ) -> IndexSet<&str> {
        let Some(root) = self.root() else {
            return IndexSet::new();
        };
        let mut selected: IndexSet<_> = self
            .workspace_nodes(root, names, warn)
            .into_iter()
            .map(|node| node.location.as_str())
            .collect();
        if include_root {
            selected.extend(
                root.edges_out
                    .values()
                    .filter(|edge| edge.kind != EdgeType::Workspace)
                    .filter_map(|edge| edge.to.as_deref())
                    .filter(|to| self.inventory.get(to).is_some()),
            );
        }
        let mut cursor = 0;
        while let Some(&location) = selected.get_index(cursor) {
            cursor += 1;
            let Some(node) = self.inventory.get(location) else {
                continue;
            };
            for edge in node.edges_out.values() {
                if let Some(dep) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) {
                    selected.insert(dep.location.as_str());
                    let target = dep.target.as_deref();
                    if let Some(path) = target.filter(|p| self.inventory.get(p).is_some()) {
                        selected.insert(path);
                    }
                }
            }
        }
        if selected.is_empty() {
            return selected;
        }
        // A flat install often has no private children outside the
        // selected closure. Only compute flags if there is a candidate.
        let mut flags = None;
        let mut extras = Vec::new();
        for (location, node) in self.inventory.iter() {
            let Some(position) = node
                .in_node_modules()
                .and_then(|p| selected.get_index_of(p))
            else {
                continue;
            };
            if selected.contains(location) {
                continue;
            }
            let all = flags.get_or_insert_with(|| {
                // loadVirtual trusts recorded flags until checkRootEdges
                // detects drift. Actual and ideal graphs use reachability.
                if self.inventory.uses_virtual_metadata() {
                    if let Ok(locked) = self.virtual_flags() {
                        return locked;
                    }
                }
                self.calc_dep_flags(Flags::default())
            });
            if all[location].extraneous {
                extras.push((position, location));
            }
        }
        // workspaceDependencySet appends direct extras after traversal, in
        // the order each parent was first visited. Keep sibling order stable.
        extras.sort_by_key(|&(position, _)| position);
        selected.extend(extras.into_iter().map(|(_, location)| location));
        selected
    }

    /// Collect root module entries owned by explicitly selected workspaces
    /// that disappeared from the new project manifest. An old lock alone does
    /// not prove ownership: the actual link and target must still match it.
    pub fn removed_workspace_packages(
        &self,
        actual: &Tree,
        filters: &[String],
    ) -> IndexSet<String> {
        let mut removed = IndexSet::new();
        let (Some(root), Some(lock)) = (self.root(), &self.original) else {
            return removed;
        };
        let candidates: Vec<_> = filters
            .iter()
            .filter(|name| !root.edges_out.contains_key(name.as_str()))
            .filter_map(|name| {
                let loc = format!("node_modules/{name}");
                let link = actual.inventory.get(&loc)?;
                let target = link.target.as_deref()?;
                let meta = lock.packages.get(&loc)?;
                (self.inventory.get(&loc).is_none()
                    && !target.is_empty()
                    && link.name == name.as_str()
                    && link.package_name() == name.as_str()
                    && link.errors.is_empty()
                    && meta["link"] == true
                    && meta["resolved"] == target)
                    .then_some(link)
            })
            .collect();
        if candidates.is_empty() {
            return removed;
        }
        let Ok(prior) = crate::Arborist::load_from_shrinkwrap(lock.as_ref().clone(), None) else {
            return removed;
        };
        let mut names = Vec::new();
        for link in candidates {
            if prior
                .inventory
                .get(&link.location)
                .is_some_and(|old| prior.is_workspace(old))
            {
                removed.insert(link.location.clone());
                names.push(link.name.as_str());
            }
        }
        if names.is_empty() {
            return removed;
        }
        let closure = prior.workspace_dependency_set(&names, false, |_, _| {});
        for &loc in &closure {
            let (Some(old), Some(node)) = (prior.inventory.get(loc), actual.inventory.get(loc))
            else {
                continue;
            };
            if node.in_node_modules() == Some("")
                && node.target.is_none()
                && node.errors.is_empty()
                && self.inventory.get(loc).is_none()
                && node.package_name() == old.package_name()
                && node.version == old.version
                && !node.edges_in.is_empty()
                && node
                    .edges_in
                    .iter()
                    .all(|(from, _)| closure.contains(from.as_str()))
            {
                removed.insert(loc.to_owned());
            }
        }
        removed
    }

    /// Follow only paths from the root that do not pass through a workspace.
    /// A shared dependency remains selected even when a workspace uses it.
    pub fn exclude_workspaces_dependency_set(&self) -> IndexSet<&str> {
        let Some(root) = self.root() else {
            return IndexSet::new();
        };
        let mut selected = IndexSet::new();
        let mut visited = HashSet::new();
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            // treeverse marks a node visited when popped, not when queued.
            // A second path can therefore visit an already queued sibling
            // before the siblings that follow it in the root manifest.
            if !visited.insert(node.location.as_str()) {
                continue;
            }
            for edge in node.edges_out.values() {
                let Some(dep) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
                    continue;
                };
                pending.push(dep);
                let location = dep.location.as_str();
                if !selected.contains(location)
                    && !self.is_workspace(dep)
                    && self.live_incoming(dep).any(|(from, _)| {
                        from.location.is_empty() || selected.contains(from.location.as_str())
                    })
                {
                    selected.insert(location);
                }
            }
        }
        selected
    }
}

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
                    .filter_map(|edge| edge.to.as_deref()),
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
                    if let Some(target) = &dep.target {
                        selected.insert(target.as_str());
                    }
                }
            }
        }
        let flags = self.calc_dep_flags(Flags::default());
        let mut extras = Vec::new();
        for (location, node) in self.inventory.iter() {
            if flags[location].extraneous
                && node.in_node_modules().is_some_and(|p| selected.contains(p))
            {
                extras.push(location);
            }
        }
        selected.extend(extras);
        selected
    }

    /// Follow only paths from the root that do not pass through a workspace.
    /// A shared dependency remains selected even when a workspace uses it.
    pub fn exclude_workspaces_dependency_set(&self) -> IndexSet<&str> {
        let Some(root) = self.root() else {
            return IndexSet::new();
        };
        let members: HashSet<_> = root
            .edges_out
            .values()
            .filter(|edge| edge.kind == EdgeType::Workspace)
            .filter_map(|edge| edge.to.as_deref())
            .collect();
        let mut selected = IndexSet::new();
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            for edge in node.edges_out.values() {
                if let Some(to) = edge.to.as_deref() {
                    if !members.contains(to) && selected.insert(to) {
                        if let Some(dep) = self.inventory.get(to) {
                            pending.push(dep);
                        }
                    }
                }
            }
        }
        selected
    }
}

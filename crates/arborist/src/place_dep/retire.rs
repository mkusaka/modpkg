//! Remove dependencies owned only by a replaced package (PlaceDep.prune).
use crate::{Node, Tree};
use indexmap::IndexSet;

impl Tree {
    /// The invalid-edge part of PlaceDep.pruneForReplacement. Ignore
    /// the replaced owner's votes but preserve a dependency with any
    /// valid consumer outside the replacement set.
    pub fn invalid_replacement_set(&self, owner: &str) -> IndexSet<String> {
        let Some(node) = self.inventory.get(owner) else {
            return IndexSet::new();
        };
        let seeds = node
            .edges_out
            .values()
            .filter(|edge| edge.to.is_some() && !self.edge_valid(edge))
            .filter_map(|edge| edge.to.clone())
            .collect();
        self.gather_dep_set(seeds, |edge| {
            edge.from != owner && edge.to.as_deref() != Some(owner) && self.edge_valid(edge)
        })
    }

    // Capture ownership while the old edges still carry their source and
    // version constraints. Recheck all consumers after linking the new node.
    pub(super) fn retired_dependencies(&self, next: &Node) -> IndexSet<String> {
        let old = &self.inventory.nodes[&next.location];
        if old.in_node_modules() != Some("")
            || next.target.is_some()
            || !next.errors.is_empty()
            || self.root().is_some_and(|root| {
                root.package.get("workspaces").is_some() || root.package.get("overrides").is_some()
            })
        {
            return IndexSet::new();
        }
        let seeds: IndexSet<_> = old
            .edges_out
            .values()
            .filter(|edge| !next.edges_out.contains_key(&edge.name))
            .filter_map(|edge| edge.to.as_ref())
            .filter(|path| {
                let Some(target) = self.inventory.get(path) else {
                    return false;
                };
                target.in_node_modules() == Some("")
                    && target
                        .edges_in
                        .iter()
                        .all(|(owner, _)| owner == &old.location)
            })
            .cloned()
            .collect();
        if seeds.is_empty() || !self.registry_branch_node(old) {
            return IndexSet::new();
        }
        let retired = self.gather_dep_set(seeds, |edge| {
            edge.from != old.location
                && edge.to.as_deref().is_some_and(|path| {
                    path != old.location
                        && path.starts_with("node_modules/")
                        && self.edge_valid(edge)
                })
        });
        if retired.iter().any(|path| {
            let node = &self.inventory.nodes[path];
            !self.registry_branch_node(node)
                || node.edges_in.iter().any(|(owner, name)| {
                    owner == &old.location && next.edges_out.contains_key(name)
                })
        }) {
            return IndexSet::new();
        }
        retired
    }

    pub(super) fn remove_retired_dependencies(&mut self, retired: IndexSet<String>) {
        if retired.is_empty() {
            return;
        }
        // A replacement may acquire an edge into an old transitive branch.
        // Also keep the group if deleting it would orphan a physical child.
        for (path, node) in self.inventory.iter() {
            if retired.contains(path) {
                if node
                    .edges_in
                    .iter()
                    .any(|(owner, _)| !retired.contains(owner))
                {
                    return;
                }
            } else if path
                .match_indices('/')
                .any(|(i, _)| retired.contains(&path[..i]))
            {
                return;
            }
        }
        for location in retired {
            self.inventory.delete(&location);
        }
        self.resolve_edges();
    }
}

#[cfg(test)]
mod tests {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    #[test]
    fn invalid_replacement_set_keeps_a_cycle_with_an_outside_consumer() {
        for (spec, shared) in [("1", true), ("2", false)] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{
                    "":{"dependencies":{"tool":"1","keep":"1","third":"1","missing":"1"}},
                    "node_modules/tool":{"version":"2.0.0","dependencies":{"keep":"1"}},
                    "node_modules/third":{"version":"1.0.0","dependencies":{"leaf":spec}},
                    "node_modules/keep":{"version":"1.0.0","dependencies":{"leaf":"1"}},
                    "node_modules/leaf":{"version":"1.0.0","dependencies":{"keep":"1"}}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let mut expected = vec!["node_modules/tool"];
            if !shared {
                expected.extend(["node_modules/keep", "node_modules/leaf"]);
            }
            let retired = tree.invalid_replacement_set("");
            assert_eq!(
                retired.iter().map(String::as_str).collect::<Vec<_>>(),
                expected
            );
            assert!(tree.invalid_replacement_set("node_modules/keep").is_empty());
            assert!(tree
                .invalid_replacement_set("node_modules/missing")
                .is_empty());
        }
    }
}

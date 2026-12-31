//! Replacement checks from npm/cli workspaces/arborist/lib/node.js.
mod relocate;
use crate::{Node, Tree};
use indexmap::IndexSet;

impl Node {
    // Node.packageName is package.name || null. Keep truthy non-string
    // values distinct from missing names and compare objects by identity.
    fn same_replacement_name(&self, other: &Self) -> bool {
        let left = self.manifest_name_value().filter(|v| super::truthy(v));
        let right = other.manifest_name_value().filter(|v| super::truthy(v));
        match (left, right) {
            (Some(a), Some(b)) if a.is_array() || a.is_object() => std::ptr::eq(a, b),
            (Some(a), Some(b)) if a.is_number() => a.as_f64() == b.as_f64(),
            _ => left == right,
        }
    }

    // npm/cli #8688. Peer groups may arrive through different override
    // branches. Only disjoint constraints on a common package conflict.
    pub(crate) fn override_conflict(
        &self,
        incoming: Option<&crate::override_set::Context>,
    ) -> bool {
        !self.edges_out.is_empty()
            && self
                .override_context
                .as_ref()
                .zip(incoming)
                .is_some_and(|(current, other)| current.conflicts_with(other))
    }
}

impl Tree {
    /// A replacement must satisfy all consumers left in the tree. Members of
    /// a peer group being replaced together may ignore one another's peers.
    pub fn can_replace_with(
        &self,
        location: &str,
        replacement: &Node,
        ignore_peers: &[&str],
    ) -> bool {
        let Some(current) = self.inventory.get(location) else {
            return false;
        };
        if current.name != replacement.name
            || !current.same_replacement_name(replacement)
            || !current.edges_out.is_empty()
                && current.override_context != replacement.override_context
        {
            return false;
        }
        let mut private = None;
        for (consumer, edge) in self.live_incoming(current) {
            if edge.peer()
                && !self.is_top_for_peers(current)
                && consumer.in_node_modules() == current.in_node_modules()
                && ignore_peers.contains(&consumer.name.as_str())
            {
                continue;
            }
            if self.satisfied_by(edge, replacement) {
                continue;
            }
            // A global top may be a private dependency of the package
            // being replaced. Only a project root is always outside that
            // closure when it is not the replacement itself.
            if self.is_project_root(consumer) && consumer.location != location {
                return false;
            }
            // Only compute the private dependency closure on a conflict.
            // A dependency shared outside the closure must keep its vote.
            let removed = private.get_or_insert_with(|| {
                self.gather_dep_set(IndexSet::from([location.to_owned()]), |edge| {
                    edge.to.as_deref() != Some(location) && self.edge_valid(edge)
                })
            });
            if !removed.contains(&consumer.location) {
                return false;
            }
        }
        true
    }
}

// npm/cli 7acc3775 lib/node.js canReplaceWith and gather-dep-set.js.
// A cycle's incoming constraint matters only if its source survives.
#[cfg(test)]
#[test]
fn global_top_dependency_cycles_respect_the_private_replacement_set() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;
    use std::path::PathBuf;

    let candidate = Node::new("node_modules/a", json!({"version":"2.0.0"})).unwrap();
    for shared in [false, true] {
        let mut packages = json!({
            "":{"name":"project","dependencies":{"a":"*"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1"}}
        });
        if shared {
            packages[""]["dependencies"]["b"] = json!("*");
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        for global in [false, true] {
            tree.inventory.global_root = global.then(|| PathBuf::from("/tree").into());
            let b = tree.inventory.get("node_modules/b").unwrap();
            assert_eq!(tree.is_top_for_peers(b), global);
            assert!(!tree.satisfied_by(&b.edges_out["a"], &candidate));
            assert_eq!(
                tree.can_replace_with("node_modules/a", &candidate, &[]),
                !shared
            );
        }
    }
}

// npm/cli 7acc3775 lib/node.js canReplaceWith and gather-dep-set.js.
// Removing a consumer frees the cycle, while a detached optional dep
// no longer participates in the private dependency closure.
#[cfg(test)]
#[test]
fn replacement_ignores_detached_consumers_of_the_node_and_its_cycle() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"a":"*","client":"1","owner":"1"}},
        "node_modules/a":{
            "version":"1.0.0","dependencies":{"b":"1"},"optionalDependencies":{"maybe":"1"}
        },
        "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1"}},
        "node_modules/maybe":{"version":"1.0.0"},
        "node_modules/client":{"version":"1.0.0","dependencies":{"a":"1"}},
        "node_modules/owner":{"version":"1.0.0","dependencies":{"b":"1"}}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let slot = "node_modules/a";
    let new = Node::new(slot, json!({"version":"2.0.0"})).unwrap();
    assert!(!tree.can_replace_with(slot, &new, &[]));
    tree.inventory.delete("node_modules/client").unwrap();
    tree.inventory.delete("node_modules/maybe").unwrap();
    assert!(!tree.can_replace_with(slot, &new, &[]));
    tree.inventory.delete("node_modules/owner").unwrap();
    assert!(tree.can_replace_with(slot, &new, &[]));
}

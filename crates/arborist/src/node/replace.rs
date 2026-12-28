//! Replacement checks from npm/cli workspaces/arborist/lib/node.js.
mod relocate;
use crate::{Node, Tree};
use indexmap::IndexSet;

impl Node {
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
            || current.package_name() != replacement.package_name()
            || !current.edges_out.is_empty()
                && current.override_context != replacement.override_context
        {
            return false;
        }
        let mut private = None;
        for (from, name) in &current.edges_in {
            let consumer = &self.inventory.nodes[from];
            let edge = &consumer.edges_out[name];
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
            if self.is_top_for_peers(consumer) && consumer.location != location {
                return false;
            }
            // Only compute the private dependency closure on a conflict.
            // A dependency shared outside the closure must keep its vote.
            let removed = private.get_or_insert_with(|| {
                self.gather_dep_set(IndexSet::from([location.to_owned()]), |edge| {
                    edge.to.as_deref() != Some(location) && self.edge_valid(edge)
                })
            });
            if !removed.contains(from) {
                return false;
            }
        }
        true
    }
}

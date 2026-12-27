//! Resolve disjoint peer sets across a package and its dependency (#3933).
//! Both consumers must see the same providers: nesting a second provider
//! directly inside a peer consumer would violate the peer contract.
use crate::{Edge, EdgeType, Node, Tree};
use std::collections::VecDeque;

impl Tree {
    fn sole_owner(&self, node: &Node) -> Option<&Node> {
        let [(from, name)] = node.edges_in.as_slice() else {
            return None;
        };
        let owner = self.inventory.get(from)?;
        let edge = owner.edges_out.get(name)?;
        (edge.kind == EdgeType::Prod && self.edge_valid(edge)).then_some(owner)
    }

    pub(super) fn workspace_entry(&self, node: &Node) -> bool {
        let Some(owner) = self.sole_owner(node) else {
            return false;
        };
        owner.is_top()
            && !owner.location.is_empty()
            && self.inventory.nodes[""].edges_out.values().any(|edge| {
                edge.workspace() && edge.spec.strip_prefix("file:") == Some(&owner.location)
            })
    }

    fn competing_peer(&self, edge: &Edge, other: &Node) -> bool {
        if edge.kind != EdgeType::Peer
            || edge.override_key.is_some()
            || self.inventory.nodes[""].edges_out.contains_key(&edge.name)
        {
            return false;
        }
        let Some(request) = other.edges_out.get(&edge.name) else {
            return false;
        };
        request.kind == EdgeType::Peer
            && request.override_key.is_none()
            && request.to == edge.to
            && self.edge_valid(request)
            && modpkg_node_semver::intersects(&edge.spec, &request.spec) == Ok(false)
    }

    // A direct project dependency takes precedence over the peer request
    // of its own transitive dependency.
    pub(super) fn project_peer_wins(&self, edge: &Edge) -> bool {
        let Some(child) = self.inventory.get(&edge.from) else {
            return false;
        };
        let Some(owner) = self.sole_owner(child) else {
            return false;
        };
        self.sole_owner(owner)
            .is_some_and(|root| root.location.is_empty())
            && self.competing_peer(edge, owner)
    }

    // npm chooses the child's providers for a workspace-owned package.
    // The resulting lock can be replayed without resolving the group again.
    pub(in crate::arborist) fn workspace_peer_won(&self, edge: &Edge) -> bool {
        if edge.kind != EdgeType::Peer || edge.to.is_none() || self.edge_valid(edge) {
            return false;
        }
        let Some(owner) = self.inventory.get(&edge.from) else {
            return false;
        };
        self.workspace_entry(owner)
            && owner
                .edges_out
                .values()
                .filter(|dep| dep.kind == EdgeType::Prod)
                .filter_map(|e| self.inventory.get(e.to.as_deref()?))
                .any(|child| {
                    self.sole_owner(child)
                        .is_some_and(|p| p.location == owner.location)
                        && self.competing_peer(edge, child)
                })
    }

    pub(in crate::arborist) fn hoist_competing_consumer(
        &mut self,
        loc: &mut String,
        peers: &mut VecDeque<String>,
        pending: &mut super::super::deps_queue::DepsQueue,
    ) -> bool {
        if !loc.contains("/node_modules/")
            || !self.inventory.nodes[""].package["overrides"].is_null()
        {
            return false;
        }
        let child = &self.inventory.nodes[loc.as_str()];
        if child.edges_out.is_empty()
            || !child
                .edges_out
                .values()
                .all(|edge| edge.peer() && self.project_peer_wins(edge))
        {
            return false;
        }
        let root = format!("node_modules/{}", child.name);
        if self.inventory.nodes[""].edges_out.contains_key(&child.name) {
            return false;
        }
        if !self.relocate_peer_set([(loc.clone(), root.clone())].into(), peers, pending) {
            return false;
        }
        *loc = root;
        true
    }
}

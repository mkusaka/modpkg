//! lib/deepest-nesting-target.js. A non-root peer consumer cannot host its peer.
use crate::{Edge, Node, Tree};

impl Tree {
    pub(crate) fn is_global_top(&self, node: &Node) -> bool {
        self.inventory.global_root.is_some()
            && node
                .in_node_modules()
                .and_then(|parent| self.inventory.get(parent))
                .is_some_and(|parent| self.is_project_root(parent))
    }

    // loadActual #findMissingEdges attaches requested siblings to a
    // dummy parent. Represent its location without adding a manifest
    // or an installation destination to the inventory.
    pub(crate) fn lookup_parent_slot<'a>(&self, node: &'a Node) -> Option<&'a str> {
        if !self.inventory.scanned_packages {
            return None;
        }
        let slot = node.in_node_modules()?;
        if self.inventory.get(slot).is_some()
            || !self.inventory.display_ancestors && node.sibling_slot() != Some(slot)
        {
            return None;
        }
        // A linked store target has no incoming edges of its own.
        // Resolving an outgoing sibling attaches both to the dummy parent.
        let attached = !node.edges_in.is_empty()
            || node
                .edges_out
                .values()
                .filter_map(|edge| edge.to.as_deref())
                .any(|loc| crate::node::package_parent(loc) == Some(slot));
        attached.then_some(slot)
    }

    // A directory within a package can be an independent filesystem top.
    // Only actual child slots have an npm package parent.
    pub(crate) fn is_top_for_peers(&self, node: &Node) -> bool {
        // An orphaned package slot in a partial lock can have an fsParent
        // but no package parent. Node.isTop allows peers nested there.
        let Some(slot) = node.in_node_modules() else {
            return true;
        };
        let Some(parent) = self.inventory.get(slot) else {
            return self.lookup_parent_slot(node).is_none();
        };
        self.inventory.global_root.is_some() && self.is_project_root(parent)
    }

    // Workspaces may have another workspace between them and the project
    // root. A literal node_modules split skips that placement candidate.
    // Keep ordinary installed packages on the direct parent lookup path.
    pub(crate) fn resolve_parent_location<'a>(&'a self, node: &'a Node) -> Option<&'a str> {
        if let Some(parent) = node.in_node_modules() {
            if parent.is_empty() || self.inventory.get(parent).is_some() {
                return Some(parent);
            }
            // load-actual.js #findMissingEdges uses a dummy parent for
            // store siblings. Keep that step before the hoisted fallback.
            if !self.inventory.virtual_inspection && node.sibling_slot() == Some(parent) {
                return Some(parent);
            }
        }
        // The lock may omit the parent entirely. A sibling at that
        // missing location is not a child of any node we can resolve.
        self.ancestry(&node.location)
            .nth(1)
            .map(|parent| parent.location.as_str())
    }

    pub fn deepest_nesting_target(&self, start: &str, name: &str) -> Option<&Node> {
        // A parent outside the project can itself have filesystem
        // children. Stop at the final resolveParent, not the first "..".
        let mut ancestors = self.ancestry(start);
        let mut target = ancestors.next()?;
        while !self.is_project_root(target)
            && !self.is_global_top(target)
            && target.placement_edge(name).is_some_and(Edge::peer)
        {
            let Some(parent) = ancestors.next() else {
                break;
            };
            target = parent;
        }
        Some(target)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    // npm/cli 7acc3775 test/edge.js "peer dep at top level, nesting
    // allowed" and "peer dep below top level, nesting disallowed".
    #[test]
    fn peer_local_requires_an_attached_parent() {
        let consumer = "node_modules/parent/node_modules/consumer";
        let provider = format!("{consumer}/node_modules/peer");
        for attached in [false, true] {
            let mut packages = json!({
                "":{"name":"project"},
                (consumer):{"version":"1.0.0","peerDependencies":{"peer":"1"}},
                (provider.as_str()):{"version":"1.0.0"}
            });
            if attached {
                packages["node_modules/parent"] = json!({"version":"1.0.0"});
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let node = tree.inventory.get(consumer).unwrap();
            let edge = &node.edges_out["peer"];
            assert_eq!(edge.to.as_deref(), Some(provider.as_str()));
            assert_eq!(tree.is_top_for_peers(node), !attached);
            assert_eq!(tree.edge_error(edge), attached.then_some("PEER LOCAL"));
            assert_eq!(tree.edge_valid(edge), !attached);
        }
    }
}

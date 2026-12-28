//! PlaceDep's walk over a pre-resolved virtual peer set.
use super::child_location;
use crate::can_place_dep::PlacementReport;
use crate::{CanPlaceDep, Edge, Error, Inventory, Node, Placement, Tree};

impl Tree {
    /// Place missing peers alongside a new root dependency. An invalid peer
    /// in the virtual set corresponds to peerConflicted in place-dep.js.
    /// Keep the declaration in the graph without requesting a replacement.
    /// The caller still applies strict peer validation during resolution.
    pub fn place_root_peer_set(
        &mut self,
        edge: &Edge,
        group: &Tree,
    ) -> Result<Vec<(String, PlacementReport)>, Error> {
        let invalid = || Error::new("ERESOLVE", "Invalid root peer placement");
        let root = self.root().ok_or_else(invalid)?;
        if !edge.from.is_empty()
            || !edge.prod()
            || edge.to.is_some()
            || root.edges_out.get(&edge.name) != Some(edge)
            || root.package.get("overrides").is_some()
            || self.legacy_peer_deps
        {
            return Err(invalid());
        }

        // Stage the entire walk before publishing any node. A later conflict
        // must leave the original incoming edges and inventory intact.
        let mut inventory = Inventory::default();
        for (_, node) in self.inventory.iter() {
            inventory.add(node.clone());
        }
        let mut staged = Self::from_inventory(inventory, false);
        let policy = CanPlaceDep::default();
        let mut pending = vec![edge.clone()];
        let mut placed = Vec::new();
        while let Some(request) = pending.pop() {
            let location = child_location("", &request.name);
            let dep = group.inventory.get(&location).ok_or_else(invalid)?;
            if let Some(existing) = staged.inventory.get(&location) {
                if staged.satisfied_by(&request, existing) {
                    continue;
                }
                return Err(invalid());
            }
            if dep.target.is_some()
                || !dep.errors.is_empty()
                || dep.inert()
                || dep.name != dep.package_name()
                || !staged.satisfied_by(&request, dep)
                || dep.edges_out.values().any(|e| !e.peer())
            {
                return Err(invalid());
            }
            let target = staged.root().ok_or_else(invalid)?;
            let clean = |_: &Node| false;
            let report = policy.check_group(&staged, target, &request, group, clean)?;
            if report.placement != Placement::Ok {
                return Err(invalid());
            }
            let node = Node::new(&location, dep.package.clone())?;
            for peer in dep.edges_out.values().rev() {
                if peer.missing() {
                    return Err(invalid());
                }
                if peer.to.is_some() && group.edge_valid(peer) {
                    pending.push(peer.clone());
                }
            }
            staged.inventory.add(node);
            staged.resolve_edges();
            placed.push((location, report));
        }
        if placed.iter().any(|(loc, _)| {
            let node = &staged.inventory.nodes[loc];
            node.edges_out.values().any(Edge::missing)
        }) {
            return Err(invalid());
        }
        for (location, _) in &placed {
            let node = staged.inventory.get(location).expect("staged provider");
            self.inventory.add(node.clone());
        }
        self.resolve_edges();
        Ok(placed)
    }
}

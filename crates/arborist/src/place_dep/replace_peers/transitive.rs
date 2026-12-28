//! A transitive dependency can be placed locally even if the nearest
//! provider of its peer is fixed by the project's dependency graph.
use super::{child_location, conflict};
use crate::can_place_dep::PlacementReport;
use crate::node::explain::Explainer;
use crate::{CanPlaceDep, Edge, Error, Inventory, Node, Placement, Tree};
use serde_json::{json, Value};
use std::path::Path;

impl Tree {
    /// Handle a non-strict transitive request with one blocked peer.
    /// Return the conflicting edge to the queue with its diagnostic.
    pub fn place_transitive_peer_conflict(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        mut warn: impl FnMut(&Edge, Value),
    ) -> Result<(String, PlacementReport), Error> {
        let owner = self.inventory.get(&entry.from).ok_or_else(conflict)?;
        let location = child_location(&entry.from, &entry.name);
        let slot = child_location("", &entry.name);
        let dep = group.inventory.get(&slot).ok_or_else(conflict)?;
        if self.legacy_peer_deps
            || !entry.prod()
            || owner.is_top()
            || owner.target.is_some()
            || owner.edges_out.get(&entry.name) != Some(entry)
            || self.edge_valid(entry)
            || self.inventory.get(&location).is_some()
            || !group.flat_registry_set()
            || !self.satisfied_by(entry, dep)
            || dep.edges_out.len() != 1
        {
            return Err(conflict());
        }
        let report = CanPlaceDep::default().check_group(self, owner, entry, group, |_| false)?;
        if report.placement != Placement::Conflict
            || report.own != Placement::Ok
            || report.conflicts.len() != 1
        {
            return Err(conflict());
        }
        let name = &report.conflicts[0].edge.name;
        let mut inventory = Inventory::default();
        for (_, node) in self.inventory.iter() {
            inventory.add(node.clone());
        }
        let next = Node::new(&location, dep.package.clone())?;
        inventory.add(next.clone());
        let mut staged = Self::from_inventory(inventory, false);
        staged.resolve_edges();
        let request = &staged.inventory.nodes[&location].edges_out[name];
        let provider = child_location("", name);
        if request.to.as_ref() != Some(&provider) || staged.edge_valid(request) {
            return Err(conflict());
        }
        let describe = |error| Error::new("ERESOLVE", error);
        let actual = Explainer::new(&staged, base);
        let current = actual
            .explain_via(&provider, &actual, request)
            .map_err(describe)?;
        let proposed = Explainer::new(group, base)
            .with_source(&actual, &entry.from)
            .map_err(describe)?
            .explain_via(&provider, &actual, request)
            .map_err(describe)?;
        let warning = json!(["ERESOLVE", "overriding peer dependency", {
            "code":"ERESOLVE", "edge":proposed["dependents"][0], "dep":proposed,
            "current":current, "peerConflict":current, "isMine":false,
            "force":false, "strictPeerDeps":false
        }]);
        self.inventory.add(next);
        self.resolve_edges();
        warn(request, warning);
        Ok((location, report))
    }
}

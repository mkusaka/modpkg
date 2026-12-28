//! A transitive dependency can be placed locally even if the nearest
//! provider of its peer is fixed by the project's dependency graph.
use super::{child_location, conflict};
use crate::can_place_dep::PlacementReport;
use crate::node::explain::Explainer;
use crate::{CanPlaceDep, Edge, Error, Inventory, Node, Placement, Tree};
use serde_json::{json, Value};
use std::path::Path;

impl Tree {
    /// Handle a non-strict transitive request ending in one blocked peer.
    /// Return the conflicting edge to the queue with its diagnostic.
    pub fn place_transitive_peer_conflict(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        mut warn: impl FnMut(&Edge, Value),
    ) -> Result<Vec<(String, PlacementReport)>, Error> {
        let owner = self.inventory.get(&entry.from).ok_or_else(conflict)?;
        if self.legacy_peer_deps
            || !entry.prod()
            || owner.is_top()
            || owner.target.is_some()
            || owner.edges_out.get(&entry.name) != Some(entry)
            || self.edge_valid(entry)
            || !group.flat_registry_set()
        {
            return Err(conflict());
        }
        let mut inventory = Inventory::default();
        for (_, node) in self.inventory.iter() {
            inventory.add(node.clone());
        }
        let mut staged = Self::from_inventory(inventory, false);
        let mut placements = Vec::new();
        let mut request = entry.clone();
        loop {
            let target = &staged.inventory.nodes[&entry.from];
            let policy = CanPlaceDep::default();
            let report = policy.check_group(&staged, target, &request, group, |_| false)?;
            let location = child_location(&entry.from, &request.name);
            let slot = child_location("", &request.name);
            let dep = group.inventory.get(&slot).ok_or_else(conflict)?;
            if report.placement != Placement::Conflict
                || report.own != Placement::Ok
                || report.conflicts.is_empty()
                || staged.inventory.get(&location).is_some()
                || !staged.satisfied_by(&request, dep)
                || dep.edges_out.len() != 1
            {
                return Err(conflict());
            }
            let name = &report.conflicts[0].edge.name;
            let next = Node::new(&location, dep.package.clone())?;
            staged.inventory.add(next);
            staged.resolve_edges();
            request = staged.inventory.nodes[&location].edges_out[name].clone();
            placements.push((location, report));
            if request.to.is_some() {
                break;
            }
        }
        let request = &request;
        let provider = child_location("", &request.name);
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
        self.inventory = staged.inventory;
        warn(request, warning);
        Ok(placements)
    }

    /// Revisit a transitive peer leaf. A conflicting candidate can be
    /// retained or added when it agrees with the other consumers.
    pub fn revisit_peer_leaf(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        mut warn: impl FnMut(&Edge, Value),
    ) -> Result<PlacementReport, Error> {
        let root = self.root().ok_or_else(conflict)?;
        let owner = self.inventory.get(&entry.from).ok_or_else(conflict)?;
        let slot = child_location("", &entry.name);
        let dep = group.inventory.get(&slot).ok_or_else(conflict)?;
        if !entry.peer()
            || entry.optional()
            || owner.edges_out.get(&entry.name) != Some(entry)
            || self.edge_valid(entry)
            || !self.flat_registry_set()
            || !group.flat_registry_set()
            || !dep.edges_out.is_empty()
            || self
                .peer_entry_sets(&entry.from)
                .iter()
                .any(|(edge, _)| edge.from.is_empty())
        {
            return Err(conflict());
        }
        let report = CanPlaceDep::default().check_group(self, root, entry, group, |_| false)?;
        let mut inventory = Inventory::default();
        for (_, node) in self.inventory.iter() {
            inventory.add(node.clone());
        }
        match report.placement {
            Placement::Ok if entry.to.is_none() && !self.satisfied_by(entry, dep) => {
                inventory.add(Node::new(&slot, dep.package.clone())?);
            }
            Placement::Conflict | Placement::Keep if entry.to.as_ref() == Some(&slot) => {}
            _ => return Err(conflict()),
        }
        let mut staged = Self::from_inventory(inventory, false);
        staged.resolve_edges();
        let provider = staged.inventory.get(&slot).ok_or_else(conflict)?;
        if report.placement == Placement::Ok
            && provider.edges_in.iter().any(|(from, key)| {
                let edge = &staged.inventory.nodes[from].edges_out[key];
                from != &entry.from && !staged.edge_valid(edge)
            })
        {
            return Err(conflict());
        }
        let request = &staged.inventory.nodes[&entry.from].edges_out[&entry.name];
        let describe = |error| Error::new("ERESOLVE", error);
        let actual = Explainer::new(&staged, base);
        let current = actual.explain(&slot).map_err(describe)?;
        let proposed = Explainer::new(group, base)
            .with_source(&actual, &entry.from)
            .map_err(describe)?
            .explain_via(&slot, &actual, request)
            .map_err(describe)?;
        let mut details = json!({
            "code":"ERESOLVE","current":current.as_ref(),"edge":proposed["dependents"][0],
            "dep":proposed,"isMine":false,"force":false,"strictPeerDeps":false
        });
        if report.placement == Placement::Conflict {
            details["peerConflict"] = json!({"current":current.as_ref(),"peer":proposed});
        }
        let warning = json!(["ERESOLVE", "overriding peer dependency", details]);
        self.inventory = staged.inventory;
        let conflict = &self.inventory.nodes[&entry.from].edges_out[&entry.name];
        warn(conflict, warning);
        Ok(report)
    }
}

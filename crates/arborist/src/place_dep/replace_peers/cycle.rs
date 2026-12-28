//! Replacement of a private peer cycle pinned at two project dependencies.
use super::{child_location, conflict};
use crate::can_place_dep::PlacementReport;
use crate::node::explain::Explainer;
use crate::{CanPlaceDep, Edge, Error, Inventory, Node, Placement, Tree};
use indexmap::IndexSet;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;

fn peer(node: &Node) -> Result<&Edge, Error> {
    node.edges_out
        .values()
        .next()
        .filter(|edge| edge.peer() && !edge.optional() && node.edges_out.len() == 1)
        .ok_or_else(conflict)
}

fn describe(node: &Node, dependents: Vec<Value>) -> Value {
    json!({
        "location":node.location, "name":node.name, "version":node.version,
        "isWorkspace":false, "dependents":dependents
    })
}

// Node.explain caches the first explanation for each member. A back edge
// contains only the name and version. Peer edges predate project edges.
fn explain_cycle(
    tree: &Tree,
    members: &IndexSet<String>,
    base: &Path,
) -> Result<HashMap<String, Value>, Error> {
    let mut cache = HashMap::new();
    let first = &tree.inventory.nodes[&members[0]];
    let mut from = json!({"name":first.name,"version":first.version});
    for location in members {
        let node = &tree.inventory.nodes[location];
        let edge = peer(node)?;
        let target = &tree.inventory.nodes[edge.to.as_ref().ok_or_else(conflict)?];
        let mut dependents = vec![edge.explain(Some(from), false, None)];
        if let Some(request) = tree.root().unwrap().edges_out.get(&target.name) {
            let root = json!({"location":base});
            dependents.push(request.explain(Some(root), false, tree.edge_error(request)));
        }
        from = describe(target, dependents);
        cache.insert(target.location.clone(), from.clone());
    }
    Ok(cache)
}

impl Tree {
    // Starting at the invalid project request, only its predecessor may
    // also be anchored. Refuse to prune a member with an outside owner.
    fn private_peer_cycle(&self, start: &str) -> Result<IndexSet<String>, Error> {
        let mut members = IndexSet::new();
        let mut path = start;
        while members.insert(path.to_owned()) {
            if members.len() > 100 {
                return Err(Error::new("E2BIG", "Peer cycle explanation too large"));
            }
            let node = self.inventory.get(path).ok_or_else(conflict)?;
            let edge = peer(node)?;
            if !self.edge_valid(edge) {
                return Err(conflict());
            }
            path = edge.to.as_deref().ok_or_else(conflict)?;
        }
        if path != start || members.len() < 3 {
            return Err(conflict());
        }
        let last = members.len() - 1;
        for (index, location) in members.iter().enumerate() {
            let node = &self.inventory.nodes[location];
            let anchored = index == 0 || index == last;
            if node.edges_in.len() != 1 + usize::from(anchored)
                || node.edges_in.iter().any(|(from, _)| from.is_empty()) != anchored
            {
                return Err(conflict());
            }
        }
        Ok(members)
    }

    /// Place a non-explicit project request into a closed peer cycle.
    /// After a failed check a caller may retry with the entry alone. A
    /// complete virtual set instead walks the peers until the fixed provider.
    pub fn place_peer_cycle(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        force: bool,
        mut diagnostic: impl FnMut(&Edge, Value),
    ) -> Result<Vec<(String, PlacementReport)>, Error> {
        let root = self.root().ok_or_else(conflict)?;
        if !entry.prod()
            || !entry.from.is_empty()
            || root.edges_out.get(&entry.name) != Some(entry)
            || !self.flat_registry_set()
            || !group.flat_registry_set()
        {
            return Err(conflict());
        }
        if self.edge_valid(entry) {
            return Ok(Vec::new());
        }
        let slot = entry.to.as_deref().ok_or_else(conflict)?;
        let mut members = self.private_peer_cycle(slot)?;
        let fixed = members.last().unwrap().clone();
        let other = &self.inventory.nodes[&fixed];
        let constraint = &root.edges_out[&other.name];
        let incoming = group.inventory.get(slot).ok_or_else(conflict)?;
        if !self.satisfied_by(entry, incoming)
            || !self.edge_valid(constraint)
            || self.satisfied_by(peer(other)?, incoming)
        {
            return Err(conflict());
        }
        let policy = CanPlaceDep::default();
        let report = policy.check_group(self, root, entry, group, |_| false)?;
        if report.own != Placement::Replace {
            return Err(conflict());
        }
        let blocked = report.placement == Placement::Conflict;
        if !blocked && (!force || group.inventory.iter().len() != 2) {
            return Err(conflict());
        }
        let owner_edge = peer(other)?;
        if force && blocked {
            members.move_index(members.len() - 1, 0);
        }
        let cache = explain_cycle(self, &members, base)?;
        let edge = owner_edge.explain(Some(cache[&fixed].clone()), false, None);
        let project = json!({"location":base});
        let root_edge = entry.explain(Some(project), false, self.edge_error(entry));
        let source = if force && blocked { &edge } else { &root_edge };
        let installing = json!({
            "name":root.package["name"].as_str().filter(|s| !s.is_empty()),
            "version":root.version,"path":base
        });
        let mut dep = describe(incoming, vec![source.clone()]);
        dep["whileInstalling"] = installing.clone();
        let mut details = json!({
            "code":"ERESOLVE","current":cache[slot],"dep":dep,
            "edge":if force { &edge } else { &root_edge },
            "isMine":true,"force":force,"strictPeerDeps":false
        });
        if blocked {
            let request = peer(incoming)?;
            let target = request.to.as_deref().ok_or_else(conflict)?;
            let candidate = group.inventory.get(target).ok_or_else(conflict)?;
            let via = request.explain(Some(dep), false, None);
            let mut proposed = describe(candidate, vec![via]);
            proposed["whileInstalling"] = installing.clone();
            let current = cache.get(target).ok_or_else(conflict)?;
            details["peerConflict"] = json!({"current":current,"peer":proposed});
        }
        if !force {
            details["name"] = json!("Error");
            diagnostic(entry, details);
            return Err(Error::new("ERESOLVE", "could not resolve"));
        }

        let mut inventory = Inventory::default();
        for (path, node) in self.inventory.iter() {
            if path == fixed || !members.contains(path) {
                inventory.add(node.clone());
            }
        }
        let mut staged = Self::from_inventory(inventory, false);
        let mut placements = vec![(slot.to_owned(), report)];
        let first = Node::new(slot, incoming.package.clone())?;
        staged.inventory.add(first);
        staged.resolve_edges();
        let mut at = slot.to_owned();
        let mut closing = None;
        let limit = if blocked { members.len() } else { 0 };
        for _ in 0..limit {
            let request = peer(&staged.inventory.nodes[&at])?;
            let next = child_location("", &request.name);
            if !members.contains(&next) || placements.len() >= members.len() {
                return Err(conflict());
            }
            let target = staged.root().unwrap();
            let check = policy.check_group(&staged, target, request, group, |_| false)?;
            if check.placement != Placement::Conflict {
                return Err(conflict());
            }
            if next == fixed && check.own == Placement::Conflict {
                let why = Explainer::new(&staged, base);
                let mut candidate = Explainer::new(group, base)
                    .explain_via(&next, &why, request)
                    .map_err(|error| Error::new("ERESOLVE", error))?;
                candidate["whileInstalling"] = installing;
                let warning = json!({
                    "code":"ERESOLVE","current":cache[&fixed],"peerConflict":cache[&fixed],
                    "edge":candidate["dependents"][0],"dep":candidate,
                    "isMine":true,"force":true,"strictPeerDeps":false
                });
                closing = Some((request.clone(), warning));
                break;
            }
            let candidate = group.inventory.get(&next).ok_or_else(conflict)?;
            if check.own != Placement::Ok || !staged.satisfied_by(request, candidate) {
                return Err(conflict());
            }
            let node = Node::new(&next, candidate.package.clone())?;
            staged.inventory.add(node);
            staged.resolve_edges();
            placements.push((next.clone(), check));
            at = next;
        }
        if blocked && closing.is_none() {
            return Err(conflict());
        }
        let overridden = owner_edge.clone();
        self.inventory = staged.inventory;
        let message = |body: Value| json!(["ERESOLVE", "overriding peer dependency", body]);
        diagnostic(&overridden, message(details));
        if let Some((edge, warning)) = closing {
            diagnostic(&edge, message(warning));
        }
        Ok(placements)
    }
}

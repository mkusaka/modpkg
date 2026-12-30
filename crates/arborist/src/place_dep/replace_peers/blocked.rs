//! PlaceDep's fallback when a root peer set cannot move any deeper.
use super::{child_location, conflict};
use crate::can_place_dep::PlacementReport;
use crate::node::explain::Explainer;
use crate::{CanPlaceDep, Edge, Error, Node, Placement, Tree};
use serde_json::{json, Value};
use std::path::Path;

impl Tree {
    /// Resolve an explicit request blocked at the project root. The caller owns
    /// the peer queue and records the conflicting edge supplied with a warning.
    /// An absent placement leaves the current provider in the inventory.
    pub fn place_blocked_peer_set(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        force: bool,
        legacy: bool,
        mut diagnostic: impl FnMut(&Edge, Value),
    ) -> Result<Option<(String, PlacementReport)>, Error> {
        let root = self.root().ok_or_else(conflict)?;
        let owner = self.inventory.get(&entry.from).ok_or_else(conflict)?;
        let edge = owner.edges_out.get(&entry.name).ok_or_else(conflict)?;
        let slot = child_location("", &edge.name);
        let dep = group.inventory.get(&slot).ok_or_else(conflict)?;
        let direct = edge.peer()
            && self
                .peer_entry_sets(&edge.from)
                .iter()
                .any(|(request, _)| request.from.is_empty());
        if edge != entry
            || edge.to.as_ref().is_some_and(|path| path != &slot)
            || edge.peer() && edge.to.is_none()
            || !(edge.prod() && edge.from.is_empty() || direct)
            || !self.flat_registry_set()
            || !group.flat_registry_set()
            || !self.satisfied_by(edge, dep)
            || dep.edges_out.values().any(|e| !e.peer())
        {
            return Err(conflict());
        }
        let policy = CanPlaceDep {
            explicit_request: true,
            ..Default::default()
        };
        let mut report = policy.check_group(self, root, edge, group, |_| false)?;
        if legacy {
            if edge.peer() || force || group.inventory.iter().len() != 2 {
                return Err(conflict());
            }
        } else if report.placement != Placement::Conflict {
            if !force || edge.to.is_some() || group.inventory.iter().len() != 2 {
                return Err(conflict());
            }
        } else if !force || report.own == Placement::Conflict {
            if force && !edge.peer() {
                return Err(conflict());
            }
            let mut details = self.blocked_explanation(edge, group, &report, base, force)?;
            if !force {
                details["name"] = json!("Error");
                diagnostic(edge, details);
                return Err(Error::new("ERESOLVE", "could not resolve"));
            }
            diagnostic(
                edge,
                json!(["ERESOLVE", "overriding peer dependency", details]),
            );
            return Ok(None);
        }
        // Force accepts the entry itself, leaving conflicting providers
        // unplaced. Legacy loads the new node without any outgoing peers.
        if !edge.prod() || !matches!(report.own, Placement::Replace | Placement::Ok) {
            return Err(conflict());
        }
        // Legacy peer specs must be skipped before Edge validation, not
        // detached after creating a non-legacy replacement.
        let next = Node::for_install(&slot, dep.package.clone(), legacy)?;
        self.inventory.add(next);
        self.resolve_edges();
        report.placement = report.own;
        report.conflicts.clear();
        Ok(Some((slot, report)))
    }

    fn blocked_explanation(
        &self,
        edge: &Edge,
        group: &Tree,
        report: &PlacementReport,
        base: &Path,
        force: bool,
    ) -> Result<Value, Error> {
        let describe = |error| Error::new("ERESOLVE", error);
        let existing = Explainer::new(self, base);
        let proposed = Explainer::new(group, base)
            .with_source(&existing, &edge.from)
            .map_err(describe)?;
        let slot = child_location("", &edge.name);
        let current = match &edge.to {
            Some(path) => (*existing.explain(path).map_err(describe)?).clone(),
            None => Value::Null,
        };
        let mut dep = proposed
            .explain_via(&slot, &existing, edge)
            .map_err(describe)?;
        if self.inventory.nodes[&edge.from].package_name().is_empty() {
            dep["whileInstalling"]["name"] = Value::Null;
        }
        let peer = if let Some(blocked) = report.conflicts.last() {
            let location = child_location("", &blocked.edge.name);
            let provider = existing.explain(&location).map_err(describe)?;
            // Preserve the real entry's error when the virtual root has a
            // provider and the project does not. Walk the failed peer path.
            let mut candidate = dep.clone();
            for child in &report.conflicts {
                if candidate["location"] != child.edge.from {
                    return Err(conflict());
                }
                let via = child.edge.explain(Some(candidate), false, None);
                let path = child_location("", &child.edge.name);
                candidate = json!({
                    "location":path,"name":child.edge.name,"version":child.version,
                    "isWorkspace":false,"dependents":[via],"whileInstalling":dep["whileInstalling"]
                });
            }
            json!({"current":provider.as_ref(),"peer":candidate})
        } else {
            json!({"current":current,"peer":dep})
        };
        Ok(json!({
            "code":"ERESOLVE", "current":current, "dep":dep,
            "edge":dep["dependents"][0], "peerConflict":peer,
            "isMine":true, "force":force, "strictPeerDeps":false
        }))
    }
}

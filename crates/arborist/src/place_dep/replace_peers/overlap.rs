//! Prune orphaned peers after replacing the owner. Preserve a provider
//! when any valid edge outside the discarded branch still needs it.
use super::{conflict, Changes};
use crate::node::explain::Explainer;
use crate::{Edge, Error, Node, Tree};
use indexmap::IndexSet;
use serde_json::{json, Value};
use std::path::Path;

impl Tree {
    pub(super) fn previous_peer_targets(&self, slot: &str) -> IndexSet<String> {
        self.inventory
            .get(slot)
            .into_iter()
            .flat_map(|node| node.edges_out.values())
            .filter(|edge| edge.peer() && self.edge_valid(edge))
            .filter_map(|edge| edge.to.clone())
            .collect()
    }

    pub(super) fn prune_stale_peers(&mut self, prior: IndexSet<String>, changes: &mut Changes) {
        if prior.is_empty() {
            return;
        }
        let obsolete = self.gather_dep_set(prior, |edge| self.edge_valid(edge));
        if !obsolete.is_empty() {
            for path in obsolete {
                self.inventory.delete(&path);
                changes.removed.insert(path);
            }
            self.resolve_edges();
        }
    }

    // A parent placement warns about a peer in the outgoing group.
    // Explain the owner first, so the back edge terminates at that owner.
    pub(super) fn cyclic_warning(
        &self,
        explain: &Explainer<'_>,
        edge: &Edge,
        dep: &Node,
        base: &Path,
    ) -> Result<Value, Error> {
        let owner = self.inventory.get(&edge.from).ok_or_else(conflict)?;
        let provider = self.inventory.get(&dep.location).ok_or_else(conflict)?;
        let source = explain
            .explain(&edge.from)
            .map_err(|error| Error::new("ERESOLVE", error))?;
        let brief = json!({"name":owner.name,"version":owner.version});
        let backlink = edge.explain(Some(brief), false, self.edge_error(edge));
        let request = edge.explain(Some((*source).clone()), false, self.edge_error(edge));
        let current = json!({
            "location":provider.location,"name":provider.name,"version":provider.version,
            "dependents":[backlink],"isWorkspace":false
        });
        let project = self.root().ok_or_else(conflict)?;
        let candidate = json!({
            "location":dep.location,"name":dep.name,"version":dep.version,
            "dependents":[request],"isWorkspace":false,
            "whileInstalling":{
                "name":project.package["name"].as_str().filter(|name| !name.is_empty()),
                "version":project.version,"path":base
            }
        });
        Ok(json!(["ERESOLVE","overriding peer dependency",{
            "code":"ERESOLVE","current":current,"edge":request,"dep":candidate,
            "isMine":true,"force":false,"peerConflict":current,"strictPeerDeps":false
        }]))
    }
}

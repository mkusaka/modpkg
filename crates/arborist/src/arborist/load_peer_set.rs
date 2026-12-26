//! Peer-set lookahead from build-ideal-tree.js. Resolve a peer's own peers
//! before hoisting the entry package beyond their deepest compatible ancestor.
use crate::{Edge, Error, Node, Tree};
use modpkg_node_semver::Range;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default)]
pub(super) struct PeerSet {
    manifests: HashMap<(String, String), Value>,
}

impl PeerSet {
    pub(super) fn take(&mut self, edge: &Edge) -> Option<Value> {
        if !edge.peer() || edge.from.is_empty() {
            return None;
        }
        self.manifests
            .remove(&(edge.name.clone(), edge.spec.clone()))
    }

    pub(super) fn load(
        &mut self,
        tree: &Tree,
        source: &str,
        entry: &Node,
        fetch: &mut impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Vec<Edge>, Error> {
        let mut peers = Vec::new();
        // A root entry cannot move any deeper. Its peers are processed on
        // the main queue, as are peers requiring ancestry-specific overrides.
        if source.is_empty() || !tree.inventory.nodes[""].package["overrides"].is_null() {
            return Ok(peers);
        }
        let mut queue: VecDeque<_> = entry
            .edges_out
            .values()
            .filter(|e| e.peer())
            .cloned()
            .collect();
        if queue.is_empty() {
            return Ok(peers);
        }
        let mut seen = HashSet::from([entry.name.clone()]);
        while let Some(peer) = queue.pop_front() {
            peer.check_remote()?;
            if seen.insert(peer.name.clone())
                && !peer.optional()
                && Range::parse(&peer.spec).is_ok()
            {
                let existing = tree
                    .resolve(source, &peer.name)
                    .and_then(|loc| tree.inventory.get(&loc));
                if !existing.is_some_and(|node| node.dep_valid(&peer.spec)) {
                    let key = (peer.name.clone(), peer.spec.clone());
                    let manifest = match self.manifests.entry(key) {
                        std::collections::hash_map::Entry::Vacant(v) => v.insert(fetch(&peer)?),
                        std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
                    };
                    let candidate =
                        Node::new(&format!("node_modules/{}", peer.name), manifest.clone())?;
                    queue.extend(candidate.edges_out.into_values().filter(Edge::peer));
                }
            }
            peers.push(peer);
        }
        Ok(peers)
    }
}

//! Port of lib/peer-entry-sets.js. Preserve insertion order through cyclic sets.
use crate::{Edge, Tree};
use indexmap::IndexSet;

impl Tree {
    pub(crate) fn peer_closure<'a>(
        &'a self,
        location: &'a str,
        incoming: bool,
    ) -> IndexSet<&'a str> {
        let mut set = IndexSet::from([location]);
        let mut cursor = 0;
        while cursor < set.len() {
            let node = &self.inventory.nodes[set[cursor]];
            for edge in node.edges_out.values() {
                // A missing peerOptional edge is valid, but cannot
                // contribute a member to the peer group.
                if edge.peer()
                    && let Some(to) = edge.to.as_deref()
                    && self.inventory.get(to).is_some()
                    && self.edge_valid(edge)
                {
                    set.insert(to);
                }
            }
            if incoming {
                for (source, edge) in self.live_incoming(node) {
                    if edge.peer() && self.edge_valid(edge) {
                        set.insert(source.location.as_str());
                    }
                }
            }
            cursor += 1;
        }
        set
    }

    pub fn peer_entry_sets(&self, location: &str) -> Vec<(&Edge, IndexSet<&str>)> {
        let Some(node) = self.inventory.get(location) else {
            return vec![];
        };
        let mut entries = Vec::new();
        for peer in self.peer_closure(&node.location, true) {
            let member = &self.inventory.nodes[peer];
            let mut roots = self.live_incoming(member).filter_map(|(source, edge)| {
                ((!edge.peer() || self.is_top_for_peers(source)) && self.edge_valid(edge))
                    .then_some(edge)
            });
            let Some(mut entry) = roots.next() else {
                continue;
            };
            // All valid entries into one peer share its forward closure.
            // Walk it once and move the set into the last result, avoiding
            // a clone entirely for the common single-entry case.
            let subset = self.peer_closure(peer, false);
            if !subset.contains(location) {
                continue;
            }
            for next in roots {
                entries.push((entry, subset.clone()));
                entry = next;
            }
            entries.push((entry, subset));
        }
        entries
    }
}

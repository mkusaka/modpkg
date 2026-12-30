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
                if let Some(to) = edge
                    .to
                    .as_deref()
                    .filter(|_| edge.peer() && self.edge_valid(edge))
                {
                    set.insert(to);
                }
            }
            if incoming {
                for (from, name) in &node.edges_in {
                    let edge = &self.inventory.nodes[from].edges_out[name];
                    if edge.peer() && self.edge_valid(edge) {
                        set.insert(from);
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
            let incoming = &self.inventory.nodes[peer].edges_in;
            let mut roots = incoming.iter().filter_map(|(from, name)| {
                let source = &self.inventory.nodes[from];
                let edge = &source.edges_out[name];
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

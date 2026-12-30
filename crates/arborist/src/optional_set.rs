//! Boundary walk from lib/optional-set.js.
use crate::Tree;
use indexmap::IndexSet;

impl Tree {
    /// Find nodes to remove after an optional package fails, accounting for
    /// earlier failures in the same install.
    pub fn optional_set(
        &self,
        location: &str,
        inert: &IndexSet<String>,
    ) -> Option<IndexSet<String>> {
        self.inventory.get(location)?;
        let mut set = IndexSet::from([location.to_owned()]);
        let mut cursor = 0;
        while cursor < set.len() {
            let node = &self.inventory.nodes[&set[cursor]];
            for (from, name) in &node.edges_in {
                if !self.inventory.nodes[from].edges_out[name].optional() {
                    set.insert(from.clone());
                }
            }
            cursor += 1;
        }
        // npm ignores incoming edges to the initial failure set. Its
        // members retain their indices until the final compaction.
        let boundary = set.len();
        Some(self.gather_with_boundary(set, boundary, |edge| {
            !inert.contains(&edge.from) && !self.inventory.nodes[&edge.from].inert()
        }))
    }
}

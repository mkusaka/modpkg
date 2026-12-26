//! Dependency closure and pruning from lib/gather-dep-set.js.
use crate::{Edge, Tree};
use indexmap::IndexSet;

impl Tree {
    pub(crate) fn gather_dep_set(
        &self,
        mut deps: IndexSet<String>,
        filter: impl Fn(&Edge) -> bool,
    ) -> IndexSet<String> {
        let mut cursor = 0;
        while cursor < deps.len() {
            let node = &self.inventory.nodes[&deps[cursor]];
            for edge in node.edges_out.values().filter(|edge| filter(edge)) {
                if let Some(to) = &edge.to {
                    deps.insert(to.clone());
                }
            }
            cursor += 1;
        }
        loop {
            let mut changed = false;
            let mut cursor = 0;
            while cursor < deps.len() {
                let node = &self.inventory.nodes[&deps[cursor]];
                if node.edges_in.iter().any(|(from, name)| {
                    !deps.contains(from) && filter(&self.inventory.nodes[from].edges_out[name])
                }) {
                    deps.shift_remove_index(cursor);
                    changed = true;
                } else {
                    cursor += 1;
                }
            }
            if !changed {
                return deps;
            }
        }
    }
}

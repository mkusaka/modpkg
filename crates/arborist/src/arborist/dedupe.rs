//! Ancestor replacement from lib/node.js canDedupe and lib/place-dep.js.
use crate::{Error, Tree};

impl Tree {
    /// Prefer already-installed ancestors when every incoming edge remains
    /// satisfied. Work deepest-first so a successful parent replacement can
    /// discard any remaining private dependency subtree.
    pub fn dedupe(&mut self) -> Result<usize, Error> {
        self.replace_nested(false)
    }

    // A frozen lock may contain an obsolete nested copy shadowing an
    // already locked ancestor. Keep every valid placement during ci.
    pub(super) fn repair_shadowed_edges(&mut self) -> Result<(), Error> {
        self.replace_nested(true).map(|_| ())
    }

    fn replace_nested(&mut self, frozen: bool) -> Result<usize, Error> {
        let initial = self.inventory.iter().len();
        let mut nested: Vec<_> = self
            .inventory
            .iter()
            .filter(|(loc, node)| {
                loc.starts_with("node_modules/")
                    && loc.contains("/node_modules/")
                    && node.target.is_none()
                    && node.package["inBundle"] != true
            })
            .map(|(loc, _)| loc.to_owned())
            .collect();
        nested.sort_by_key(|loc| std::cmp::Reverse(loc.matches('/').count()));
        for loc in nested {
            let Some((parent, _)) = loc.rsplit_once("/node_modules/") else {
                continue;
            };
            let ancestor = parent.rsplit_once("/node_modules/").map_or("", |(p, _)| p);
            let node = &self.inventory.nodes[&loc];
            if frozen
                && !node.edges_in.iter().any(|(from, name)| {
                    let edge = &self.inventory.nodes[from].edges_out[name];
                    !edge.peer() && !self.edge_valid(edge)
                })
            {
                continue;
            }
            let Some(other) = self.resolve(ancestor, &node.name) else {
                continue;
            };
            let replacement = &self.inventory.nodes[&other];
            if replacement.target.is_some()
                || node.package_name() != replacement.package_name()
                || replacement.package["inBundle"] == true
            {
                continue;
            }
            let mut compatible = true;
            for (from, name) in &node.edges_in {
                let mut edge = self.inventory.nodes[from].edges_out[name].clone();
                edge.to = Some(other.clone());
                if !self.edge_valid(&edge) {
                    compatible = false;
                    break;
                }
            }
            if !compatible {
                continue;
            }
            let prefix = format!("{loc}/node_modules/");
            if self.inventory.iter().any(|(_, n)| {
                n.target
                    .as_ref()
                    .is_some_and(|target| target == &loc || target.starts_with(&prefix))
            }) {
                continue;
            }
            let subtree: Vec<_> = self
                .inventory
                .iter()
                .filter(|(key, _)| *key == loc || key.starts_with(&prefix))
                .map(|(key, _)| key.to_owned())
                .collect();
            let removed: Vec<_> = subtree
                .iter()
                .filter_map(|path| self.inventory.delete(path))
                .collect();
            self.resolve_edges();
            if self.apply_overrides().is_err()
                || !frozen
                    && self
                        .inventory
                        .iter()
                        .any(|(_, node)| node.edges_out.values().any(|edge| !self.edge_valid(edge)))
            {
                for old in removed {
                    self.inventory.add(old);
                }
                self.resolve_edges();
                self.apply_overrides()?;
            }
        }
        if !frozen {
            self.prune_extraneous();
        }
        Ok(initial - self.inventory.iter().len())
    }
}

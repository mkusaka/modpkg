//! Ancestor replacement from lib/node.js canDedupe and lib/place-dep.js.
use crate::{Error, Tree};

impl Tree {
    /// Prefer already-installed ancestors when every incoming edge remains
    /// satisfied. Work deepest-first so a successful parent replacement can
    /// discard any remaining private dependency subtree.
    pub fn dedupe(&mut self) -> Result<usize, Error> {
        self.replace_nested(false)
    }

    /// Check whether this nested copy could be removed in favor of an
    /// ancestor. Workspaces and other filesystem children resolve via root.
    pub fn can_dedupe(&self, location: &str, prefer_dedupe: bool, explicit_request: bool) -> bool {
        let Some(node) = self.inventory.get(location) else {
            return false;
        };
        if !self.dedupe_candidate(node) {
            return false;
        }
        if node.edges_in.is_empty() {
            return true;
        }
        let Some(other) = self.dedupe_replacement(node) else {
            return false;
        };
        let replacement = &self.inventory.nodes[&other];
        if prefer_dedupe || explicit_request {
            return true;
        }
        let overridden = node.edges_in.iter().any(|(from, name)| {
            self.inventory.nodes[from].edges_out[name]
                .override_key
                .is_some()
        });
        replacement
            .version
            .as_deref()
            .zip(node.version.as_deref())
            .is_some_and(|(new, old)| {
                new == old
                    || modpkg_node_semver::compare(new, old)
                        .is_ok_and(|cmp| cmp.is_eq() || (!overridden && cmp.is_gt()))
            })
    }

    fn dedupe_candidate(&self, node: &crate::Node) -> bool {
        node.target.is_none()
            && node.package["inBundle"] != true
            && node
                .location
                .rsplit_once("/node_modules/")
                .is_some_and(|(parent, _)| self.inventory.get(parent).is_some())
    }

    fn dedupe_replacement(&self, node: &crate::Node) -> Option<String> {
        let (parent, _) = node.location.rsplit_once("/node_modules/")?;
        let ancestor = parent.rsplit_once("/node_modules/").map_or("", |(p, _)| p);
        let other = self.resolve(ancestor, &node.name)?;
        let replacement = &self.inventory.nodes[&other];
        if replacement.target.is_some()
            || node.package_name() != replacement.package_name()
            || replacement.package["inBundle"] == true
        {
            return None;
        }
        for (from, name) in &node.edges_in {
            let mut edge = self.inventory.nodes[from].edges_out[name].clone();
            edge.to = Some(other.clone());
            if !self.edge_valid(&edge) {
                return None;
            }
        }
        Some(other)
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
            .filter(|(_, node)| self.dedupe_candidate(node))
            .map(|(loc, _)| loc.to_owned())
            .collect();
        nested.sort_by_key(|loc| std::cmp::Reverse(loc.matches('/').count()));
        for loc in nested {
            let node = &self.inventory.nodes[&loc];
            if frozen
                && !node.edges_in.iter().any(|(from, name)| {
                    let edge = &self.inventory.nodes[from].edges_out[name];
                    !edge.peer() && !self.edge_valid(edge)
                })
            {
                continue;
            }
            if self.dedupe_replacement(node).is_none() {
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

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

impl Tree {
    // npm/arborist #325: two consumers placed in the same dependency step
    // can both appear hoistable before their peer edges run. Separate the
    // sets before processing those edges. If the parent also declares the
    // provider, keep the compatible set alongside it under the parent.
    pub(super) fn split_sibling_peers(
        &mut self,
        parent: &str,
        start: usize,
        peers: &mut VecDeque<String>,
        pending: &mut VecDeque<String>,
    ) -> bool {
        use crate::can_place_dep::child_location;
        if peers.len() - start < 2
            || !parent.starts_with("node_modules/")
            || parent.contains("/node_modules/")
            || !self.inventory.nodes[""].package["overrides"].is_null()
        {
            return false;
        }
        let Some(source) = self.inventory.get(parent) else {
            return false;
        };
        let mut groups = HashMap::<&str, Vec<&Edge>>::new();
        for location in peers.iter().skip(start) {
            let Some(consumer) = self.inventory.get(location) else {
                continue;
            };
            if let Some(peer) = consumer.edges_out.values().next() {
                if !peer.optional()
                    && consumer.edges_out.len() == 1
                    && peer.peer()
                    && consumer.edges_in.len() == 1
                    && consumer.edges_in[0].0 == parent
                {
                    groups.entry(&peer.name).or_default().push(peer);
                }
            }
        }
        let mut moves = std::collections::BTreeMap::new();
        for (name, group) in groups {
            let [a, b] = group.as_slice() else { continue };
            if modpkg_node_semver::intersects(&a.spec, &b.spec) != Ok(false) {
                continue;
            }
            let provider = child_location("", name);
            let local = child_location(parent, name);
            if let Some(request) = source.edges_out.get(name) {
                if request.peer() || request.to.as_deref() != Some(&provider) {
                    continue;
                }
                let host = &self.inventory.nodes[&provider];
                if host
                    .edges_in
                    .iter()
                    .any(|(from, _)| from != parent && from != &a.from && from != &b.from)
                    || !host.edges_out.is_empty()
                {
                    continue;
                }
                let (inner, outer) = match (host.dep_valid(&a.spec), host.dep_valid(&b.spec)) {
                    (true, false) => (a, b),
                    (false, true) => (b, a),
                    _ => continue,
                };
                moves.insert(provider, local);
                moves.insert(
                    inner.from.clone(),
                    child_location(parent, &self.inventory.nodes[&inner.from].name),
                );
                moves.insert(
                    outer.from.clone(),
                    child_location("", &self.inventory.nodes[&outer.from].name),
                );
            } else if self.resolve(parent, name).is_none() && a.to.is_none() && b.to.is_none() {
                moves.insert(
                    b.from.clone(),
                    child_location(parent, &self.inventory.nodes[&b.from].name),
                );
            }
        }
        moves.retain(|from, to| from != to);
        if moves.is_empty() {
            return false;
        }
        // Never move a shared, linked or bundled subtree, nor overwrite an
        // existing placement. Ordinary placement will report any conflict.
        for (from, to) in &moves {
            let node = &self.inventory.nodes[from];
            if node.target.is_some()
                || node.package["inBundle"] == true
                || self.inventory.get(to).is_some()
                || self.inventory.iter().any(|(loc, _)| {
                    loc.strip_prefix(from)
                        .is_some_and(|suffix| suffix.starts_with("/node_modules/"))
                })
            {
                return false;
            }
        }
        for loc in peers.iter_mut().chain(pending.iter_mut()) {
            if let Some(to) = moves.get(loc) {
                loc.clone_from(to);
            }
        }
        for (from, to) in moves {
            let mut node = self.inventory.delete(&from).unwrap();
            node.location = to;
            for edge in node.edges_out.values_mut() {
                edge.from.clone_from(&node.location);
            }
            self.inventory.add(node);
        }
        self.resolve_edges();
        true
    }
}

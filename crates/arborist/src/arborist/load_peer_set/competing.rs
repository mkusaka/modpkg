//! Resolve disjoint peer sets across a package and its dependency (#3933).
//! Both consumers must see the same providers: nesting a second provider
//! directly inside a peer consumer would violate the peer contract.
use crate::{Edge, EdgeType, Error, Node, Tree};
use modpkg_node_semver::Range;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

impl Tree {
    fn sole_owner(&self, node: &Node) -> Option<&Node> {
        let [(from, name)] = node.edges_in.as_slice() else {
            return None;
        };
        let owner = self.inventory.get(from)?;
        let edge = owner.edges_out.get(name)?;
        (edge.kind == EdgeType::Prod && self.edge_valid(edge)).then_some(owner)
    }

    pub(super) fn workspace_entry(&self, node: &Node) -> bool {
        let Some(owner) = self.sole_owner(node) else {
            return false;
        };
        owner.is_top()
            && !owner.location.is_empty()
            && self.inventory.nodes[""].edges_out.values().any(|edge| {
                edge.workspace() && edge.spec.strip_prefix("file:") == Some(&owner.location)
            })
    }

    fn competing_peer(&self, edge: &Edge, other: &Node) -> bool {
        if edge.kind != EdgeType::Peer
            || edge.override_key.is_some()
            || self.inventory.nodes[""].edges_out.contains_key(&edge.name)
        {
            return false;
        }
        let Some(request) = other.edges_out.get(&edge.name) else {
            return false;
        };
        request.kind == EdgeType::Peer
            && request.override_key.is_none()
            && request.to == edge.to
            && self.edge_valid(request)
            && modpkg_node_semver::intersects(&edge.spec, &request.spec) == Ok(false)
    }

    // #325: once the root and the parent's private slot both have
    // required peer consumers, a later sibling cannot use a third
    // placement. Keep its invalid edge visible for warning and strict mode.
    pub(super) fn sibling_peer_wins(&self, edge: &Edge, owner: &Node, target: &Node) -> bool {
        if owner.in_node_modules() != Some("")
            || target.in_node_modules() != Some(owner.location.as_str())
            || self.inventory.nodes[""].has_overrides()
            || target.name != target.package_name()
        {
            return false;
        }
        let Some(outer) = self.placement_child("", &edge.name) else {
            return false;
        };
        let sibling = |node: &Node| {
            node.target.is_none()
                && node.edges_out.len() == 1
                && self
                    .sole_owner(node)
                    .is_some_and(|source| source.location == owner.location)
        };
        let anchored = |node: &Node| {
            node.edges_in.iter().any(|(from, name)| {
                let other = &self.inventory.nodes[from];
                let request = &other.edges_out[name];
                sibling(other)
                    && request.kind == EdgeType::Peer
                    && self.edge_valid(request)
                    && other.in_node_modules() == node.in_node_modules()
                    && (node.location == outer.location || self.competing_peer(edge, other))
            })
        };
        outer.target.is_none() && anchored(outer) && anchored(target)
    }

    // A direct project dependency takes precedence over the peer request
    // of its own transitive dependency.
    pub(super) fn project_peer_wins(&self, edge: &Edge) -> bool {
        let Some(child) = self.inventory.get(&edge.from) else {
            return false;
        };
        let Some(owner) = self.sole_owner(child) else {
            return false;
        };
        self.sole_owner(owner)
            .is_some_and(|root| root.location.is_empty())
            && self.competing_peer(edge, owner)
    }

    // npm chooses the child's providers for a workspace-owned package.
    // The resulting lock can be replayed without resolving the group again.
    pub(in crate::arborist) fn workspace_peer_won(&self, edge: &Edge) -> bool {
        if edge.kind != EdgeType::Peer || edge.to.is_none() || self.edge_valid(edge) {
            return false;
        }
        let Some(owner) = self.inventory.get(&edge.from) else {
            return false;
        };
        self.workspace_entry(owner)
            && owner
                .edges_out
                .values()
                .filter(|dep| dep.kind == EdgeType::Prod)
                .filter_map(|e| self.inventory.get(e.to.as_deref()?))
                .any(|child| {
                    self.sole_owner(child)
                        .is_some_and(|p| p.location == owner.location)
                        && self.competing_peer(edge, child)
                })
    }

    pub(in crate::arborist) fn hoist_competing_consumer(
        &mut self,
        loc: &mut String,
        peers: &mut VecDeque<String>,
        pending: &mut super::super::deps_queue::DepsQueue,
    ) -> bool {
        if !loc.contains("/node_modules/")
            || !self.inventory.nodes[""].package["overrides"].is_null()
        {
            return false;
        }
        let child = &self.inventory.nodes[loc.as_str()];
        if child.edges_out.is_empty()
            || !child
                .edges_out
                .values()
                .all(|edge| edge.peer() && self.project_peer_wins(edge))
        {
            return false;
        }
        let root = format!("node_modules/{}", child.name);
        if self.inventory.nodes[""].edges_out.contains_key(&child.name) {
            return false;
        }
        if !self.relocate_peer_set([(loc.clone(), root.clone())].into(), peers, pending) {
            return false;
        }
        *loc = root;
        true
    }
}

struct SiblingPlacement {
    moves: BTreeMap<String, String>,
    optional_provider: Option<String>,
}

impl Tree {
    // A dependency providing a conflicting peer may itself be the entry
    // to a peer group. Nest that entry while it still has a single owner
    // and leave the root free to satisfy the other consumer's peer range.
    fn split_provider(
        &self,
        owner: &Node,
        inner: &str,
        outer: &str,
    ) -> Option<BTreeMap<String, String>> {
        use crate::can_place_dep::child_location;
        let provider = self.inventory.get(inner)?;
        let consumer = self.inventory.get(outer)?;
        let peer = consumer.edges_out.get(&provider.name)?;
        let root = &self.inventory.nodes[""];
        if inner != child_location("", &provider.name)
            || outer != child_location(&owner.location, &consumer.name)
            || root.edges_out.contains_key(&consumer.name)
            || root.edges_out.contains_key(&provider.name)
            || owner.edges_out.get(&provider.name)?.kind != crate::EdgeType::Prod
            || consumer.edges_in.len() != 1
            || consumer.edges_out.len() != 1
            || peer.to.as_deref() != Some(inner)
            || !self.overridden_peer(peer)
            || provider
                .edges_in
                .iter()
                .any(|(from, _)| from != &owner.location && from != outer)
            || provider.edges_out.is_empty()
            || provider
                .edges_out
                .values()
                .any(|e| e.kind != crate::EdgeType::Peer || e.to.is_some())
        {
            return None;
        }
        Some(BTreeMap::from([
            (
                inner.to_owned(),
                child_location(&owner.location, &provider.name),
            ),
            (outer.to_owned(), child_location("", &consumer.name)),
        ]))
    }

    // #loadPeerSet checks the parent's conflicting request even
    // when its provider has no peers of its own. Keep the explicit
    // request private and leave the root free for the consumer's peer.
    fn split_ordinary_provider(
        &self,
        owner: &Node,
        peers: &VecDeque<String>,
        start: usize,
    ) -> Option<SiblingPlacement> {
        use crate::can_place_dep::child_location;
        use crate::EdgeType::{Optional, Prod};

        let root = self.root()?;
        let consumer = self.inventory.get(&peers[start])?;
        let peer = consumer.edges_out.values().find(|edge| edge.peer())?;
        let request = owner.edges_out.get(&peer.name)?;
        let provider = self.inventory.get(request.to.as_deref()?)?;
        let ordinary = |node: &Node| {
            node.target.is_none()
                && node.name == node.package_name()
                && !node.inert()
                && node.errors.is_empty()
                && node.package["inBundle"] != true
        };
        // Unplaced ordinary children will run from the new location.
        // Existing bindings and additional peers require a group walk.
        let pending = |edge: &Edge| {
            matches!(edge.kind, Prod | Optional)
                && edge.to.is_none()
                && Range::parse(&edge.spec).is_ok()
        };
        if self.original.is_some()
            || owner.bundles(&peer.name)
            || !ordinary(owner)
            || !ordinary(provider)
            || !provider.edges_out.values().all(pending)
            || provider.in_node_modules() != Some("")
            || !matches!(request.kind, Prod | Optional)
            || !self.edge_valid(request)
            || root.edges_out.contains_key(&peer.name)
            || modpkg_node_semver::intersects(&request.spec, &peer.spec) != Ok(false)
            || !self.links_in(&provider.location).is_empty()
        {
            return None;
        }
        // All incoming edges must be accounted for by this single
        // placement step. Other ranges belong to the group walk below.
        let mut sources = HashSet::from([owner.location.as_str()]);
        let mut moves = BTreeMap::new();
        let mut optional = true;
        for location in peers.iter().skip(start) {
            let node = self.inventory.get(location)?;
            let sibling = owner.edges_out.get(&node.name)?;
            let edge = node.edges_out.get(&peer.name)?;
            if !sources.insert(location.as_str())
                || !ordinary(node)
                || owner.bundles(&node.name)
                || node.edges_in.len() != 1
                || !node
                    .edges_out
                    .values()
                    .all(|dep| dep.name == peer.name || pending(dep))
                || !edge.peer()
                || edge.spec != peer.spec
                || edge.to != request.to
                || self.edge_valid(edge)
                || !matches!(sibling.kind, Prod | Optional)
                || sibling.to.as_deref() != Some(location.as_str())
                || !self.edge_valid(sibling)
                || root.edges_out.contains_key(&node.name)
                || !self.links_in(location).is_empty()
            {
                return None;
            }
            // A single required consumer makes this provider required
            // even if an optional consumer happened to sort first.
            optional &= edge.optional();
            if node.in_node_modules() == Some(owner.location.as_str()) {
                moves.insert(location.clone(), child_location("", &node.name));
            } else if node.in_node_modules() != Some("") {
                return None;
            }
        }
        if provider.edges_in.len() != sources.len() {
            return None;
        }
        // #8726: no-save still hoists the consumer but leaves its
        // advisory peer invalid unless an explicit edit requests repair.
        if !optional || !self.trust_optional_peers {
            moves.insert(
                provider.location.clone(),
                child_location(&owner.location, &provider.name),
            );
        }
        Some(SiblingPlacement {
            moves,
            optional_provider: optional.then(|| peer.name.clone()),
        })
    }

    // npm/arborist #325: two consumers placed in the same dependency step
    // can both appear hoistable before their peer edges run. Separate the
    // sets before processing those edges. If the parent also declares the
    // provider, keep the compatible set alongside it under the parent.
    pub(in crate::arborist) fn split_sibling_peers(
        &mut self,
        parent: &str,
        start: usize,
        strict: bool,
        group: &mut super::PeerSet,
        peers: &mut VecDeque<String>,
        pending: &mut super::super::deps_queue::DepsQueue,
    ) -> Result<bool, Error> {
        use crate::can_place_dep::child_location;
        if let Some(moves) = group.after_provider.remove(parent) {
            // A later sibling can still resolve the old root provider.
            // Place the private provider before moving that sibling so
            // checkCanPlaceNoCurrent never needs to ignore a valid edge.
            if moves.keys().all(|from| {
                self.inventory.get(from).is_some_and(|node| {
                    node.edges_in.len() == 1
                        && node.edges_out.len() == 1
                        && peers.contains(from)
                })
            }) {
                return Ok(self.relocate_peer_set(moves, peers, pending));
            }
        }
        if peers.len() <= start
            || !parent.starts_with("node_modules/")
            || parent.contains("/node_modules/")
            || self.inventory.nodes[""].has_overrides()
        {
            return Ok(false);
        }
        let Some(source) = self.inventory.get(parent) else {
            return Ok(false);
        };
        if let Some(grouping) = self.split_ordinary_provider(source, peers, start) {
            if strict && grouping.optional_provider.is_none() {
                return Err(Error::new("ERESOLVE", "could not resolve"));
            }
            if !self.relocate_peer_set(grouping.moves, peers, pending) {
                return Ok(false);
            }
            if let Some(name) = grouping.optional_provider.filter(|_| !self.trust_optional_peers) {
                group.displaced.insert(peers[start].clone(), name);
            }
            return Ok(true);
        }
        if peers.len() - start == 1 {
            return Ok(false);
        }
        if peers.len() - start == 2 {
            for (inner, outer) in [(start, start + 1), (start + 1, start)] {
                if let Some(moves) = self.split_provider(source, &peers[inner], &peers[outer]) {
                    if !self.relocate_peer_set(moves, peers, pending) {
                        return Ok(false);
                    }
                    // Place the outer provider first, so its peers constrain
                    // the remaining group while resolving its dependencies.
                    peers.swap(start, outer);
                    return Ok(true);
                }
            }
        }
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
        let mut moves = BTreeMap::new();
        let mut deferred = HashMap::<String, BTreeMap<String, String>>::new();
        for (name, group) in groups {
            // Without a parent request, the first peer group claims
            // the root. A second, disjoint range can be shared by every
            // remaining consumer under the parent, in queue order.
            if group.len() >= 2
                && !source.edges_out.contains_key(name)
                && self.resolve(parent, name).is_none()
                && group.iter().all(|edge| edge.to.is_none())
            {
                let first = group[0].spec.as_str();
                let Some(split) = group.iter().position(|edge| edge.spec != first) else {
                    continue;
                };
                let second = group[split].spec.as_str();
                if modpkg_node_semver::intersects(first, second) == Ok(false)
                    && group[split..].iter().all(|edge| {
                        edge.spec == first
                            || edge.spec == second
                            || modpkg_node_semver::intersects(&edge.spec, second) == Ok(false)
                                && modpkg_node_semver::intersects(&edge.spec, first) == Ok(false)
                    })
                {
                    for edge in &group[split..] {
                        let target = child_location(parent, &self.inventory.nodes[&edge.from].name);
                        if edge.spec == first {
                            let anchor = &self.inventory.nodes[&group[split].from];
                            deferred
                                .entry(child_location(parent, &anchor.name))
                                .or_default()
                                .insert(edge.from.clone(), target);
                        } else {
                            moves.insert(edge.from.clone(), target);
                        }
                    }
                }
                continue;
            }
            if group.len() < 2 || group.len() > 2 && self.original.is_some() {
                continue;
            }
            let provider = child_location("", name);
            let Some(request) = source.edges_out.get(name) else {
                continue;
            };
            if request.peer() || request.to.as_deref() != Some(&provider) {
                continue;
            }
            let host = &self.inventory.nodes[&provider];
            let mut owners = HashSet::from([parent]);
            if !host.edges_out.is_empty()
                || group.iter().any(|edge| {
                    edge.to != request.to || !owners.insert(edge.from.as_str())
                })
                || host.edges_in.len() != group.len() + 1
            {
                continue;
            }
            // The first peer the parent cannot satisfy takes the root.
            // Consumers of the same range follow it, regardless of the
            // position of a compatible sibling in the dependency queue.
            let Some(outer) = group.iter().find(|edge| !host.dep_valid(&edge.spec)) else {
                continue;
            };
            if group.iter().all(|edge| edge.spec == outer.spec)
                || group.iter().any(|edge| {
                    edge.spec != outer.spec
                        && modpkg_node_semver::intersects(&edge.spec, &outer.spec) != Ok(false)
                })
            {
                continue;
            }
            // #loadPeerSet checks each peer against the parent's
            // explicit provider before placement can separate them.
            if strict && self.original.is_none() {
                return Err(Error::new("ERESOLVE", "could not resolve"));
            }
            moves.insert(provider, child_location(parent, name));
            for edge in &group {
                let dest = if edge.spec == outer.spec { "" } else { parent };
                let consumer = &self.inventory.nodes[&edge.from];
                moves.insert(edge.from.clone(), child_location(dest, &consumer.name));
            }
        }
        moves.retain(|from, to| from != to);
        let moved = self.relocate_peer_set(moves, peers, pending);
        if moved {
            group.after_provider.extend(deferred);
        }
        Ok(moved)
    }
}

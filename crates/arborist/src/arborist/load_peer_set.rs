//! Peer-set lookahead from build-ideal-tree.js. Resolve a peer's own peers
//! before hoisting the entry package beyond their deepest compatible ancestor.
mod competing;
use crate::can_place_dep::PeerConstraint;
use crate::{Edge, Error, Node, Tree};
use modpkg_node_semver::Range;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

#[derive(Default)]
pub(super) struct PeerSet {
    manifests: HashMap<(String, String), Value>,
    // Mutable ranges and tags must retain the chosen manifest for this
    // owner's subsequent placement without sharing it with another branch.
    declared_aliases: HashMap<(String, String, String), (Value, Vec<PeerConstraint>)>,
}

impl PeerSet {
    pub(super) fn take(&mut self, edge: &Edge) -> Option<Value> {
        if edge.from.is_empty() {
            return None;
        }
        if edge.peer() {
            return self
                .manifests
                .remove(&(edge.name.clone(), edge.spec.clone()));
        }
        None
    }

    pub(super) fn take_declared_alias(
        &mut self,
        edge: &Edge,
    ) -> Option<(Value, Vec<PeerConstraint>)> {
        if !self.declared_aliases.is_empty()
            && edge.kind == crate::EdgeType::Prod
            && edge.spec.starts_with("npm:")
        {
            return self.declared_aliases.remove(&alias_key(edge));
        }
        None
    }

    pub(super) fn load(
        &mut self,
        tree: &Tree,
        source: &str,
        entry: &Node,
        fetch: &mut impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Vec<PeerConstraint>, Error> {
        let mut peers = Vec::new();
        // A root entry cannot move any deeper. Its peers are processed on
        // the main queue, as are peers requiring ancestry-specific overrides.
        if source.is_empty() || !tree.inventory.nodes[""].package["overrides"].is_null() {
            return Ok(peers);
        }
        let mut queue: VecDeque<_> = PeerConstraint::for_node(entry).collect();
        if queue.is_empty() {
            return Ok(peers);
        }
        let mut seen = HashSet::from([entry.name.clone()]);
        while let Some(request) = queue.pop_front() {
            let peer = &request.edge;
            peer.check_remote(false)?;
            if seen.insert(peer.name.clone())
                && !peer.optional()
                && Range::parse(&peer.spec).is_ok()
            {
                let existing = tree
                    .resolve(source, &peer.name)
                    .and_then(|loc| tree.inventory.get(&loc));
                // The project itself is already fixed. Preserve a potential
                // conflict for placement without fetching a registry stand-in.
                let root = &tree.inventory.nodes[""];
                if !existing.is_some_and(|node| {
                    request.satisfied_by(node)
                        || node.target.as_deref() == Some("")
                            && root
                                .edges_out
                                .get(&node.name)
                                .is_some_and(|edge| super::local::explicit_self_link(root, edge))
                }) {
                    let location = format!("node_modules/{}", peer.name);
                    // A literal semver peer is matched against the provider in
                    // its install slot, not necessarily the registry package
                    // of that name. Before the owner's sorted dependency walk
                    // reaches a sibling alias, look through its declared
                    // registry request. Never share that manifest as a bare
                    // peer candidate across branches.
                    let alias = tree.inventory.nodes[source]
                        .edges_out
                        .get(&peer.name)
                        .filter(|_| peer.from == entry.location)
                        .and_then(|edge| {
                            registry_peer_alias(edge, peer).map(|target| (edge, target))
                        });
                    let declared = if let Some((edge, target)) = alias {
                        let key = alias_key(edge);
                        let manifest = self
                            .declared_aliases
                            .get(&key)
                            .map(|(manifest, _)| manifest.clone())
                            .map_or_else(|| fetch(edge), Ok)?;
                        let candidate = Node::new(&location, manifest.clone())?;
                        if candidate.package_name() == target
                            && candidate.dep_valid(&edge.spec)
                            && request.satisfied_by(&candidate)
                        {
                            self.declared_aliases
                                .entry(key)
                                .or_insert_with(|| (manifest, Vec::new()))
                                .1
                                .push(request.clone());
                            Some(candidate)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let candidate = if let Some(node) = declared {
                        node
                    } else {
                        let key = (peer.name.clone(), peer.spec.clone());
                        let manifest = match self.manifests.entry(key) {
                            std::collections::hash_map::Entry::Vacant(v) => v.insert(fetch(peer)?),
                            std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
                        };
                        Node::new(&location, manifest.clone())?
                    };
                    queue.extend(PeerConstraint::for_node(&candidate));
                }
            }
            peers.push(request);
        }
        Ok(peers)
    }
}

fn alias_key(edge: &Edge) -> (String, String, String) {
    (edge.from.clone(), edge.name.clone(), edge.spec.clone())
}

fn registry_peer_alias(declared: &Edge, peer: &Edge) -> Option<String> {
    use modpkg_npm_package_arg::{resolve, Kind};
    if declared.kind != crate::EdgeType::Prod || !declared.spec.starts_with("npm:") {
        return None;
    }
    let target = resolve(
        Some(&declared.name),
        &declared.spec,
        std::path::Path::new("."),
    )
    .ok()
    .and_then(|spec| spec.sub_spec);
    target
        .filter(|pkg| match pkg.kind {
            Kind::Version => modpkg_node_semver::satisfies(&pkg.raw_spec, &peer.spec),
            Kind::Range => {
                modpkg_node_semver::intersects(pkg.raw_spec.as_str(), peer.spec.as_str())
                    .unwrap_or(false)
            }
            Kind::Tag => true,
            _ => false,
        })
        .and_then(|pkg| pkg.name)
}

impl Tree {
    // A required peer group can constrain a broad selection before its
    // consumer has been processed. Finish these groups before a root
    // consumer with only optional peers or a disjunction chooses a version.
    // Both queues precede ordinary dependencies. Never skip peer validation.
    pub(super) fn order_root_peers(
        &self,
        queue: &mut VecDeque<String>,
        deferred: &mut VecDeque<String>,
    ) {
        let flexible = |node: &Node| {
            let mut required = node
                .edges_out
                .values()
                .filter(|e| e.peer() && !e.optional());
            match required.next() {
                None => true,
                Some(edge) => {
                    required.next().is_none()
                        && edge.spec.contains("||")
                        && Range::parse(&edge.spec).is_ok()
                }
            }
        };
        if queue.iter().all(|loc| flexible(&self.inventory.nodes[loc])) {
            return;
        }
        queue.retain(|loc| {
            let node = &self.inventory.nodes[loc];
            if node.target.is_none() && node.name == node.package_name() && flexible(node) {
                deferred.push_back(loc.clone());
                false
            } else {
                true
            }
        });
    }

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

    // npm/arborist #325: two consumers placed in the same dependency step
    // can both appear hoistable before their peer edges run. Separate the
    // sets before processing those edges. If the parent also declares the
    // provider, keep the compatible set alongside it under the parent.
    pub(super) fn split_sibling_peers(
        &mut self,
        parent: &str,
        start: usize,
        peers: &mut VecDeque<String>,
        pending: &mut super::deps_queue::DepsQueue,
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
        if peers.len() - start == 2 {
            for (inner, outer) in [(start, start + 1), (start + 1, start)] {
                if let Some(moves) = self.split_provider(source, &peers[inner], &peers[outer]) {
                    if !self.relocate_peer_set(moves, peers, pending) {
                        return false;
                    }
                    // Place the outer provider first, so its peers constrain
                    // the remaining group while resolving its dependencies.
                    peers.swap(start, outer);
                    return true;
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
                    // When the first range conflicts it stays at the
                    // root, even if the second also needs an override.
                    (false, _) => (b, a),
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
        self.relocate_peer_set(moves, peers, pending)
    }

    // An incompatible upgrade at the project root can leave a second
    // entry into the old peer set. Nest that complete set beneath its
    // remaining owner, keeping its locked versions and integrity metadata.
    pub(super) fn nest_previous_peers(
        &mut self,
        edge: &Edge,
        replacement: &Node,
        peers: &mut VecDeque<String>,
        pending: &mut super::deps_queue::DepsQueue,
    ) -> bool {
        let Some(location) = edge.to.as_deref() else {
            return false;
        };
        let current = &self.inventory.nodes[location];
        if current.version == replacement.version
            || !current.edges_out.values().any(Edge::peer)
            || !self.inventory.nodes[""].package["overrides"].is_null()
            || !current.edges_in.iter().any(|(from, name)| {
                let request = &self.inventory.nodes[from].edges_out[name];
                request.peer() && !replacement.dep_valid(&request.spec)
            })
        {
            return false;
        }
        let entries = self.peer_entry_sets(location);
        // A closed cycle owned solely by the updated request has no valid
        // external entry once the root range changes. Its internal peer
        // edges still point at each other, so ordinary pruning cannot
        // dislodge the old group before placing the new direct dependency.
        if entries
            .iter()
            .all(|(entry, _)| entry.from.is_empty() && entry.name == edge.name)
        {
            let group = self.peer_closure(location, false);
            if group.len() < 2
                || group.iter().any(|&loc| {
                    let node = &self.inventory.nodes[loc];
                    !loc.starts_with("node_modules/")
                        || loc.contains("/node_modules/")
                        || node.target.is_some()
                        || node.package["inBundle"] == true
                        || node.edges_out.values().any(|e| {
                            !e.peer() || e.to.as_deref().is_none_or(|to| !group.contains(to))
                        })
                        || node.edges_in.iter().any(|(from, name)| {
                            !(group.contains(from.as_str())
                                || from.is_empty() && name == &edge.name)
                        })
                        || self.inventory.iter().any(|(other, dep)| {
                            dep.target.as_deref() == Some(loc)
                                || other
                                    .strip_prefix(loc)
                                    .is_some_and(|suffix| suffix.starts_with("/node_modules/"))
                        })
                })
            {
                return false;
            }
            let retired: Vec<_> = group.into_iter().map(str::to_owned).collect();
            for loc in retired {
                self.inventory.delete(&loc);
            }
            self.resolve_edges();
            return true;
        }
        let [(entry, group)] = entries.as_slice() else {
            return false;
        };
        if entry.kind != crate::EdgeType::Prod
            || !entry.from.starts_with("node_modules/")
            || entry.from.contains("/node_modules/")
            || group.contains(entry.from.as_str())
        {
            return false;
        }
        let mut moves = BTreeMap::new();
        for &member in group {
            let node = &self.inventory.nodes[member];
            if member.contains("/node_modules/")
                || node
                    .edges_out
                    .values()
                    .any(|e| !e.peer() || e.to.as_deref().is_none_or(|to| !group.contains(to)))
                || node.edges_in.iter().any(|(from, name)| {
                    !(group.contains(from.as_str())
                        || from == &entry.from && name == &entry.name
                        || from.is_empty()
                            && (name == &edge.name
                                || !self.edge_valid(&self.inventory.nodes[""].edges_out[name])))
                })
                || self.inventory.nodes[&entry.from]
                    .edges_out
                    .get(&node.name)
                    .is_some_and(Edge::peer)
            {
                return false;
            }
            moves.insert(
                member.to_owned(),
                crate::can_place_dep::child_location(&entry.from, &node.name),
            );
        }
        self.relocate_peer_set(moves, peers, pending)
    }

    fn relocate_peer_set(
        &mut self,
        moves: BTreeMap<String, String>,
        peers: &mut VecDeque<String>,
        pending: &mut super::deps_queue::DepsQueue,
    ) -> bool {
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
        pending.relocate(&moves);
        for loc in peers.iter_mut() {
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

impl Tree {
    // A required peer may belong to a complete peer set nested beneath a
    // production dependency. Walk backwards only within that same physical
    // level, stopping at the dependency explicitly selected by its owner.
    fn nested_peer_entry<'a>(&'a self, owner: &Node, consumer: &'a Node) -> bool {
        use crate::EdgeType::{Peer, Prod};
        let mut current = consumer;
        let mut seen = HashSet::new();
        while seen.insert(current.location.as_str()) {
            if current.target.is_some()
                || current.name != current.package_name()
                || current.package["inBundle"] == true
                || current.location
                    != crate::can_place_dep::child_location(&owner.location, &current.name)
                || current.package.get("resolved").is_some_and(|url| {
                    !url.as_str()
                        .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"))
                })
            {
                return false;
            }
            let [(from, key)] = current.edges_in.as_slice() else {
                return false;
            };
            let parent = &self.inventory.nodes[from];
            let edge = &parent.edges_out[key];
            if edge.override_key.is_some()
                || Range::parse(&edge.spec).is_err()
                || !self.edge_valid(edge)
            {
                return false;
            }
            if from == &owner.location {
                return edge.kind == Prod;
            }
            if edge.kind != Peer {
                return false;
            }
            current = parent;
        }
        false
    }

    // An explicit sibling dependency can win over a conflicting peer from
    // the same transitive branch. Root and workspace declarations never
    // qualify, and the peer edge stays invalid for graph diagnostics.
    pub(super) fn overridden_peer(&self, edge: &Edge) -> bool {
        if edge.kind != crate::EdgeType::Peer || edge.override_key.is_some() {
            return false;
        }
        let Some((parent, _)) = edge.from.rsplit_once("/node_modules/") else {
            return self.project_peer_wins(edge);
        };
        if !parent.starts_with("node_modules/") {
            return false;
        }
        let Some(target) = edge.to.as_deref().and_then(|loc| self.inventory.get(loc)) else {
            return false;
        };
        let Some(owner) = self.inventory.get(parent) else {
            return false;
        };
        let Some(consumer) = self.inventory.get(&edge.from) else {
            return false;
        };
        let Some(declared) = owner.edges_out.get(&edge.name) else {
            return false;
        };
        if target.target.is_some() || consumer.target.is_some() || target.dep_valid(&edge.spec) {
            return false;
        }
        let direct = owner.edges_out.get(&consumer.name).is_some_and(|e| {
            e.kind == crate::EdgeType::Prod
                && e.to.as_deref() == Some(&consumer.location)
                && self.edge_valid(e)
        });
        if !(direct
            || declared.kind == crate::EdgeType::Prod
                && declared.override_key.is_none()
                && target.name == target.package_name()
                && self.inventory.nodes[""].package["overrides"].is_null()
                && self.nested_peer_entry(owner, consumer))
        {
            return false;
        }
        // If the owner itself has a valid peer request, its child cannot
        // shadow that provider. Honor the nearest explicit dependency.
        let provider = if declared.peer() && self.edge_valid(declared) {
            let Some(ancestor) = self.deepest_nesting_target(parent, &edge.name) else {
                return false;
            };
            let Some(explicit) = ancestor.edges_out.get(&edge.name) else {
                return false;
            };
            explicit
        } else {
            declared
        };
        provider.kind == crate::EdgeType::Prod
            && provider.to.as_deref() == Some(&target.location)
            && self.edge_valid(provider)
            && modpkg_node_semver::intersects(&provider.spec, &edge.spec) == Ok(false)
    }

    // Force only settles a semver disagreement between direct project
    // dependencies. It cannot satisfy a missing peer or change the source,
    // package identity, or range requested by the project.
    pub(crate) fn project_peer_conflict(
        &self,
        consumer: &Node,
        peer: &Edge,
        provider: &Node,
    ) -> bool {
        use crate::EdgeType::{Dev, Optional, Peer, PeerOptional, Prod};
        let root = &self.inventory.nodes[""];
        let direct = |node: &Node| {
            node.target.is_none()
                && node.name == node.package_name()
                && node.location == crate::can_place_dep::child_location("", &node.name)
                && node.package.get("resolved").is_none_or(|url| {
                    url.as_str()
                        .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"))
                })
                && root.edges_out.get(&node.name).is_some_and(|request| {
                    // A present peerOptional can conflict with a direct
                    // optional dependency even though absence is allowed.
                    (matches!(request.kind, Prod | Dev | Peer)
                        || peer.kind == PeerOptional && request.kind == Optional)
                        && request.override_key.is_none()
                        && Range::parse(&request.spec).is_ok()
                        && node.dep_valid(&request.spec)
                })
        };
        peer.peer()
            && peer.override_key.is_none()
            && peer.name == provider.name
            && peer.from == consumer.location
            && direct(consumer)
            && direct(provider)
            && modpkg_node_semver::intersects(&root.edges_out[&peer.name].spec, &peer.spec)
                == Ok(false)
    }

    // Backtrack only satisfied mandatory peer edges to a project prod/dev
    // request. A cycle without a root entry is never sufficient. On the
    // provider side the winning request must actually exclude the losing
    // peer's range, otherwise placement should try refining the candidate.
    fn project_peer_path(&self, start: &str, conflict: Option<&Edge>) -> bool {
        use crate::EdgeType::{Dev, Peer, Prod};
        let mut seen = HashSet::new();
        let mut queue = vec![start];
        while let Some(location) = queue.pop() {
            if !seen.insert(location) || location.is_empty() {
                continue;
            }
            let node = &self.inventory.nodes[location];
            if node.target.is_some()
                || node.name != node.package_name()
                || node.location != crate::can_place_dep::child_location("", &node.name)
                || node.package["inBundle"] == true
                || node.package.get("resolved").is_some_and(|url| {
                    !url.as_str()
                        .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"))
                })
            {
                continue;
            }
            for (source, key) in &node.edges_in {
                let edge = &self.inventory.nodes[source].edges_out[key];
                if edge.override_key.is_some()
                    || Range::parse(&edge.spec).is_err()
                    || !self.edge_valid(edge)
                    || location == start
                        && conflict.is_some_and(|peer| {
                            modpkg_node_semver::intersects(&edge.spec, &peer.spec) != Ok(false)
                        })
                {
                    continue;
                }
                if source.is_empty() && matches!(edge.kind, Prod | Dev) {
                    return true;
                }
                if edge.kind == Peer && !source.is_empty() {
                    queue.push(source.as_str());
                }
            }
        }
        false
    }

    // During lookahead the start is the source of the pending peer group.
    // Recheck with the actual consumer after placement before accepting it.
    pub(crate) fn forced_peer_group(&self, start: &str, peer: &Edge, provider: &Node) -> bool {
        let root = &self.inventory.nodes[""];
        if peer.kind != crate::EdgeType::Peer
            || peer.override_key.is_some()
            || peer.name != provider.name
            || !root.package["overrides"].is_null()
            || provider.dep_valid(&peer.spec)
            || Range::parse(&peer.spec).is_err()
        {
            return false;
        }
        let self_link = provider.target.as_deref() == Some("")
            && provider.package_name() == root.package_name()
            && provider.version == root.version
            && root.version.is_some()
            && root.edges_out.get(&provider.name).is_some_and(|request| {
                request.override_key.is_none()
                    && request.to.as_deref() == Some(&provider.location)
                    && super::local::explicit_self_link(root, request)
            });
        (self_link || self.project_peer_path(&provider.location, Some(peer)))
            && self.project_peer_path(start, None)
    }

    // When a virtual peer set circles back to its owner and another root
    // consumer explicitly needs an incompatible provider, finish that
    // consumer first. The ordinary queue will revisit the deferred edge.
    pub(super) fn competing_peer_cycle(
        &self,
        edge: &Edge,
        constraints: &[PeerConstraint],
        pending: &VecDeque<String>,
    ) -> bool {
        let root = &self.inventory.nodes[""];
        let owner = &self.inventory.nodes[&edge.from];
        let direct = |node: &Node| {
            root.edges_out.get(&node.name).is_some_and(|request| {
                request.to.as_deref() == Some(&node.location)
                    && self.project_peer_path(&node.location, None)
            })
        };
        edge.to.is_none()
            && !pending.is_empty()
            && root.package["overrides"].is_null()
            && constraints.iter().any(|peer| {
                peer.edge.kind == crate::EdgeType::Peer
                    && peer.edge.name == owner.name
                    && peer.satisfied_by(owner)
            })
            && direct(owner)
            && pending.iter().any(|loc| {
                self.inventory.get(loc).is_some_and(|next| {
                    next.edges_out.get(&edge.name).is_some_and(|other| {
                        other.kind == crate::EdgeType::Peer
                            && other.override_key.is_none()
                            && modpkg_node_semver::intersects(&other.spec, &edge.spec) == Ok(false)
                            && direct(next)
                    })
                })
            })
    }

    pub(super) fn project_peer_override(&self, edge: &Edge) -> bool {
        edge.peer()
            && edge
                .to
                .as_deref()
                .and_then(|to| self.inventory.get(to))
                .is_some_and(|provider| {
                    self.project_peer_conflict(&self.inventory.nodes[&edge.from], edge, provider)
                        || !self.edge_valid(edge)
                            && self.forced_peer_group(&edge.from, edge, provider)
                })
    }

    pub fn peer_overrides(&self) -> impl Iterator<Item = &Edge> {
        self.inventory
            .iter()
            .flat_map(|(_, n)| n.edges_out.values())
            .filter(|edge| self.overridden_peer(edge) || self.project_peer_override(edge))
            .chain(self.peer_replacements.iter())
    }
}

impl crate::Arborist {
    pub(super) fn check_peer_override(&self, tree: &Tree, edge: &Edge) -> Result<bool, Error> {
        if tree.workspace_peer_won(edge) || self.force_peer_deps && tree.project_peer_override(edge)
        {
            return Ok(true);
        }
        if !tree.overridden_peer(edge) {
            return Ok(false);
        }
        if self.strict_peer_deps {
            return Err(Error::new(
                "ERESOLVE",
                format!(
                    "Cannot resolve peer {}@{} from {}",
                    edge.name, edge.spec, edge.from
                ),
            ));
        }
        Ok(true)
    }
}

// A narrower peer can reuse a fresh provider's ordinary dependency graph
// when every previous declaration survives. Newly added requests go back
// through the normal queue once the peer group has been revalidated.
fn preserves_dependencies(old: &Node, new: &Node) -> bool {
    let regular = |edge: &Edge| edge.prod() && Range::parse(&edge.spec).is_ok();
    !old.edges_out.is_empty()
        && old.name == old.package_name()
        && old.package["bundleDependencies"].is_null()
        && old.package["bundledDependencies"].is_null()
        && new.edges_out.values().all(regular)
        && old.edges_out.values().all(|edge| {
            edge.kind == crate::EdgeType::Prod
                && new
                    .edges_out
                    .get(&edge.name)
                    .is_some_and(|next| next.spec == edge.spec)
        })
}

// A later consumer can narrow a provider's range after its plugin
// has placed a peer edge back to it. Only retire dependencies owned
// exclusively by this provider. Shared nodes remain in the inventory.
fn private_plugin(tree: &Tree, old: &Node, new: &Node) -> Option<indexmap::IndexSet<String>> {
    if tree.original.is_some()
        || old.name != old.package_name()
        || new.edges_out.values().any(Edge::peer)
        || old.edges_out.values().any(Edge::peer)
    {
        return None;
    }
    let mut plugins = old.edges_out.values().filter_map(|child| {
        let location = child.to.as_deref()?;
        let plugin = tree.inventory.get(location)?;
        let back = plugin.edges_out.get(&old.name)?;
        let replacement = new.edges_out.get(&child.name)?;
        (child.kind == crate::EdgeType::Prod
            && replacement.kind == crate::EdgeType::Prod
            && tree.edge_valid(child)
            && Range::parse(&replacement.spec).is_ok()
            && !plugin.dep_valid(&replacement.spec)
            && !location.contains("/node_modules/")
            && plugin.edges_in.len() == 1
            && plugin.edges_in[0].0 == old.location
            && back.kind == crate::EdgeType::Peer
            && back.to.as_deref() == Some(old.location.as_str())
            && tree.edge_valid(back)
            && !new.dep_valid(&back.spec))
        .then_some(location)
    });
    let plugin = plugins.next()?;
    if plugins.next().is_some() {
        return None;
    }
    let children = old
        .edges_out
        .values()
        .filter_map(|e| e.to.clone())
        .collect();
    let private = tree.gather_dep_set(children, |e| {
        e.from != old.location && e.to.as_deref() != Some(old.location.as_str())
    });
    if !private.contains(plugin) {
        return None;
    }
    for (loc, node) in tree.inventory.iter() {
        if private.contains(loc) {
            if node.is_top()
                || node.target.is_some()
                || node.name != node.package_name()
                || node.package["inBundle"] == true
                || node.package["resolved"]
                    .as_str()
                    .is_some_and(|url| !url.starts_with("https://") && !url.starts_with("http://"))
                || !super::bundles::names(&node.package).ok()?.is_empty()
            {
                return None;
            }
        } else if loc.match_indices("/node_modules/").any(|(i, _)| {
            let parent = &loc[..i];
            parent == old.location || private.contains(parent)
        }) {
            // Do not leave a retained nested dependency without its parent.
            return None;
        }
    }
    Some(private)
}

impl PeerSet {
    // #3933: a child can narrow peers that its parent already requested.
    // Consider the candidate versions together: replacing one at a time
    // can reject a compatible set because the outgoing providers still
    // have peer constraints on one another.
    pub(super) fn refine_group(
        &self,
        tree: &mut Tree,
        from: &str,
        dep: &Node,
        strict: bool,
        pending: &mut super::deps_queue::DepsQueue,
    ) -> Result<bool, Error> {
        if from.is_empty()
            || dep.edges_out.is_empty()
            || self.manifests.is_empty()
            || !tree.inventory.nodes[""].package["overrides"].is_null()
        {
            return Ok(false);
        }
        let owner = &tree.inventory.nodes[from];
        let workspace = !strict && tree.workspace_entry(owner);
        let mut replacements = BTreeMap::new();
        for edge in dep.edges_out.values().filter(|e| e.peer() && !e.optional()) {
            let Some(parent) = owner.edges_out.get(&edge.name).filter(|e| e.peer()) else {
                continue;
            };
            let Some(location) = parent.to.as_deref() else {
                continue;
            };
            let current = &tree.inventory.nodes[location];
            if dep.accepts_peer(edge, current) {
                continue;
            }
            let Some(pkg) = self.manifests.get(&(edge.name.clone(), edge.spec.clone())) else {
                return Ok(false);
            };
            let candidate = Node::new(location, pkg.clone())?;
            if location.contains("/node_modules/")
                || current.target.is_some()
                || current.package["inBundle"] == true
                || candidate.package_name() != current.package_name()
                || !candidate.dep_valid(&edge.spec)
                || !candidate.dep_valid(&parent.spec)
                    && !(workspace
                        && modpkg_node_semver::intersects(&parent.spec, &edge.spec) == Ok(false))
                || !super::bundles::names(pkg)?.is_empty()
            {
                return Ok(false);
            }
            replacements.insert(location.to_owned(), candidate);
        }
        if replacements.is_empty() {
            return Ok(false);
        }
        let mut warnings = Vec::new();
        let mut retire = None;
        for (loc, new) in &replacements {
            let old = &tree.inventory.nodes[loc];
            if replacements.len() == 1 {
                retire = private_plugin(tree, old, new);
            }
            let preserve = replacements.len() == 1
                && tree.original.is_none()
                && tree.links_in(loc).is_empty()
                && preserves_dependencies(old, new);
            if retire.is_none()
                && (!preserve && old.edges_out.values().any(|e| !e.peer())
                    || tree.inventory.iter().any(|(k, _)| {
                        k.strip_prefix(loc)
                            .is_some_and(|s| s.starts_with("/node_modules/"))
                    }))
            {
                return Ok(false);
            }
            for (from, name) in &old.edges_in {
                if retire
                    .as_ref()
                    .is_some_and(|private| private.contains(from))
                {
                    continue;
                }
                let request = &tree.inventory.nodes[from].edges_out[name];
                if new.dep_valid(&request.spec) {
                    continue;
                }
                if !replacements.contains_key(from)
                    && !(workspace && from == &owner.location && request.peer())
                {
                    return Ok(false);
                }
                warnings.push(request.clone());
            }
            if retire.is_some() || preserve {
                continue;
            }
            for request in new.edges_out.values() {
                let key = crate::can_place_dep::child_location("", &request.name);
                if !request.peer()
                    || !replacements
                        .get(&key)
                        .or_else(|| tree.inventory.get(&key))
                        .is_some_and(|provider| provider.dep_valid(&request.spec))
                {
                    return Ok(false);
                }
            }
        }
        if let Some(private) = retire {
            for location in private {
                tree.inventory.delete(&location);
            }
        }
        for node in replacements.into_values() {
            if node.edges_out.values().any(|edge| !edge.peer()) {
                pending.push(node.location.clone());
            }
            tree.inventory.add(node);
        }
        tree.peer_replacements.extend(warnings);
        tree.resolve_edges();
        Ok(true)
    }
}

impl Tree {
    // npm/cli #9249: search existing providers before fetching a fresh peer.
    // Move only independent leaves. Check both destinations and all owners
    // before changing either index, so a rejected move leaves the graph intact.
    pub(super) fn promote_optional_peer(&mut self, peer: &Edge) -> Option<()> {
        use crate::EdgeType::Prod;
        let root = self.root()?;
        let slot = format!("node_modules/{}", peer.name);
        let top = |loc: &str| loc.starts_with("node_modules/") && !loc.contains("/node_modules/");
        if peer.to.as_deref() != Some(slot.as_str())
            || !top(&peer.from)
            || root.edges_out.contains_key(&peer.name)
            || !root.package["overrides"].is_null()
            || Range::parse(&peer.spec).is_err()
        {
            return None;
        }
        let plain = |node: &Node| {
            node.target.is_none()
                && !node.inert()
                && node.errors.is_empty()
                && node.package["inBundle"] != true
                && node.override_context.is_none()
        };
        let leaf = |node: &Node| {
            plain(node)
                && node.name == peer.name
                && node.package_name() == peer.name
                && node.edges_out.is_empty()
                && !node.requested_optional_peer
        };
        let old = self.inventory.get(&slot)?;
        if !leaf(old) || !plain(self.inventory.get(&peer.from)?) {
            return None;
        }
        let mut owner = None;
        for (from, name) in &old.edges_in {
            if from == &peer.from {
                continue;
            }
            let source = self.inventory.get(from)?;
            let request = source.edges_out.get(name)?;
            if !top(from)
                || !plain(source)
                || request.kind != Prod
                || Range::parse(&request.spec).is_err()
            {
                return None;
            }
            // An invalid ordinary request may still be waiting on the queue.
            if self.edge_valid(request) && owner.replace(request).is_some() {
                return None;
            }
        }
        let owner = owner?;
        let dest = format!("{}/{slot}", owner.from);
        if self.inventory.get(&dest).is_some() {
            return None;
        }
        let (nested, _) = self.inventory.iter().find(|(_, node)| {
            let [(from, name)] = node.edges_in.as_slice() else {
                return false;
            };
            if !leaf(node)
                || !top(from)
                || node.location != format!("{from}/{slot}")
                || !self.satisfied_by(peer, node)
                || self.satisfied_by(owner, node)
            {
                return false;
            }
            let source = &self.inventory.nodes[from];
            let request = &source.edges_out[name];
            plain(source)
                && request.kind == Prod
                && self.edge_valid(request)
                && Range::parse(&request.spec).is_ok()
        })?;
        for loc in [slot.as_str(), nested, dest.as_str()] {
            let prefix = format!("{loc}/node_modules/");
            for (path, node) in self.inventory.iter() {
                if path.starts_with(&prefix) || node.target.as_deref() == Some(loc) {
                    return None;
                }
            }
        }
        // Both leaves have already been resolved and have no outgoing work.
        let nested = nested.to_owned();
        let mut prior = self.inventory.delete(&slot).unwrap();
        let mut winner = self.inventory.delete(&nested).unwrap();
        prior.location = dest;
        winner.location = slot;
        self.inventory.add(prior);
        self.inventory.add(winner);
        self.resolve_edges();
        Some(())
    }
}

#[cfg(test)]
#[test]
fn optional_peer_promotes_provider_in_accept_range_only() {
    use crate::{Arborist, EdgeType, Shrinkwrap};
    use serde_json::json;

    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion": 3,
        "packages": {
            "": {"dependencies":{"a":"1","b":"1","plugin":"1"}},
            "node_modules/a": {"version":"1.0.0","dependencies":{"util":"^1"}},
            "node_modules/b": {"version":"1.0.0","dependencies":{"util":"^2"}},
            "node_modules/plugin": {
                "version":"1.0.0",
                "peerDependencies":{"util":"^3"},
                "peerDependenciesMeta":{"util":{"optional":true}},
                "acceptDependencies":{"util":"^2"}
            },
            "node_modules/util": {"version":"1.0.0"},
            "node_modules/b/node_modules/util": {"version":"2.0.0"}
        }
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let plugin = tree.inventory.get("node_modules/plugin").unwrap();
    let peer = plugin.edges_out["util"].clone();
    let a = tree.inventory.get("node_modules/a").unwrap();
    let nested = "node_modules/b/node_modules/util";
    let candidate = tree.inventory.get(nested).unwrap();
    assert_eq!(peer.kind, EdgeType::PeerOptional);
    assert!(!tree.edge_valid(&peer));
    assert!(!candidate.dep_valid(&peer.spec));
    assert!(tree.satisfied_by(&peer, candidate));
    assert!(!tree.satisfied_by(&a.edges_out["util"], candidate));

    tree.promote_optional_peer(&peer).unwrap();
    assert!(tree.inventory.get(nested).is_none());
    for (source, path, version) in [
        (
            "node_modules/a",
            "node_modules/a/node_modules/util",
            "1.0.0",
        ),
        ("node_modules/b", "node_modules/util", "2.0.0"),
        ("node_modules/plugin", "node_modules/util", "2.0.0"),
    ] {
        let node = tree.inventory.get(source).unwrap();
        let edge = &node.edges_out["util"];
        assert!(tree.edge_valid(edge));
        assert_eq!(edge.to.as_deref(), Some(path));
        assert_eq!(tree.inventory.get(path).unwrap().version(), version);
    }
}

#[cfg(test)]
mod refinement_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ordinary_children_must_survive_peer_refinement() {
        let provider = |pkg| Node::new("node_modules/provider", pkg).unwrap();
        let prior = provider(json!({"dependencies":{"shared":"1"}}));
        let expanded = provider(json!({"dependencies":{"shared":"1","extra":"2"}}));
        assert!(preserves_dependencies(&prior, &expanded));
        for changed in [
            json!({"dependencies":{"shared":"2"}}),
            json!({"dependencies":{"extra":"2"}}),
            json!({"optionalDependencies":{"shared":"1"}}),
            json!({"dependencies":{"shared":"1","extra":"file:vendor"}}),
            json!({"dependencies":{"shared":"1"},"peerDependencies":{"extra":"*"}}),
        ] {
            assert!(!preserves_dependencies(&prior, &provider(changed)));
        }
    }
}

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
    depth_limited: bool,
    manifests: HashMap<(String, String), Value>,
    displaced: HashMap<String, String>,
    after_provider: HashMap<String, BTreeMap<String, String>>,
    outer_entries: HashSet<String>,
}

impl PeerSet {
    pub(super) fn for_strategy(strategy: crate::InstallStrategy) -> Self {
        Self {
            depth_limited: matches!(
                strategy,
                crate::InstallStrategy::Nested | crate::InstallStrategy::Shallow
            ),
            ..Self::default()
        }
    }

    // #loadPeerSet resolves a peer's own constraints recursively. Carry
    // priority down the outer branch until all its providers are placed.
    pub(super) fn advance_outer(
        &mut self,
        from: &str,
        queue: &VecDeque<String>,
        start: usize,
    ) -> bool {
        if !self.outer_entries.remove(from) {
            return false;
        }
        if start > 0 {
            self.outer_entries.extend(
                queue
                    .iter()
                    .skip(start)
                    .filter(|slot| !slot.contains("/node_modules/"))
                    .cloned(),
            );
        }
        true
    }

    // An optional peer that conflicted with a real sibling must
    // still be resolved after moving that sibling out of its way.
    pub(super) fn take_displaced(&mut self, edge: &Edge) -> bool {
        edge.kind == crate::EdgeType::PeerOptional
            && edge.to.is_none()
            && self.displaced.remove(&edge.from).as_ref() == Some(&edge.name)
    }

    // #fetchManifest keeps successful requests for the whole ideal tree.
    // Separate private peer groups can need the same provider even after
    // its first placement. Keep the original manifest free of node state.
    pub(super) fn cached_manifest(&self, edge: &Edge) -> Option<Value> {
        if !edge.peer() || edge.from.is_empty() {
            return None;
        }
        self.manifests
            .get(&(edge.name.clone(), edge.spec.clone()))
            .cloned()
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
        if source.is_empty() || tree.inventory.nodes[""].has_overrides() {
            return Ok(peers);
        }
        // #loadPeerSet finishes a peer's own group before visiting the
        // next sibling. Reverse only the new batch for the LIFO walk.
        let push_peers = |node: &Node, stack: &mut Vec<PeerConstraint>| {
            let start = stack.len();
            stack.extend(PeerConstraint::for_node(node));
            let batch = &mut stack[start..];
            batch.sort_by(|a, b| super::deps_queue::compare_paths(&a.edge.name, &b.edge.name));
            batch.reverse();
        };
        let mut stack = Vec::new();
        push_peers(entry, &mut stack);
        if stack.is_empty() {
            return Ok(peers);
        }
        let mut seen = HashSet::from([entry.name.clone()]);
        while let Some(mut request) = stack.pop() {
            let peer = &request.edge;
            peer.check_remote(false)?;
            // Skipping a missing optional peer must not suppress a later
            // required request for the same name.
            // A private pin elsewhere in the lock cannot replace a
            // provider visible from this source.
            if !seen.contains(&peer.name) && needs_peer_lookahead(peer) {
                let existing = tree
                    .resolve(source, &peer.name)
                    .and_then(|loc| tree.inventory.get(&loc));
                // #loadPeerSet checks the source's real provider when
                // there is no parent edge. A conflicting installed peer
                // makes its own peer group relevant before placement.
                // Keep locked, advisory and no-save requests on the main
                // queue, where their existing fallback rules apply.
                let owner = &tree.inventory.nodes[source];
                if peer.optional()
                    && (tree.original.is_some()
                        || tree.trust_optional_peers
                            && Self::project_request(tree, owner, entry, peer).is_none()
                        || owner.edges_out.contains_key(&peer.name)
                        || existing.is_none_or(|node| request.satisfied_by(node)))
                {
                    peers.push(request);
                    continue;
                }
                seen.insert(peer.name.clone());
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
                    let key = (peer.name.clone(), peer.spec.clone());
                    // #loadPeerSet can see a missing provider before the
                    // optional consumer even has a location. Defer to its
                    // own queue for the final failure boundary.
                    let defer_failure = |err: &Error| {
                        // A depth-limited install can fail privately even
                        // with a conflicting direct pin at the root.
                        let private = match existing {
                            None => !root.edges_out.contains_key(&peer.name),
                            Some(node) => {
                                self.depth_limited
                                    && entry.edges_out.get(&peer.name) == Some(peer)
                                    && tree.independent_project_pin(&peer.name, node)
                            }
                        };
                        if !private || owner.edges_out.contains_key(&peer.name) {
                            return false;
                        }
                        // A failed advisory can leave an inert sibling
                        // even when the plugin itself is required.
                        if peer.optional() {
                            return existing.is_some()
                                && tree.original.is_none()
                                && matches!(err.code, "ETARGET" | "E404");
                        }
                        // The failing request may belong to a peer of a
                        // peer. Recheck its real consumer after placement.
                        owner
                            .edges_out
                            .get(&entry.name)
                            .is_some_and(|edge| tree.optional_failure_candidate(edge))
                    };
                    let manifest = match self.manifests.entry(key) {
                        std::collections::hash_map::Entry::Vacant(v) => match fetch(peer) {
                            Ok(pkg) => v.insert(pkg),
                            Err(err)
                                if err.optional_resolution_failure() && defer_failure(&err) =>
                            {
                                peers.push(request);
                                continue;
                            }
                            Err(err) => return Err(err),
                        },
                        std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
                    };
                    let candidate =
                        Node::new(&format!("node_modules/{}", peer.name), manifest.clone())?;
                    // A missing optional project peer is valid, but a
                    // required transitive peer cannot occupy that slot
                    // unless the selected manifest satisfies both edges.
                    request.blocked_at_root = !peer.optional()
                        && root.placement_edge(&peer.name).is_some_and(|pin| {
                            pin.kind == crate::EdgeType::PeerOptional
                                && pin.to.is_none()
                                && !tree.satisfied_by(pin, &candidate)
                        });
                    push_peers(&candidate, &mut stack);
                }
            }
            peers.push(request);
        }
        Ok(peers)
    }
}

impl Tree {
    // #8726: only a direct advisory on a fresh, editable tree can
    // displace an already valid transitive group in PlaceDep.
    pub(crate) fn repair_direct_advisory(&self, edge: &Edge, source: &Node) -> bool {
        edge.kind == crate::EdgeType::PeerOptional
            && self.original.is_none()
            && !self.trust_optional_peers
            && source
                .edges_in
                .first()
                .is_some_and(|(from, _)| from.is_empty())
    }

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
            || self.inventory.nodes[""].has_overrides()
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
        if !edge.peer() || edge.override_key.is_some() {
            return false;
        }
        if edge.kind == crate::EdgeType::Peer && self.project_advisory_conflict(edge) {
            return true;
        }
        // A mandatory parent peer constrains its child even in a
        // depth-limited tree. --no-save skips advisory repairs only.
        if self.project_peer_wins(edge) {
            return !edge.optional() || !self.trust_optional_peers;
        }
        let Some((parent, _)) = edge.from.rsplit_once("/node_modules/") else {
            return false;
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
        if target.target.is_some() || consumer.target.is_some() || target.dep_valid(&edge.spec) {
            return false;
        }
        let kind = owner
            .edges_out
            .get(&consumer.name)
            .filter(|e| e.to.as_deref() == Some(&consumer.location) && self.edge_valid(e))
            .map(|e| e.kind);
        let direct = kind == Some(crate::EdgeType::Prod);
        let optional = kind == Some(crate::EdgeType::Optional);
        if edge.optional() {
            if !(direct || optional) || self.trust_optional_peers || self.edge_valid(edge) {
                return false;
            }
            // A required sibling can install a previously absent provider
            // after this optional peer was first visited (#8726).
            if self.sibling_peer_wins(edge, owner, target) {
                return true;
            }
            // Depth-limited installs and their lock replays retain the
            // direct pin, subject to the usual strict check.
            return owner.edges_out.get(&edge.name).is_some_and(|pin| {
                pin.kind == crate::EdgeType::Prod
                    && pin.to == edge.to
                    && self.edge_valid(pin)
                    && target.in_node_modules() == Some(parent)
                    && modpkg_node_semver::intersects(&pin.spec, &edge.spec) == Ok(false)
            });
        }
        let Some(declared) = owner.edges_out.get(&edge.name) else {
            return (direct || optional) && self.sibling_peer_wins(edge, owner, target);
        };
        if optional || direct && declared.kind == crate::EdgeType::Optional {
            return self.sibling_peer_wins(edge, owner, target);
        }
        if !(direct
            || declared.kind == crate::EdgeType::Prod
                && declared.override_key.is_none()
                && target.name == target.package_name()
                && !self.inventory.nodes[""].has_overrides()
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
            && (modpkg_node_semver::intersects(&provider.spec, &edge.spec) == Ok(false)
                || direct && self.sibling_peer_wins(edge, owner, target))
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
            || root.has_overrides()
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
            && !root.has_overrides()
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
                        || !self.trust_optional_peers && self.shared_child_provider(edge)
                        || !self.edge_valid(edge)
                            && self.forced_peer_group(&edge.from, edge, provider)
                })
    }

    pub(super) fn accepted_peer_override(&self, edge: &Edge) -> bool {
        self.overridden_peer(edge)
            || edge.peer()
                && edge
                    .to
                    .as_deref()
                    .is_some_and(|to| to.contains("/node_modules/"))
                && self.peer_replacements.contains(edge)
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
    // build-ideal-tree.js conflictOK: force takes precedence over
    // strictPeerDeps during lookahead and final edge validation.
    pub(super) fn strict_peer_conflicts(&self) -> bool {
        self.strict_peer_deps && !self.force_peer_deps
    }

    pub(super) fn check_peer_override(&self, tree: &Tree, edge: &Edge) -> Result<bool, Error> {
        if tree.workspace_peer_won(edge) || self.force_peer_deps && tree.project_peer_override(edge)
        {
            return Ok(true);
        }
        let strict = self.strict_peer_conflicts();
        let advisory = strict
            && edge.kind == crate::EdgeType::PeerOptional
            && (tree.project_advisory_conflict(edge) || tree.shared_child_provider(edge));
        if !advisory && !tree.accepted_peer_override(edge) {
            return Ok(false);
        }
        if strict {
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
    // #loadPeerSet can narrow a fresh project request before hoisting
    // a transitive consumer. Only ordinary consumers of the same leaf
    // are eligible. refine_group checks each against the actual version.
    fn project_request<'a>(
        tree: &'a Tree,
        owner: &Node,
        dep: &Node,
        peer: &Edge,
    ) -> Option<&'a Edge> {
        use crate::EdgeType::{Dev, Optional, Peer, Prod};

        let root = tree.root()?;
        let parent = root.edges_out.get(&owner.name)?;
        let request = owner.edges_out.get(&dep.name)?;
        let pin = root.edges_out.get(&peer.name)?;
        let current = tree.inventory.get(pin.to.as_deref()?)?;
        if tree.original.is_some()
            || owner.target.is_some()
            || !matches!(parent.kind, Prod | Dev | Optional)
            || parent.to.as_deref() != Some(&owner.location)
            || !tree.edge_valid(parent)
            || !matches!(request.kind, Prod | Optional)
            || request.to.is_some()
            || dep.name != dep.package_name()
            || dep.edges_out.len() != 1
            || !dep.edges_out.contains_key(&peer.name)
            || root.edges_out.contains_key(&dep.name)
            || owner.edges_out.contains_key(&peer.name)
            || !matches!(pin.kind, Prod | Dev | Optional | Peer)
            || !tree.edge_valid(pin)
            || current.edges_in.iter().any(|(from, name)| {
                let source = &tree.inventory.nodes[from];
                !from.is_empty()
                    && (source.target.is_some()
                        || source.edges_out[name].kind != Prod
                        || source.in_node_modules() != Some(""))
            })
            || !current.edges_out.is_empty()
            || current.target.is_some()
            || current.name != current.package_name()
            || !tree.links_in(&current.location).is_empty()
            || modpkg_node_semver::intersects(&peer.spec, &pin.spec) != Ok(true)
        {
            return None;
        }
        Some(pin)
    }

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
        policy: crate::CanPlaceDep,
        pending: &mut super::deps_queue::DepsQueue,
    ) -> Result<bool, Error> {
        if from.is_empty()
            || dep.edges_out.is_empty()
            || self.manifests.is_empty()
            || tree.inventory.nodes[""].has_overrides()
        {
            return Ok(false);
        }
        let owner = &tree.inventory.nodes[from];
        let workspace = !strict && tree.workspace_entry(owner);
        let mut replacements = BTreeMap::new();
        let mut project_slot = None;
        for edge in dep.edges_out.values().filter(|e| e.peer()) {
            let Some(parent) = owner
                .edges_out
                .get(&edge.name)
                .filter(|e| e.peer() && !edge.optional())
                .or_else(|| Self::project_request(tree, owner, dep, edge))
            else {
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
            if parent.from.is_empty() {
                project_slot = Some(location.to_owned());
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
        // An earlier sibling may have nested a private copy before
        // this plugin narrowed the root request. Reapply PlaceDep's
        // normal source, range and branch checks after replacement.
        if let Some(slot) = project_slot {
            tree.prune_placed_branches(&slot, from, policy);
        }
        Ok(true)
    }
}

// Registry tags and aliases can introduce their own peers. #loadPeerSet
// skips absent and compatible optional providers before any fetch.
fn needs_peer_lookahead(edge: &Edge) -> bool {
    use modpkg_npm_package_arg::{resolve, Kind};

    if Range::parse(&edge.spec).is_ok() {
        return true;
    }
    edge.spec == edge.raw_spec
        && resolve(Some(&edge.name), &edge.spec, std::path::Path::new("."))
            .is_ok_and(|spec| matches!(spec.kind, Kind::Alias | Kind::Tag))
}

// A plain peer range constrains the slot. Explicit aliases on either
// peers or ordinary requests must agree on the registry identity.
fn promotion_range(edge: &Edge, identity: &str) -> bool {
    if !edge.spec.starts_with("npm:") {
        return (edge.peer() || edge.name == identity) && Range::parse(&edge.spec).is_ok();
    }
    alias_range_name(edge).as_deref() == Some(identity)
}

// A locked owner or optional peer may use a dist-tag. #findHoistableNode
// tests the peer against the existing provider without resolving that
// tag again. Only reuse a registry pin matching the primary identity.
fn promotion_pin_request(edge: &Edge, node: &Node, identity: &str) -> bool {
    use modpkg_npm_package_arg::{resolve, Kind};

    if promotion_range(edge, identity) {
        return true;
    }
    if edge.spec != edge.raw_spec || !node.dep_valid(&edge.spec) {
        return false;
    }
    let Ok(spec) = resolve(Some(&edge.name), &edge.spec, std::path::Path::new(".")) else {
        return false;
    };
    // Like a plain peer range, a bare tag only constrains the slot.
    // The ordinary owner must still authorize the alias identity.
    if edge.peer() && spec.kind == Kind::Tag {
        return true;
    }
    let request = spec.sub_spec.as_deref().unwrap_or(&spec);
    request.kind == Kind::Tag && request.name.as_deref() == Some(identity)
}

fn alias_range_name(edge: &Edge) -> Option<String> {
    use modpkg_npm_package_arg::{resolve, Kind};

    if edge.spec != edge.raw_spec {
        return None;
    }
    let spec = resolve(Some(&edge.name), &edge.spec, std::path::Path::new(".")).ok()?;
    if spec.kind != Kind::Alias {
        return None;
    }
    let sub = spec.sub_spec?;
    if matches!(sub.kind, Kind::Version | Kind::Range) {
        sub.name
    } else {
        None
    }
}

// A direct optional peer cannot anchor a promotion by itself.
// Dev, optional, and required peer owners all survive the first prune.
fn direct_peer_owner(edge: &Edge) -> bool {
    use crate::EdgeType::{Dev, Optional, Peer, Prod};
    matches!(edge.kind, Prod | Dev | Optional | Peer)
}

impl Tree {
    // A stale optional root peer can have no non-peer incoming edges
    // until promotion. Before pruning, only consider nested pins
    // anchored by a valid direct dependency, never an orphaned package.
    pub(super) fn promote_root_peer_pins(
        &mut self,
        policy: crate::CanPlaceDep,
        updates: &[String],
        prior: Option<&Tree>,
        removals: &HashSet<String>,
        deferred: &mut Vec<String>,
    ) -> Result<bool, Error> {
        let Some(root) = self.root() else {
            return Ok(false);
        };
        // Explicit rm queues the old plugin before #fixDepFlags prunes
        // it. A manifest edit alone does not schedule this visit. Keep
        // its peer request only when no other path retains the plugin.
        let removed: indexmap::IndexSet<_> = prior
            .filter(|_| !removals.is_empty())
            .and_then(Tree::root)
            .into_iter()
            .flat_map(|root| root.edges_out.values())
            .filter(|edge| removals.contains(&edge.name))
            .filter_map(|edge| {
                let name = &edge.name;
                let location = edge.to.as_deref()?;
                let plugin = self.inventory.get(location)?;
                (direct_peer_owner(edge)
                    && prior?.edge_valid(edge)
                    && !root.edges_out.contains_key(name)
                    && plugin.in_node_modules() == Some("")
                    && plugin.name == *name
                    && plugin.target.is_none()
                    && plugin.edges_in.is_empty())
                .then_some(location)
            })
            .collect();
        // Optional peers of direct plugins can be the only incoming
        // edges even when the root itself has no peer declaration.
        let plugins = root
            .edges_out
            .values()
            .filter(|edge| direct_peer_owner(edge))
            .filter_map(|edge| self.inventory.get(edge.to.as_deref()?));
        let slots: indexmap::IndexSet<_> = std::iter::once(root)
            .chain(plugins)
            .chain(removed.iter().filter_map(|loc| self.inventory.get(loc)))
            .flat_map(|node| node.edges_out.values())
            .filter(|edge| edge.kind == crate::EdgeType::PeerOptional)
            .filter_map(|edge| edge.to.clone())
            .collect();
        let mut moved = false;
        for slot in slots {
            let Some((peer, blocked)) = self.root_peer_conflict(&slot, updates, &removed) else {
                if self.updated_owner_peer(&slot, updates).is_some() {
                    deferred.push(slot);
                }
                continue;
            };
            if blocked {
                if !policy.force_peer_deps {
                    return Err(Error::new("ERESOLVE", "could not resolve"));
                }
                continue;
            }
            if self.promote_peer_pin(&peer, true).is_some() {
                moved = true;
                self.prune_promoted_duplicates(&slot, policy);
            }
        }
        Ok(moved)
    }

    // #findHoistableNode runs after the updated direct package has
    // been placed. Defer only a single private leaf with a single
    // stale plugin request. Recheck both paths after replacement.
    fn updated_owner_peer(&self, slot: &str, updates: &[String]) -> Option<Edge> {
        let [name] = updates else {
            return None;
        };
        let stale = self.inventory.get(slot)?;
        if stale.edges_in.len() != 1 || !stale.edges_out.is_empty() {
            return None;
        }
        let owner = self.root()?.edges_out.get(name)?.to.as_deref()?;
        let pin = self.placement_child(owner, &stale.name)?;
        if pin.edges_in.len() != 1
            || !pin.edges_out.is_empty()
            || pin.edges_in[0].0 != owner
            || self.inventory.query("name", Some(&stale.name)).count() != 2
        {
            return None;
        }
        let (peer, _) = self.root_peer_conflict(slot, &[], &indexmap::IndexSet::new())?;
        (!peer.from.is_empty() && peer.from != owner && self.satisfied_by(&peer, pin))
            .then_some(peer)
    }

    pub(super) fn retry_updated_owner_peer(&mut self, slot: &str, updates: &[String]) {
        if let Some(peer) = self.updated_owner_peer(slot, updates) {
            let _ = self.promote_peer_pin(&peer, true);
        }
    }

    // place-dep.js pruneDedupable. Only inspect the independent leaves
    // validated by root_peer_conflict, never an unrelated nested copy.
    fn prune_promoted_duplicates(&mut self, slot: &str, policy: crate::CanPlaceDep) {
        let winner = &self.inventory.nodes[slot];
        let mut duplicates: indexmap::IndexSet<_> = self
            .inventory
            .query("name", Some(&winner.name))
            .filter(|node| node.location != slot && self.can_prune_placed(node, winner, policy))
            .map(|node| node.location.clone())
            .collect();
        if duplicates.is_empty() {
            return;
        }
        // Protect physical parents and link targets in one inventory pass.
        for (path, node) in self.inventory.iter() {
            for (end, _) in path.match_indices('/') {
                duplicates.swap_remove(&path[..end]);
            }
            if let Some(target) = node.target.as_deref() {
                duplicates.swap_remove(target);
            }
            if duplicates.is_empty() {
                return;
            }
        }
        for location in duplicates {
            self.inventory.delete(&location);
        }
        self.resolve_edges();
    }

    // #findHoistableNode visits physical children. A pin can be a
    // sibling of its only consumer, one level above its request.
    fn sibling_promotion_owner(&self, parent: &Node, pin: &Node) -> Option<&Node> {
        let [(from, name)] = pin.edges_in.as_slice() else {
            return None;
        };
        let owner = self.inventory.get(from)?;
        let edge = parent.edges_out.get(&owner.name)?;
        (name == &pin.name
            && owner.in_node_modules() == Some(parent.location.as_str())
            && owner.target.is_none()
            && !owner.inert()
            && owner.errors.is_empty()
            && !owner.bundles(name)
            && !self.in_dependency_bundle(owner)
            && matches!(edge.kind, crate::EdgeType::Prod | crate::EdgeType::Optional)
            && edge.to.as_deref() == Some(from.as_str())
            && self.edge_valid(edge))
        .then_some(owner)
    }

    fn root_peer_conflict(
        &self,
        slot: &str,
        updates: &[String],
        removed: &indexmap::IndexSet<&str>,
    ) -> Option<(Edge, bool)> {
        let root = self.root()?;
        // #findHoistableNode is still allowed on unrelated updates.
        // Leave selected providers, plugins and owners to the resolver.
        let usable = |node: &Node| {
            node.target.is_none()
                && !updates.contains(&node.name)
                && !node.inert()
                && node.errors.is_empty()
                && node.package["inBundle"] != true
        };
        let direct = |location: &str| {
            let node = self.inventory.get(location)?;
            let request = root.edges_out.get(&node.name)?;
            (usable(node)
                && direct_peer_owner(request)
                && request.to.as_deref() == Some(location)
                && self.edge_valid(request))
            .then_some(node)
        };
        let current = self.inventory.get(slot)?;
        if current.in_node_modules() != Some("") || !usable(current) {
            return None;
        }
        let name = current.name.as_str();
        let mut others = self
            .inventory
            .query("name", Some(name))
            .filter(|node| node.location != slot);
        // promote_optional_peer checks the complete child graph for
        // stable bindings before moving a non-leaf provider.
        let nested = |candidate: &Node| {
            let owner = self.inventory.get(candidate.in_node_modules()?)?;
            // A deeper leaf can still supply the slot. Prove that every
            // parent is independently reachable before the first prune.
            let mut branch = owner;
            while !branch.location.is_empty() && branch.in_node_modules() != Some("") {
                let parent = self.inventory.get(branch.in_node_modules()?)?;
                let edge = parent.edges_out.get(&branch.name)?;
                if !usable(branch)
                    || parent.bundles(&branch.name)
                    || edge.to.as_deref() != Some(branch.location.as_str())
                    || !matches!(edge.kind, crate::EdgeType::Prod | crate::EdgeType::Optional)
                    || !self.edge_valid(edge)
                {
                    return None;
                }
                branch = parent;
            }
            direct(&branch.location)?;
            let request = owner.edges_out.get(name).or_else(|| {
                self.sibling_promotion_owner(owner, candidate)
                    .filter(|node| usable(node))?
                    .edges_out
                    .get(name)
            })?;
            (usable(candidate)
                && request.to.as_deref() == Some(candidate.location.as_str())
                && !owner.bundles(name)
                && matches!(
                    request.kind,
                    crate::EdgeType::Prod | crate::EdgeType::Optional
                )
                && self.edge_valid(request))
            .then_some(request)
        };
        let first_pin = others.next()?;
        let first = nested(first_pin)?;
        let mut candidate = first_pin;
        if let Some(second) = others.next() {
            // Independent branches can offer different releases.
            // Validate every private copy before considering dedupe.
            // #findHoistableNode follows the first unresolved peer's
            // range. A direct stale peer is processed before any of
            // its plugins. Pins it cannot choose remain private, even
            // when another plugin could accept them.
            let direct_peer = root.edges_out.get(name).filter(|edge| {
                edge.kind == crate::EdgeType::PeerOptional
                    && edge.to.as_deref() == Some(slot)
                    && !self.edge_valid(edge)
            });
            // With exactly one match, that release also decides the
            // conflict with already valid plugins. Do not compare them
            // against the first unrelated pin in lock order.
            let unique = direct_peer.and_then(|peer| {
                let mut pins = self
                    .inventory
                    .query("name", Some(name))
                    .filter(|node| node.location != slot && self.satisfied_by(peer, node));
                let pin = pins.next()?;
                pins.next().is_none().then_some(pin)
            });
            let agrees = |node: &Node| {
                if current.edges_in.len() == 1
                    || unique.is_some()
                    || direct_peer.is_some_and(|edge| !self.satisfied_by(edge, node))
                {
                    return true;
                }
                // With no direct request to break ties, only reuse a
                // search if every unresolved peer agrees on the pins.
                let mut choice = None;
                for (from, key) in &current.edges_in {
                    let edge = &self.inventory.nodes[from].edges_out[key];
                    let accepts = self.satisfied_by(edge, node);
                    if self.edge_valid(edge) {
                        if !accepts {
                            return false;
                        }
                    } else if choice.replace(accepts).is_some_and(|old| old != accepts) {
                        return false;
                    }
                }
                true
            };
            let identity = candidate.package_name();
            let leaf = |node: &Node, edge: &Edge| {
                node.edges_out.is_empty()
                    && node.edges_in.len() == 1
                    && node.package_name() == identity
                    && crate::node::package_parent(&edge.from) == Some("")
                    && promotion_pin_request(edge, node, identity)
                    && agrees(node)
            };
            if !leaf(candidate, first) {
                return None;
            }
            for other in std::iter::once(second).chain(others) {
                if !leaf(other, nested(other)?) {
                    return None;
                }
            }
            if let Some(pin) = unique {
                candidate = pin;
            }
        }
        let mut conflict = None;
        let mut incompatible = false;
        for (from, key) in &current.edges_in {
            let source = if from.is_empty() {
                root
            } else if current.edges_in.len() == 1 && removed.contains(from.as_str()) {
                self.inventory.get(from).filter(|node| usable(node))?
            } else {
                direct(from)?
            };
            let peer = source.edges_out.get(key)?;
            if peer.kind != crate::EdgeType::PeerOptional
                || !promotion_pin_request(peer, candidate, candidate.package_name())
            {
                return None;
            }
            if self.edge_valid(peer) {
                incompatible |= !self.satisfied_by(peer, candidate);
            } else if from.is_empty() || conflict.is_none() {
                conflict = Some(peer);
            }
        }
        // A known nested match exposes a conflict with the direct
        // peer before pruning. A nonmatching pin proves nothing about
        // what a registry lookup might return.
        let peer = conflict?;
        let blocked = incompatible
            && !root.has_overrides()
            && candidate.edges_out.is_empty()
            && (candidate.package_name() == name && current.package_name() == name
                || promotion_pin_request(first, first_pin, candidate.package_name()))
            && self.satisfied_by(peer, candidate);
        Some((peer.clone(), blocked))
    }

    // npm/cli #9249: search existing providers before fetching a fresh peer.
    // Reuse only resolved providers. Check both destinations and all owners
    // before changing either index, so a rejected move leaves the graph intact.
    pub(super) fn promote_optional_peer(&mut self, peer: &Edge) -> Option<()> {
        self.promote_peer_pin(peer, false)
    }

    fn promote_peer_pin(&mut self, peer: &Edge, anchored: bool) -> Option<()> {
        use crate::EdgeType::{Dev, Optional, Peer, PeerOptional, Prod};
        let root = self.root()?;
        let slot = format!("node_modules/{}", peer.name);
        let top = |loc: &str| crate::node::package_parent(loc) == Some("");
        // A stale optional root peer can reuse an existing nested
        // provider. Valid root peers should keep their current binding.
        let direct_peer = peer.from.is_empty();
        if direct_peer
            && (peer.kind != PeerOptional
                || peer.spec != peer.raw_spec
                || root.bundles(&peer.name)
                || self.edge_valid(peer))
        {
            return None;
        }
        if peer.to.as_deref() != Some(slot.as_str())
            || !direct_peer && !top(&peer.from)
            || root.has_overrides()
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
        let old = self.inventory.get(&slot)?;
        // #findHoistableNode picks the satisfying provider. A stale
        // leaf wanted only by optional peers does not own the registry
        // identity. root_peer_conflict verified that the private owners
        // agree on their registry package before this anchored search.
        let pin = self
            .inventory
            .query("name", Some(&peer.name))
            .find(|node| node.location != slot)?;
        let stale = anchored && old.edges_out.is_empty() && !self.edge_valid(peer);
        let identity = if stale {
            pin.package_name()
        } else {
            old.package_name()
        };
        if !promotion_pin_request(peer, pin, identity) {
            return None;
        }
        let alias = identity != peer.name;
        // A stale alias reached only by optional peers can be discarded,
        // never relocated. For an anchored search root_peer_conflict
        // checked every incoming edge. The winner still needs its own
        // exact alias request and must satisfy every retained peer.
        let isolated_leaf =
            old.edges_out.is_empty() && old.edges_in.len() == 1 && old.edges_in[0].0 == peer.from;
        let discard_alias = alias
            && peer.kind == PeerOptional
            && (anchored || isolated_leaf)
            && !self.edge_valid(peer);
        if alias && direct_peer && !discard_alias {
            return None;
        }
        let provider = |node: &Node| {
            plain(node)
                && node.name == peer.name
                && (node.package_name() == identity || stale && std::ptr::eq(node, old))
                && !node.requested_optional_peer
                && (!alias
                    || discard_alias && std::ptr::eq(node, old)
                    || self.registry_package_names(node) == [identity])
        };
        let consumer = self.inventory.get(&peer.from)?;
        if !provider(old) || !plain(consumer) {
            return None;
        }
        let mut owners = Vec::new();
        let mut peers = vec![peer];
        for (from, name) in &old.edges_in {
            if from == &peer.from {
                continue;
            }
            let source = self.inventory.get(from)?;
            let request = source.edges_out.get(name)?;
            let eligible = if request.kind == PeerOptional {
                promotion_pin_request(request, pin, identity)
            } else {
                promotion_range(request, identity)
            };
            if !plain(source) || !eligible {
                return None;
            }
            if from.is_empty() {
                // A broad direct range can share the winner. A stale pin
                // still needs resolution before any peer can reuse it.
                // A direct peer can also share the same slot. Require
                // both versions to satisfy it, just like a direct owner.
                if !matches!(request.kind, Prod | Dev | Optional | Peer | PeerOptional)
                    || request.spec != request.raw_spec
                    || root.bundles(name)
                    || !self.edge_valid(request)
                {
                    return None;
                }
                owners.push(request);
                continue;
            }
            if !top(from) {
                return None;
            }
            match request.kind {
                // Every plugin sees the same promoted slot. Do not fix
                // the first optional peer at the expense of another.
                Peer | PeerOptional => peers.push(request),
                Prod | Optional if self.edge_valid(request) => owners.push(request),
                // An invalid ordinary request may still be queued.
                Prod => {}
                _ => return None,
            }
        }
        // A peer-only slot has no ordinary consumer to displace. An
        // unprocessed production request still needs the normal queue.
        if owners.is_empty() && peers.len() != old.edges_in.len() {
            return None;
        }
        // npm re-resolves an owner displaced by a direct peer. Do
        // not synthesize a private copy in place of that request.
        let shared_only = direct_peer
            || alias
            || owners
                .iter()
                .any(|edge| edge.optional() || edge.from.is_empty());
        let root_provider = |edge: &Edge| {
            root.edges_out.get(&edge.name).is_some_and(|request| {
                direct_peer_owner(request) && request.to == edge.to && self.edge_valid(request)
            })
        };
        // An independent root consumer can also keep a shared provider.
        // A stale subtree needs a production path all the way to the root.
        let other_consumer = |dep: &Node, production: bool| {
            dep.edges_in.iter().any(|(from, name)| {
                if from == &slot || !top(from) {
                    return false;
                }
                let Some(source) = self.inventory.get(from) else {
                    return false;
                };
                let Some(request) = source.edges_out.get(name) else {
                    return false;
                };
                plain(source)
                    && !root.bundles(&source.name)
                    && !source.bundles(name)
                    && matches!(request.kind, Prod | Optional | Peer)
                    && (!production || request.kind == Prod)
                    && self.edge_valid(request)
                    && root.edges_out.get(&source.name).is_some_and(|pin| {
                        direct_peer_owner(pin)
                            && (!production || pin.kind == Prod)
                            && pin.to.as_ref() == Some(from)
                            && self.edge_valid(pin)
                    })
            })
        };
        // The winner must see the same root dependencies after moving.
        // Below those anchors, private children and cycles can stay put.
        // A path back into the displaced slot needs the ordinary queue.
        let stable_children = |node: &Node| {
            if node.edges_out.is_empty() {
                return true;
            }
            let mut pending = vec![(node, false)];
            let mut seen = HashSet::new();
            while let Some((owner, pruning)) = pending.pop() {
                for edge in owner.edges_out.values() {
                    let target = edge.to.as_deref().and_then(|loc| self.inventory.get(loc));
                    // The candidate and its hoisted dependencies can
                    // share peers at the project root. Private peer sets
                    // still need placement relative to their own parent.
                    if edge.spec != edge.raw_spec || Range::parse(&edge.spec).is_err() {
                        return false;
                    }
                    let root_peer =
                        edge.peer() && (owner.location == node.location || top(&owner.location));
                    let Some(dep) = target else {
                        // Pre-prune promotion precedes the ordinary queue.
                        // Resolve missing children of the winner at its new
                        // slot. A required peer uses the adjacent root slot
                        // only when the project has no request of its own.
                        if anchored
                            && node.location != slot
                            && owner.location == node.location
                            && (matches!(edge.kind, Prod | Optional)
                                || edge.kind == Peer && !root.edges_out.contains_key(&edge.name))
                            && edge.name != peer.name
                            && !owner.bundles(&edge.name)
                            && self.resolve("", &edge.name).is_none()
                        {
                            continue;
                        }
                        // A missing optional peer remains missing when
                        // moved to the root. Never synthesize a provider.
                        if root_peer && edge.optional() && edge.name != peer.name {
                            continue;
                        }
                        return false;
                    };
                    // A stale peer subtree must not block promotion
                    // before the first prune removes its unreachable nodes.
                    let stale_peer = root_peer
                        && edge.optional()
                        && anchored
                        && owner.location == node.location
                        && node.location != slot
                        && !dep.requested_optional_peer
                        && dep.edges_in.len() == 1
                        && !root.bundles(&dep.name);
                    // Pruning ends at a valid production pin. Its own
                    // subtree must pass the usual placement checks.
                    if pruning && root.bundles(&dep.name) {
                        return false;
                    }
                    let pruning = pruning
                        && !root.edges_out.get(&edge.name).is_some_and(|pin| {
                            pin.kind == Prod && pin.to == edge.to && self.edge_valid(pin)
                        })
                        && !other_consumer(dep, true);
                    if pruning && (dep.edges_in.len() != 1 || dep.requested_optional_peer) {
                        return false;
                    }
                    let stable_peer = root_peer
                        && (!edge.optional()
                            || stale_peer
                            || root_provider(edge)
                            || other_consumer(dep, false));
                    let private = owner.location != node.location
                        && dep.in_node_modules() == Some(owner.location.as_str());
                    if !(top(&dep.location) || private && !edge.peer())
                        || dep.location == slot
                        || !plain(dep)
                        || dep.name != dep.package_name()
                        || owner.bundles(&edge.name)
                        || !(matches!(edge.kind, Prod | Optional) || stable_peer)
                        || !self.edge_valid(edge)
                    {
                        return false;
                    }
                    if !dep.edges_out.is_empty() && seen.insert(dep.location.as_str()) {
                        pending.push((dep, pruning || stale_peer));
                    }
                }
            }
            true
        };
        if !stable_children(old) {
            return None;
        }
        let allow_sibling = anchored && old.edges_in.len() == 1;
        let candidate = |source: &Node| {
            let from = source.location.as_str();
            let request = source.edges_out.get(&peer.name).or_else(|| {
                if !allow_sibling {
                    return None;
                }
                let pin = self.placement_child(from, &peer.name)?;
                let sibling = self.sibling_promotion_owner(source, pin)?;
                sibling.edges_out.get(&peer.name)
            })?;
            let node = self.inventory.get(request.to.as_deref()?)?;
            let shared =
                node.edges_in.len() > 1 || !node.edges_out.is_empty() || !old.edges_out.is_empty();
            if !matches!(request.kind, Prod | Optional)
                || node.in_node_modules() != Some(from)
                || !provider(node)
                || !stable_children(node)
                // stable_children already verified the old graph. During
                // pre-prune promotion, let the flag walk determine which
                // ordinary branches are still reachable, including cycles.
                // Later placements must retain every existing binding.
                || old.edges_out.values().any(|prior| {
                    !(anchored && matches!(prior.kind, Prod | Optional))
                        && !root_provider(prior)
                        && node
                            .edges_out
                            .get(&prior.name)
                            .is_none_or(|next| next.to != prior.to)
                })
                || !peers.iter().all(|edge| self.satisfied_by(edge, node))
                || owners.iter().any(|owner| {
                    // A project request cannot move deeper, and an
                    // optional branch can resolve or fail separately.
                    let shadows = from
                        .strip_prefix(owner.from.as_str())
                        .is_some_and(|suffix| suffix.starts_with("/node_modules/"));
                    (shared_only || shared || request.optional() || shadows)
                        && !self.satisfied_by(owner, node)
                })
                || !self.edge_valid(request)
                || !promotion_pin_request(request, node, identity)
                || self
                    .bundler(&node.location)
                    .is_some_and(|bundler| !bundler.location.is_empty())
            {
                return None;
            }
            // A sibling consumer reaches this leaf through the same
            // parent. Once the slot is vacated it must still see the
            // promoted provider. Reject any conflicting or bundled edge.
            let mut direct = false;
            for (origin, name) in &node.edges_in {
                if name != &peer.name {
                    return None;
                }
                if origin == &request.from {
                    direct = true;
                    continue;
                }
                let sibling = self.inventory.get(origin)?;
                let edge = sibling.edges_out.get(name)?;
                if sibling.in_node_modules() != Some(from)
                    || !plain(sibling)
                    || self.in_dependency_bundle(sibling)
                    || !matches!(edge.kind, Prod | Optional | Peer | PeerOptional)
                    || !promotion_pin_request(edge, node, identity)
                    || !self.edge_valid(edge)
                {
                    return None;
                }
            }
            direct.then_some(node.location.as_str())
        };
        // #findHoistableNode visits children breadth first. Keep the
        // common two-level lookup free of an additional child index.
        let nested = self
            .inventory
            .iter()
            .filter(|(loc, node)| top(loc) && plain(node))
            .find_map(|(_, node)| candidate(node))
            .or_else(|| {
                let mut children: HashMap<&str, Vec<&Node>> = HashMap::new();
                for (_, node) in self.inventory.iter() {
                    if let Some(parent) = node.in_node_modules() {
                        children.entry(parent).or_default().push(node);
                    }
                }
                let mut pending = VecDeque::from(children.remove("")?);
                while let Some(source) = pending.pop_front() {
                    if !plain(source) {
                        continue;
                    }
                    if !top(&source.location) {
                        if let Some(found) = candidate(source) {
                            return Some(found);
                        }
                    }
                    // A private provider shadows the promoted root slot.
                    // A direct root consumer may still share it: check the
                    // ancestor's range against the individual candidate.
                    if self.placement_child(&source.location, &peer.name).is_some() {
                        continue;
                    }
                    if let Some(next) = children.remove(source.location.as_str()) {
                        pending.extend(next);
                    }
                }
                None
            })?;
        // Several ordinary consumers can share the promoted winner.
        // A single incompatible owner may keep the old leaf. More than
        // one would require additional placements, so leave that case
        // to the regular resolver without modifying the inventory.
        let winner = self.inventory.get(nested)?;
        let mut incompatible = owners
            .into_iter()
            .filter(|owner| !self.satisfied_by(owner, winner));
        let dest = if let Some(owner) = incompatible.next() {
            if incompatible.next().is_some()
                || self.placement_child(&owner.from, &peer.name).is_some()
            {
                return None;
            }
            Some(format!("{}/{slot}", owner.from))
        } else {
            None
        };
        for loc in [slot.as_str(), nested].into_iter().chain(dest.as_deref()) {
            let prefix = format!("{loc}/node_modules/");
            for (path, node) in self.inventory.iter() {
                if path.starts_with(&prefix) || node.target.as_deref() == Some(loc) {
                    return None;
                }
            }
        }
        // Rebase the winner before rebuilding reverse references.
        let nested = nested.to_owned();
        let mut prior = self.inventory.delete(&slot).unwrap();
        let mut winner = self.inventory.delete(&nested).unwrap();
        // A broad owner range can share the promoted provider. Keep a
        // private copy only when the old version is still required.
        if let Some(dest) = dest {
            prior.location = dest;
            self.inventory.add(prior);
        }
        winner.location = slot;
        for edge in winner.edges_out.values_mut() {
            edge.from.clone_from(&winner.location);
        }
        self.inventory.add(winner);
        self.resolve_edges();
        Some(())
    }
}

// npm/cli 7acc3775 #findHoistableNode and place-dep.js. A dependency
// already visible at the project root survives the move. A sibling only
// visible at the old location would require another resolution instead.
#[cfg(test)]
#[test]
fn optional_peer_promotion_rebases_only_stable_hoisted_dependencies() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let nested = "node_modules/b/node_modules/util";
    let slot = "node_modules/util";
    for field in ["dependencies", "optionalDependencies"] {
        for (child, previous) in [
            ("node_modules/ch", None),
            ("node_modules/ch", Some("dependencies")),
            ("node_modules/ch", Some("optionalDependencies")),
            ("node_modules/b/node_modules/ch", None),
        ] {
            let mut prior = json!({"version":"1.0.0"});
            if let Some(key) = previous {
                prior[key] = json!({"ch":"*"});
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"dependencies":{"a":"1","b":"1","plugin":"1"}},
                    "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
                    "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    (slot):prior,
                    (nested):{"version":"2.0.0",(field):{"ch":"1"}},
                    (child):{"version":"1.0.0"}
                }
            }))
            .unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            let promoted = tree.promote_optional_peer(&peer).is_some();
            assert_eq!(promoted, child == "node_modules/ch");
            let dest = if promoted { slot } else { nested };
            let edge = &tree.inventory.get(dest).unwrap().edges_out["ch"];
            assert_eq!(edge.from, dest);
            assert_eq!(edge.spec, "1");
            assert_eq!(edge.to.as_deref(), Some(child));
            assert!(tree.edge_valid(edge));
            let dep = tree.inventory.get(child).unwrap();
            assert_eq!(dep.edges_in.len(), 1);
            assert_eq!(dep.edges_in[0].0, dest);
            let flags = tree.calc_dep_flags(Default::default());
            assert_eq!(flags[child].optional, field == "optionalDependencies");
            assert!(!flags[child].extraneous);
        }
    }
}

// npm/cli 7acc3775 lib/dep-valid.js tag and registry-package-name.js.
// A fallback may satisfy the dependency without authorizing the primary
// identity for promotion. Reject those moves without disturbing the graph.
#[cfg(test)]
#[test]
fn advisory_tag_promotion_requires_the_owners_own_registry_pin() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let url = "https://registry.npmjs.org/real/-/real-2.0.0.tgz";
    let nested = "node_modules/b/node_modules/util";
    let slot = "node_modules/util";
    for (request, resolved, allowed) in [
        ("npm:real@next", url, true),
        ("npm:other@next", url, false),
        ("latest", url, false),
        ("npm:real@next", "file:./real.tgz", false),
        ("npm:real@next", "", false),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"b":"1","plugin":"1"}},
                "node_modules/b":{
                    "version":"1.0.0","dependencies":{"util":request},
                    "acceptDependencies":{"util":"2"}
                },
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                (slot):{"name":"real","version":"1.0.0"},
                (nested):{"name":"real","version":"2.0.0","resolved":resolved}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let owner = tree.inventory.get("node_modules/b").unwrap();
        assert!(tree.edge_valid(&owner.edges_out["util"]));
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        let moved = tree.promote_optional_peer(&peer).is_some();
        assert_eq!(moved, allowed, "{request} {resolved}");
        assert_eq!(tree.inventory.get(nested).is_none(), allowed);
        let expected = if allowed { "2.0.0" } else { "1.0.0" };
        assert_eq!(tree.inventory.get(slot).unwrap().version(), expected);
    }
}

// npm/cli 7acc3775 #findHoistableNode and lib/dep-valid.js alias case.
// A peer can request the installed alias while both ordinary owners
// identify the same underlying registry package.
#[cfg(test)]
#[test]
fn promoted_alias_preserves_its_registry_identity() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for name in ["real", "@org/real", "util"] {
        for candidate in [name, "different"] {
            let nested = "node_modules/b/node_modules/util";
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"dependencies":{"a":"1","b":"1","plugin":"1"}},
                    "node_modules/a":{
                        "version":"1.0.0","dependencies":{"util":format!("npm:{name}@1 || 2")}
                    },
                    "node_modules/b":{
                        "version":"1.0.0","dependencies":{"util":format!("npm:{candidate}@2")}
                    },
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/util":{"name":name,"version":"1.0.0"},
                    (nested):{"name":candidate,"version":"2.0.0"}
                }
            }))
            .unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            let promoted = tree.promote_optional_peer(&peer).is_some();
            assert_eq!(promoted, candidate == name);
            let provider = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(provider.package_name(), name);
            assert_eq!(tree.registry_package_names(provider), [name]);
            assert_eq!(provider.version(), if promoted { "2.0.0" } else { "1.0.0" });
            assert_eq!(tree.inventory.get(nested).is_none(), promoted);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and place-dep.js. When another
// child of the same parent already uses the nested provider, promotion
// must preserve its request and update the reverse edge on the winner.
#[cfg(test)]
#[test]
fn optional_peer_promotion_reconnects_compatible_sibling_consumers() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let sibling = "node_modules/b/node_modules/inside";
    let nested = "node_modules/b/node_modules/util";
    let slot = "node_modules/util";
    for field in ["dependencies", "optionalDependencies", "peerDependencies"] {
        for range in ["1", "2", "*"] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"dependencies":{"a":"1","b":"1","plugin":"1"}},
                    "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
                    "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2","inside":"1"}},
                    (sibling):{"version":"1.0.0",(field):{"util":range}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    (slot):{"version":"1.0.0"},
                    (nested):{"version":"2.0.0"}
                }
            }))
            .unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            let promoted = tree.promote_optional_peer(&peer).is_some();
            assert_eq!(promoted, range != "1");
            let dest = if promoted { slot } else { nested };
            let consumer = tree.inventory.get(sibling).unwrap();
            assert_eq!(consumer.edges_out["util"].to.as_deref(), Some(dest));
            let provider = tree.inventory.get(dest).unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(provider.edges_in.len(), if promoted { 4 } else { 2 });
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode. A direct
// dependency, dev dependency or optional dependency can share a promoted
// leaf. npm 11.21.3 retains devOptional only for the dev/optional overlap.
#[cfg(test)]
#[test]
fn optional_peer_promotion_respects_direct_owner_ranges_and_flags() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for field in ["dependencies", "devDependencies", "optionalDependencies"] {
        for range in ["1", "1 || 2", "2"] {
            let mut root = json!({"name":"root","dependencies":{"b":"1","plugin":"1"}});
            root[field]["util"] = range.into();
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "node_modules/b":{"version":"1.0.0","optionalDependencies":{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/util":{"version":"1.0.0"},
                    "node_modules/b/node_modules/util":{"version":"2.0.0"}
                }
            }))
            .unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            let promoted = tree.promote_optional_peer(&peer).is_some();
            assert_eq!(promoted, range == "1 || 2");
            let slot = "node_modules/util";
            let provider = tree.inventory.get(slot).unwrap();
            if !promoted {
                assert_eq!(provider.version(), "1.0.0");
                assert_eq!(tree.inventory.query("name", Some("util")).count(), 2);
                continue;
            }
            assert_eq!(provider.version(), "2.0.0");
            assert!(tree.edge_valid(&tree.root().unwrap().edges_out["util"]));
            assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
            let state = tree.calc_dep_flags(Default::default())[slot];
            assert_eq!(state.dev_optional, field == "devDependencies");
            assert_eq!(state.optional, field == "optionalDependencies");
            assert!(!state.dev && !state.extraneous && !state.peer);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode also handles a root slot whose
// old provider has only peer consumers. The nested ordinary dependency
// keeps the winner reachable even if all the peer requests are optional.
#[cfg(test)]
#[test]
fn optional_peer_can_replace_a_peer_only_slot() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for optional in [false, true] {
        for range in ["1 || 2", "1"] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"dependencies":{"b":"1","plugin":"1","second":"1"}},
                    "node_modules/b":{"version":"1.0.0","optionalDependencies":{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/second":{
                        "version":"1.0.0","peerDependencies":{"util":range},
                        "peerDependenciesMeta":{"util":{"optional":optional}}
                    },
                    "node_modules/util":{"version":"1.0.0"},
                    "node_modules/b/node_modules/util":{"version":"2.0.0"}
                }
            }))
            .unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            let promoted = tree.promote_optional_peer(&peer).is_some();
            assert_eq!(promoted, range == "1 || 2");
            if promoted {
                let slot = "node_modules/util";
                let flags = tree.calc_dep_flags(Default::default());
                assert_eq!(flags[slot].optional, optional);
                assert!(!flags[slot].peer && !flags[slot].extraneous);
                assert_eq!(tree.inventory.get(slot).unwrap().edges_in.len(), 3);
            }
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and can-place-dep.js canPlacePeers.
// A required plugin may already use the shared slot. Its constraint and
// non-optional reachability must survive replacing the peer provider.
#[cfg(test)]
#[test]
fn an_existing_required_peer_can_share_an_optional_peer_promotion() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for range in ["*", "1 || 2", "2", "1"] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"a":"1","b":"1","plugin":"1","second":"1"}},
                "node_modules/a":{"version":"1.0.0","optionalDependencies":{"util":"1 || 2"}},
                "node_modules/b":{"version":"1.0.0","optionalDependencies":{"util":"2"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/second":{"version":"1.0.0","peerDependencies":{"util":range}},
                "node_modules/util":{"version":"1.0.0"},
                "node_modules/b/node_modules/util":{"version":"2.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        let promoted = tree.promote_optional_peer(&peer).is_some();
        assert_eq!(promoted, range != "1");
        let slot = "node_modules/util";
        let provider = tree.inventory.get(slot).unwrap();
        let expected = if promoted { "2.0.0" } else { "1.0.0" };
        assert_eq!(provider.version(), expected);
        let second = tree.inventory.get("node_modules/second").unwrap();
        assert!(tree.edge_valid(&second.edges_out["util"]));
        let state = tree.calc_dep_flags(Default::default())[slot];
        assert!(!state.optional && !state.extraneous);
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode and
// #nodeFromEdge: a displaced optional owner may need a new manifest.
// Leave that case for normal resolution, including its failure policy.
#[cfg(test)]
#[test]
fn optional_owners_are_never_displaced_by_a_leaf_promotion() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for (a, b) in [
        ("optionalDependencies", "dependencies"),
        ("dependencies", "optionalDependencies"),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"a":"1","b":"1","plugin":"1"}},
                "node_modules/a":{"version":"1.0.0",(a):{"util":"1"}},
                "node_modules/b":{"version":"1.0.0",(b):{"util":"2"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"},
                "node_modules/b/node_modules/util":{"version":"2.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        let before = tree.lockfile_v3().unwrap();
        assert!(tree.promote_optional_peer(&peer).is_none());
        assert_eq!(tree.lockfile_v3().unwrap(), before);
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

// npm/cli 7acc3775 #findHoistableNode (npm/cli#9249). A compatible
// ordinary consumer shares the existing winner, including a downgrade.
// npm 11.21.3 builds these lock graphs offline with zero manifest calls.
#[cfg(test)]
#[test]
fn optional_peer_promotion_deduplicates_a_compatible_ordinary_owner() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for (before, after) in [("1.0.0", "2.0.0"), ("2.0.0", "1.0.0")] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"a":"1","b":"1","c":"1","plugin":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
                "node_modules/c":{"version":"1.0.0","dependencies":{"util":"*"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":after}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":after},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":before},
                "node_modules/b/node_modules/util":{"version":after}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        tree.promote_optional_peer(&peer).unwrap();
        assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
        let provider = tree.inventory.get("node_modules/util").unwrap();
        assert_eq!(provider.version(), after);
        for name in ["a", "b", "c", "plugin"] {
            let owner = &format!("node_modules/{name}");
            let edge = &tree.inventory.get(owner).unwrap().edges_out["util"];
            assert_eq!(edge.to.as_deref(), Some("node_modules/util"));
            assert!(tree.edge_valid(edge));
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and PlaceDep. npm 11.21.3
// reuses util@2 for both optional peers without fetching a manifest.
// Opposing requirements instead go through peer conflict resolution.
#[cfg(test)]
#[test]
fn optional_peer_promotion_checks_the_other_consumers_of_the_slot() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for required in ["1", "2", "*"] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"a":"1","b":"1","first":"1","second":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"util":"*"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
                "node_modules/first":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/second":{
                    "version":"1.0.0","peerDependencies":{"util":required},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"},
                "node_modules/b/node_modules/util":{"version":"2.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let first = tree.inventory.get("node_modules/first").unwrap();
        let peer = first.edges_out["util"].clone();
        let promoted = tree.promote_optional_peer(&peer).is_some();
        assert_eq!(promoted, required != "1");
        let provider = tree.inventory.get("node_modules/util").unwrap();
        assert_eq!(provider.version(), if promoted { "2.0.0" } else { "1.0.0" });
        let second = tree.inventory.get("node_modules/second").unwrap();
        assert!(tree.edge_valid(&second.edges_out["util"]));
    }
}

// The #9249 shortcut cannot retire a version that two independent
// branches still require. Leave the entire placement to the resolver.
#[cfg(test)]
#[test]
fn optional_peer_promotion_rejects_multiple_displacements_without_mutation() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"a":"1","b":"1","c":"1","plugin":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1"}},
            "node_modules/c":{"version":"1.0.0","dependencies":{"util":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/util":{"version":"1.0.0"},
            "node_modules/b/node_modules/util":{"version":"2.0.0"}
        }
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let plugin = tree.inventory.get("node_modules/plugin").unwrap();
    let peer = plugin.edges_out["util"].clone();
    assert!(tree.promote_optional_peer(&peer).is_none());
    for (loc, version) in [
        ("node_modules/util", "1.0.0"),
        ("node_modules/b/node_modules/util", "2.0.0"),
    ] {
        assert_eq!(tree.inventory.get(loc).unwrap().version(), version);
    }
    let plugin = tree.inventory.get("node_modules/plugin").unwrap();
    assert_eq!(plugin.edges_out["util"], peer);
}

// npm/cli 7acc3775 lib/arborist/build-ideal-tree.js #findHoistableNode
// (npm/cli#9249). Never move a bundled provider, even without inBundle.
#[cfg(test)]
#[test]
fn optional_peer_promotion_follows_parent_order_and_excludes_bundles() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for bundles in 0..=2 {
        let mut packages = json!({
            "":{"dependencies":{"a":"1","b":"1","c":"1","plugin":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"^1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"^2"}},
            "node_modules/c":{"version":"1.0.0","dependencies":{"util":"^2"}},
            "node_modules/plugin":{
                "version":"1.0.0",
                "peerDependencies":{"util":"^2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/util":{"version":"1.0.0"},
            "node_modules/c/node_modules/util":{"version":"2.1.0"},
            "node_modules/b/node_modules/util":{"version":"2.0.0"}
        });
        for parent in ["node_modules/b", "node_modules/c"].iter().take(bundles) {
            packages[*parent]["bundleDependencies"] = json!(["util"]);
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        assert_eq!(tree.promote_optional_peer(&peer).is_some(), bundles < 2);
        let provider = tree.inventory.get("node_modules/util").unwrap();
        assert_eq!(provider.version(), ["2.0.0", "2.1.0", "1.0.0"][bundles]);
        for name in ["a", "b", "c"] {
            let parent = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
            assert!(tree.edge_valid(&parent.edges_out["util"]));
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode, npm/cli#9249.
// Reverse child insertion order relative to their top-level parents.
#[cfg(test)]
#[test]
fn optional_peer_promotion_finds_deeper_leaves_in_breadth_first_order() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for shallow in [false, true] {
        for bundled in [false, true] {
            let mut packages = json!({
                "":{"dependencies":{"a":"1","b":"1","c":"1","plugin":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"box":"1"}},
                "node_modules/c":{"version":"1.0.0","dependencies":{"box":"1"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"}
            });
            let left = "node_modules/b/node_modules/box";
            let right = if shallow {
                "node_modules/c"
            } else {
                "node_modules/c/node_modules/box"
            };
            for (path, version) in [(right, "2.1.0"), (left, "2.0.0")] {
                packages[path] = json!({"version":"1.0.0","dependencies":{"util":"2"}});
                packages[format!("{path}/node_modules/util")] = json!({"version":version});
            }
            if bundled {
                packages["node_modules/b"]["bundleDependencies"] = json!(["box"]);
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            tree.promote_optional_peer(&peer).unwrap();
            let provider = tree.inventory.get("node_modules/util").unwrap();
            let expected = if shallow || bundled { "2.1.0" } else { "2.0.0" };
            assert_eq!(provider.version(), expected);
            for path in ["node_modules/a", "node_modules/plugin", left, right] {
                let source = tree.inventory.get(path).unwrap();
                assert!(tree.edge_valid(&source.edges_out["util"]));
            }
        }
    }
}

// A successful #findHoistableNode search alone does not prove that
// moving the old root provider preserves every consumer's resolution.
// npm/cli 7acc3775 #findHoistableNode. A deep candidate below an
// existing owner remains reachable when that owner can share it.
#[cfg(test)]
#[test]
fn optional_peer_promotion_rejects_a_shadowed_return_path() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for range in ["1", "1 || 2"] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"a":"1","box":"2","plugin":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"box":"1","util":range}},
                "node_modules/box":{"version":"2.0.0"},
                "node_modules/a/node_modules/box":{"version":"1.0.0","dependencies":{"util":"2"}},
                "node_modules/a/node_modules/box/node_modules/util":{"version":"2.0.0"},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        let promoted = tree.promote_optional_peer(&peer).is_some();
        assert_eq!(promoted, range != "1");
        for path in ["node_modules/a", "node_modules/a/node_modules/box"] {
            let source = tree.inventory.get(path).unwrap();
            assert!(tree.edge_valid(&source.edges_out["util"]));
        }
        let displaced = "node_modules/a/node_modules/util";
        assert!(tree.inventory.get(displaced).is_none());
        let nested = "node_modules/a/node_modules/box/node_modules/util";
        assert_eq!(tree.inventory.get(nested).is_none(), promoted);
    }
}

#[cfg(test)]
mod refinement_tests {
    use super::*;
    use serde_json::json;

    // npm/cli 7acc3775 lib/arborist/build-ideal-tree.js placeDeps and
    // #loadPeerSet. English collation puts the underscore before the hyphen.
    #[test]
    fn sibling_placement_and_recursive_peer_request_order() {
        let root = json!({
            "name":"root","dependencies":{"a-b":"1","a_b":"1","a.b":"1","a0":"1"}
        });
        let tree = crate::Arborist::build_ideal_tree(root, |edge| {
            Ok(json!({"name":edge.name,"version":"1.0.0"}))
        })
        .unwrap();
        let children: Vec<_> = tree
            .inventory
            .iter()
            .filter(|(loc, _)| !loc.is_empty())
            .map(|(_, node)| node.name.as_str())
            .collect();
        assert_eq!(children, ["a_b", "a-b", "a.b", "a0"]);

        let pkg = json!({
            "version":"1.0.0",
            "peerDependencies":{"a-opt":"1","x-b":"1","x_b":"1","x.b":"1"},
            "peerDependenciesMeta":{"a-opt":{"optional":true}}
        });
        let entry = Node::new("node_modules/entry", pkg).unwrap();
        let mut calls = Vec::new();
        let mut fetch = |edge: &Edge| {
            calls.push(edge.name.clone());
            let mut pkg = json!({"version":"1.0.0"});
            match edge.name.as_str() {
                "x_b" => pkg["peerDependencies"] = json!({"z-child":"1"}),
                "z-child" => pkg["peerDependencies"] = json!({"x_b":"1","a-opt":"1"}),
                _ => {}
            }
            Ok(pkg)
        };
        let mut peers = PeerSet::default();
        peers
            .load(&tree, "node_modules/a_b", &entry, &mut fetch)
            .unwrap();
        assert_eq!(calls, ["x_b", "z-child", "a-opt", "x-b", "x.b"]);
    }

    // npm/cli 7acc3775 lib/node.js creates an OverrideSet only for a
    // nonempty map. build-ideal-tree.js #loadPeerSet still visits peer@2
    // and its own peer when the root has overrides: {} and provides peer@1.
    #[test]
    fn empty_override_maps_allow_recursive_peer_lookahead() {
        for optional in [false, true] {
            for active in [false, true] {
                let mut overrides = json!({});
                if active {
                    overrides["other"] = "1".into();
                }
                let root = json!({
                    "name":"root","dependencies":{"owner":"1","peer":"1"},
                    "overrides":overrides
                });
                let tree = crate::Arborist::build_ideal_tree(root, |edge| {
                    Ok(json!({"name":edge.name,"version":"1.0.0"}))
                })
                .unwrap();
                let pkg = json!({
                    "version":"1.0.0","peerDependencies":{"peer":"2"},
                    "peerDependenciesMeta":{"peer":{"optional":optional}}
                });
                let entry = Node::new("node_modules/entry", pkg).unwrap();
                let mut calls = Vec::new();
                let mut fetch = |edge: &Edge| {
                    calls.push(edge.name.clone());
                    if edge.name == "peer" {
                        Ok(json!({"version":"2.0.0","peerDependencies":{"provider":"1"}}))
                    } else {
                        Ok(json!({"version":"1.0.0"}))
                    }
                };
                let mut peers = PeerSet::default();
                peers
                    .load(&tree, "node_modules/owner", &entry, &mut fetch)
                    .unwrap();
                if active {
                    // An actual ruleset stays on the override-aware main queue.
                    assert!(calls.is_empty());
                } else {
                    assert_eq!(calls, ["peer", "provider"]);
                }
            }
        }
    }

    // npm/cli 7acc3775 lib/arborist/build-ideal-tree.js #loadPeerSet.
    // npm 11.21.3 fetches peer@2 and its provider only when peer@1
    // occupies the visible slot. A missing or compatible peer is skipped.
    #[test]
    fn optional_peer_lookahead_recurses_only_on_a_real_conflict() {
        check_optional_lookahead("2", "peer");
        check_optional_lookahead("npm:peer@2", "peer");
        check_optional_lookahead("npm:@org/real@2", "@org/real");
        check_optional_lookahead("next", "peer");
        check_optional_lookahead("npm:@org/real@next", "@org/real");
    }

    fn check_optional_lookahead(spec: &str, name: &str) {
        for current in [None, Some("1.0.0"), Some("2.0.0")] {
            let mut root = json!({"name":"root","dependencies":{"owner":"1"}});
            if let Some(version) = current {
                root["dependencies"]["peer"] = version.into();
            }
            let tree = crate::Arborist::build_ideal_tree(root, |edge| {
                let version = if edge.name == "peer" {
                    edge.spec.as_str()
                } else {
                    "1.0.0"
                };
                // A tag accepts any remote tarball but not a local provider.
                let mut pkg = json!({"name":edge.name,"version":version});
                if version == "2.0.0" {
                    pkg["resolved"] = json!("https://registry.npmjs.org/peer/-/peer-2.0.0.tgz");
                }
                Ok(pkg)
            })
            .unwrap();
            let pkg = json!({
                "version":"1.0.0","peerDependencies":{"peer":spec},
                "peerDependenciesMeta":{"peer":{"optional":true}}
            });
            let entry = Node::new("node_modules/entry", pkg).unwrap();
            let mut calls = Vec::new();
            let mut fetch = |edge: &Edge| {
                calls.push(edge.name.clone());
                if edge.name == "peer" {
                    assert_eq!(edge.spec, spec);
                    Ok(json!({
                        "name":name,"version":"2.0.0",
                        "resolved":"https://registry.npmjs.org/pkg.tgz",
                        "peerDependencies":{"provider":"1"}
                    }))
                } else {
                    Ok(json!({"version":"1.0.0"}))
                }
            };
            let mut peers = PeerSet::default();
            let group = peers
                .load(&tree, "node_modules/owner", &entry, &mut fetch)
                .unwrap();
            if current == Some("1.0.0") {
                assert_eq!(calls, ["peer", "provider"]);
                assert_eq!(group.len(), 2);
                assert!(peers.cached_manifest(&group[0].edge).is_some());

                // npm 11.21.3 #loadPeerSet checks the accepted range
                // before looking up the peer's own group, even for tags.
                let mut accepted = entry.package.clone();
                accepted["acceptDependencies"] = json!({"peer":"1"});
                let second = Node::new("node_modules/second", accepted).unwrap();
                let next = peers
                    .load(&tree, "node_modules/owner", &second, &mut |edge| {
                        panic!("accepted provider must not fetch {edge:?}")
                    })
                    .unwrap();
                assert_eq!(next.len(), 1);
            } else {
                assert!(calls.is_empty());
                assert_eq!(group.len(), 1);
            }
        }
    }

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

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode (npm/cli#9249).
// npm 11.21.3 promotes util@2 without fetching for each stable graph.
// A dependency back to util@1 requires a new resolution at deep instead.
#[cfg(test)]
#[test]
fn optional_peer_promotion_checks_transitive_paths_before_moving() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let child = "node_modules/ch";
    for field in ["dependencies", "optionalDependencies"] {
        for scenario in ["root", "private", "cycle", "provider"] {
            let deep = if scenario == "private" {
                "node_modules/ch/node_modules/deep"
            } else {
                "node_modules/deep"
            };
            let mut packages = json!({
                "":{"dependencies":{"a":"1","b":"1","plugin":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                (slot):{"version":"1.0.0"},
                (nested):{"version":"2.0.0",(field):{"ch":"1"}},
                (child):{"version":"1.0.0","dependencies":{"deep":"1"}},
                (deep):{"version":"1.0.0"}
            });
            if scenario == "cycle" {
                packages[deep]["dependencies"] = json!({"ch":"1"});
            } else if scenario == "provider" {
                packages[deep]["dependencies"] = json!({"util":"1"});
            }
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            let promoted = tree.promote_optional_peer(&peer).is_some();
            assert_eq!(promoted, scenario != "provider");
            let dest = if promoted { slot } else { nested };
            let provider = tree.inventory.get(dest).unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(provider.edges_out["ch"].from, dest);
            if !promoted {
                assert_eq!(tree.inventory.get(slot).unwrap().version(), "1.0.0");
            }
            let flags = tree.calc_dep_flags(Default::default());
            for path in [child, deep] {
                assert_eq!(flags[path].optional, field == "optionalDependencies");
                assert!(!flags[path].extraneous);
                let node = tree.inventory.get(path).unwrap();
                assert!(node.edges_out.values().all(|edge| tree.edge_valid(edge)));
            }
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode and
// can-place-dep.js canPlacePeers. npm 11.21.3 buildIdealTree does not
// fetch a manifest for missing optional peers or compatible root peers.
#[cfg(test)]
#[test]
fn optional_peer_promotion_keeps_the_winners_peer_bindings() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let child = "node_modules/ch";
    for case in ["missing", "shared", "required", "private", "invalid"] {
        let mut packages = json!({
            "":{"dependencies":{"a":"1","b":"1","plugin":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            (slot):{"version":"1.0.0"},
            (nested):{"version":"2.0.0","peerDependencies":{"ch":"1"}}
        });
        if case != "required" {
            packages[nested]["peerDependenciesMeta"] = json!({"ch":{"optional":true}});
        }
        match case {
            "missing" => {}
            "private" => packages["node_modules/b/node_modules/ch"] = json!({"version":"1.0.0"}),
            "required" => packages[child] = json!({"version":"1.0.0"}),
            _ => {
                packages[""]["dependencies"]["ch"] = json!("*");
                let version = if case == "shared" { "1.0.0" } else { "2.0.0" };
                packages[child] = json!({"version":version});
            }
        }
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        let promoted = tree.promote_optional_peer(&peer).is_some();
        assert_eq!(promoted, matches!(case, "missing" | "shared" | "required"));
        let dest = if promoted { slot } else { nested };
        let winner = tree.inventory.get(dest).unwrap();
        let edge = &winner.edges_out["ch"];
        assert_eq!(edge.from, dest);
        if case == "missing" {
            assert!(edge.to.is_none());
        } else if promoted {
            assert_eq!(edge.to.as_deref(), Some(child));
            assert!(tree.edge_valid(edge));
            assert!(!tree.calc_dep_flags(Default::default())[child].extraneous);
        } else {
            assert_eq!(tree.inventory.get(slot).unwrap().version(), "1.0.0");
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode and
// place-dep.js. npm 11.21.3 buildIdealTree reuses the hoisted peer
// graph offline, but requests util@1 again on the return path.
#[cfg(test)]
#[test]
fn optional_peer_promotion_follows_peers_of_hoisted_children() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let child = "node_modules/ch";
    let deep = "node_modules/deep";
    for case in ["missing", "shared", "required", "cycle", "return"] {
        let mut packages = json!({
            "":{"dependencies":{"a":"1","b":"1","plugin":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            (slot):{"version":"1.0.0"},
            (nested):{"version":"2.0.0","dependencies":{"ch":"1"}},
            (child):{"version":"1.0.0","peerDependencies":{"deep":"1"}}
        });
        if case != "missing" {
            packages[deep] = json!({"version":"1.0.0"});
        }
        if matches!(case, "missing" | "shared") {
            packages[child]["peerDependenciesMeta"] = json!({"deep":{"optional":true}});
        }
        match case {
            "shared" => packages[""]["dependencies"]["deep"] = json!("1"),
            "cycle" => packages[deep]["dependencies"] = json!({"ch":"1"}),
            "return" => packages[deep]["dependencies"] = json!({"util":"1"}),
            _ => {}
        }
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        let promoted = tree.promote_optional_peer(&peer).is_some();
        assert_eq!(promoted, case != "return");
        assert_eq!(tree.inventory.get(nested).is_none(), promoted);
        let edge = &tree.inventory.get(child).unwrap().edges_out["deep"];
        if case == "missing" {
            assert!(edge.to.is_none());
        } else {
            assert_eq!(edge.to.as_deref(), Some(deep));
            assert!(tree.edge_valid(edge));
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode and place-dep.js.
// npm 11.21.3 reuses an earlier provider's peer and keeps an independent
// root dependency even if the winning provider drops that request.
#[cfg(test)]
#[test]
fn optional_peer_promotion_preserves_the_previous_providers_dependencies() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let child = "node_modules/ch";
    for field in ["dependencies", "optionalDependencies", "peerDependencies"] {
        for case in ["retained", "root", "orphan", "displaced"] {
            let mut packages = json!({
                "":{"dependencies":{"a":"1","b":"1","plugin":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                (slot):{"version":"1.0.0",(field):{"ch":"1"}},
                (nested):{"version":"2.0.0"},
                (child):{"version":"1.0.0"}
            });
            if case == "retained" {
                packages[nested][field] = json!({"ch":"1"});
            }
            if matches!(case, "root" | "displaced") {
                packages[""]["dependencies"]["ch"] = json!("1");
            }
            if case == "displaced" {
                packages["node_modules/a"]["dependencies"]["util"] = json!("1");
            }
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = plugin.edges_out["util"].clone();
            let promoted = tree.promote_optional_peer(&peer).is_some();
            assert_eq!(promoted, matches!(case, "retained" | "root"));
            assert_eq!(tree.inventory.get(nested).is_none(), promoted);
            let dep = tree.inventory.get(child).unwrap();
            assert_eq!(dep.edges_in.len(), if case == "displaced" { 2 } else { 1 });
            let from = if case == "root" { "" } else { slot };
            assert!(dep.edges_in.iter().any(|(source, _)| source == from));
        }
    }
}

// npm/cli 7acc3775 place-dep.js and calc-dep-flags.js. npm 11.21.3
// recalculates the entire retained chain when its last production owner
// disappears during #findHoistableNode promotion.
#[cfg(test)]
#[test]
fn promoted_optional_peer_reclassifies_a_retained_root_chain() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let nested = "node_modules/b/node_modules/util";
    for field in [
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"a":"1","b":"1","plugin":"1"},(field):{"ch":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0","dependencies":{"ch":"1"}},
                (nested):{"version":"2.0.0"},
                "node_modules/ch":{"version":"1.0.0","dependencies":{"deep":"1"}},
                "node_modules/deep":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = plugin.edges_out["util"].clone();
        tree.promote_optional_peer(&peer).unwrap();
        assert!(tree.inventory.get(nested).is_none());
        let flags = tree.calc_dep_flags(Default::default());
        for path in ["node_modules/ch", "node_modules/deep"] {
            assert_eq!(flags[path].dev, field == "devDependencies");
            assert_eq!(flags[path].optional, field == "optionalDependencies");
            assert_eq!(flags[path].peer, field == "peerDependencies");
            assert!(!flags[path].extraneous);
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode. With a
// broad root peer range npm 11.21.3 promotes the plugin's compatible
// provider without fetching, even for an optional direct peer.
#[cfg(test)]
#[test]
fn promoted_provider_can_share_a_direct_peer_range() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    for optional in [false, true] {
        for field in ["dependencies", "optionalDependencies"] {
            for range in ["1 || 2", "1"] {
                let lock = Shrinkwrap::from_json(json!({
                    "lockfileVersion":3,"packages":{
                        "":{
                            "name":"root","dependencies":{"b":"1","plugin":"1"},
                            "peerDependencies":{"util":range},
                            "peerDependenciesMeta":{"util":{"optional":optional}}
                        },
                        "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                        "node_modules/plugin":{
                            "version":"1.0.0","peerDependencies":{"util":"2"},
                            "peerDependenciesMeta":{"util":{"optional":true}}
                        },
                        (slot):{"version":"1.0.0"},
                        (nested):{"version":"2.0.0"}
                    }
                }))
                .unwrap();
                let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
                let plugin = tree.inventory.get("node_modules/plugin").unwrap();
                let peer = plugin.edges_out["util"].clone();
                let moved = tree.promote_optional_peer(&peer).is_some();
                assert_eq!(moved, range == "1 || 2");
                assert_eq!(tree.inventory.get(nested).is_none(), moved);
                let provider = tree.inventory.get(slot).unwrap();
                assert_eq!(provider.version(), if moved { "2.0.0" } else { "1.0.0" });
                assert!(tree.edge_valid(&tree.root().unwrap().edges_out["util"]));
                if moved {
                    let flags = tree.calc_dep_flags(Default::default())[slot];
                    assert_eq!(flags.optional, optional && field == "optionalDependencies");
                    assert!(!flags.peer && !flags.dev && !flags.extraneous);
                }
            }
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode. npm 11.21.3 makes no manifest
// request for the winner unless a prior owner needs a replacement.
#[cfg(test)]
#[test]
fn stale_direct_optional_peer_can_promote_a_shared_nested_provider() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    for field in ["dependencies", "optionalDependencies"] {
        for (peer, owner, promote) in [
            ("2", None, true),
            ("2", Some("1 || 2"), true),
            ("2", Some("1"), false),
            ("3", None, false),
            ("1 || 2", None, false),
        ] {
            let mut packages = json!({
                "":{
                    "name":"root","dependencies":{"b":"1"},
                    "peerDependencies":{"util":peer},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                (slot):{"version":"1.0.0"},
                (nested):{"version":"2.0.0"}
            });
            if let Some(range) = owner {
                packages[""]["dependencies"]["a"] = json!("1");
                packages["node_modules/a"] = json!({
                    "version":"1.0.0","dependencies":{"util":range}
                });
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let request = tree.root().unwrap().edges_out["util"].clone();
            assert_eq!(tree.promote_optional_peer(&request).is_some(), promote);
            assert_eq!(tree.inventory.get(nested).is_none(), promote);
            let node = tree.inventory.get(slot).unwrap();
            assert_eq!(node.version(), if promote { "2.0.0" } else { "1.0.0" });
            if promote {
                assert!(tree.edge_valid(&tree.root().unwrap().edges_out["util"]));
                let flags = tree.calc_dep_flags(Default::default())[slot];
                assert_eq!(
                    flags.optional,
                    owner.is_none() && field == "optionalDependencies"
                );
                assert!(!flags.dev && !flags.peer && !flags.extraneous);
            }
        }
    }
}

// Keep the alias identity guard when applying #findHoistableNode to
// old locks. A matching version alone cannot establish the new source.
#[cfg(test)]
#[test]
fn a_stale_alias_does_not_authorize_a_different_peer_request() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{
                "name":"root","dependencies":{"b":"1"},
                "peerDependencies":{"util":"npm:@org/expected@2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"npm:@org/other@2"}},
            (slot):{"name":"removed-old","version":"1.0.0"},
            (nested):{"name":"@org/other","version":"2.0.0"}
        }
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let peer = tree.root().unwrap().edges_out["util"].clone();
    let conflict = tree.root_peer_conflict(slot, &[], &Default::default());
    assert!(conflict.is_none());
    assert!(tree.promote_peer_pin(&peer, true).is_none());
    assert_eq!(
        tree.inventory.get(slot).unwrap().package_name(),
        "removed-old"
    );
    assert_eq!(
        tree.inventory.get(nested).unwrap().package_name(),
        "@org/other"
    );
}

// #findHoistableNode's pre-prune shortcut can ignore a stale alias
// only when every independent private owner names the same package.
#[cfg(test)]
#[test]
fn competing_alias_identities_still_require_ordinary_resolution() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let slot = "node_modules/util";
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{
                "name":"root","dependencies":{"b":"1","c":"1"},
                "peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            (slot):{"name":"removed-old","version":"1.0.0"},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"npm:one@2"}},
            "node_modules/c":{"version":"1.0.0","dependencies":{"util":"npm:two@2"}},
            "node_modules/b/node_modules/util":{"name":"one","version":"2.0.0"},
            "node_modules/c/node_modules/util":{"name":"two","version":"2.0.0"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let conflict = tree.root_peer_conflict(slot, &[], &Default::default());
    assert!(conflict.is_none());
}

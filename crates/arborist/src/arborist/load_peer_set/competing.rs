//! Resolve disjoint peer sets across a package and its dependency (#3933).
//! Both consumers must see the same providers: nesting a second provider
//! directly inside a peer consumer would violate the peer contract.
use crate::{Edge, EdgeType, Error, Node, Tree};
use modpkg_node_semver::Range;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

impl Tree {
    fn sole_entry(&self, node: &Node) -> Option<(&Node, &Edge)> {
        let [(from, name)] = node.edges_in.as_slice() else {
            return None;
        };
        let owner = self.inventory.get(from)?;
        let edge = owner.edges_out.get(name)?;
        self.edge_valid(edge).then_some((owner, edge))
    }

    fn sole_owner(&self, node: &Node) -> Option<&Node> {
        let (owner, edge) = self.sole_entry(node)?;
        (edge.kind == EdgeType::Prod).then_some(owner)
    }

    fn project_parent(&self, child: &Node) -> Option<&Node> {
        use EdgeType::{Dev, Optional, Prod};

        let (owner, request) = self.sole_entry(child)?;
        let (root, entry) = self.sole_entry(owner)?;
        (root.location.is_empty()
            && matches!(entry.kind, Prod | Dev | Optional)
            && matches!(request.kind, Prod | Optional)
            && owner.target.is_none()
            && child.target.is_none())
        .then_some(owner)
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
        if !edge.peer()
            || self.edge_valid(edge)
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
        let Some(parent) = owner.in_node_modules() else {
            return false;
        };
        if !owner.location.starts_with("node_modules/")
            || owner.target.is_some()
            || target.in_node_modules() != Some(owner.location.as_str())
            || self.inventory.nodes[""].has_overrides()
            || target.name != target.package_name()
        {
            return false;
        }
        let outer = self.placement_child(parent, &edge.name);
        // A nested install can have a private peer several levels down.
        // A provider above that owner requires a separate placement walk.
        if !parent.is_empty() && self.resolve(parent, &edge.name).is_some() {
            return false;
        }
        let sibling = |node: &Node| {
            let [(from, key)] = node.edges_in.as_slice() else {
                return false;
            };
            // A present optional consumer anchors a peer just like a
            // production consumer. Its optional flag remains independent.
            from == &owner.location
                && owner.edges_out.get(key).is_some_and(|request| {
                    matches!(request.kind, EdgeType::Prod | EdgeType::Optional)
                        && self.edge_valid(request)
                })
                && node.target.is_none()
                && node.edges_out.values().all(|request| {
                    request.name == edge.name
                        || pending_child(request)
                        || request.kind == EdgeType::Prod && self.edge_valid(request)
                })
        };
        let anchored = |node: &Node| {
            node.edges_in.iter().any(|(from, name)| {
                let other = &self.inventory.nodes[from];
                let request = &other.edges_out[name];
                sibling(other)
                    && request.peer()
                    && (!request.optional() || node.requested_optional_peer)
                    && self.edge_valid(request)
                    && other.in_node_modules() == node.in_node_modules()
                    && (outer.is_some_and(|top| node.location == top.location)
                        || self.competing_peer(edge, other))
            })
        };
        // A depth-limited install has only the owner's private slot.
        // If an outer slot exists it must be fixed by its own consumer.
        if outer.is_some_and(|top| top.target.is_some() || !anchored(top)) {
            return false;
        }
        // An installed optional sibling constrains placement just like a
        // required one. A required peer still clears its optional flag.
        if let Some(request) = owner.edges_out.get(&edge.name) {
            return matches!(request.kind, EdgeType::Prod | EdgeType::Optional)
                && request.to == edge.to
                && self.edge_valid(request)
                && (modpkg_node_semver::intersects(&request.spec, &edge.spec) == Ok(false)
                    || request.kind == EdgeType::Prod
                        && (outer.is_none() || !edge.optional())
                        && anchored(target));
        }
        // When two advisory versions were requested alongside a
        // required peer, the first private consumer fixes the remaining
        // slot. Its optional status does not free a third placement.
        anchored(target)
            || outer.is_some_and(|top| top.requested_optional_peer)
                && target.edges_in.iter().any(|(from, name)| {
                    let other = &self.inventory.nodes[from];
                    let request = &other.edges_out[name];
                    sibling(other)
                        && other.in_node_modules() == target.in_node_modules()
                        && request.peer()
                        && request.optional() != edge.optional()
                        && self.edge_valid(request)
                        && modpkg_node_semver::intersects(&request.spec, &edge.spec) == Ok(false)
                })
    }

    // #loadPeerSet: a package and its own child cannot split an
    // advisory and a mandatory peer by nesting the latter provider
    // inside the advisory consumer. Return true only for the losing
    // edge, so a repair and the resulting warning stay distinct.
    pub(crate) fn project_advisory_conflict(&self, edge: &Edge) -> bool {
        if !edge.peer() || edge.override_key.is_some() || self.edge_valid(edge) {
            return false;
        }
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return false;
        };
        if target.in_node_modules() != Some("")
            || target.target.is_some()
            || target.name != target.package_name()
            || !target.edges_out.is_empty()
            || target.edges_in.len() != 2
            || self.inventory.nodes[""].has_overrides()
        {
            return false;
        }
        let Some((from, key)) = target.edges_in.iter().find(|(from, _)| from != &edge.from) else {
            return false;
        };
        let other = &self.inventory.nodes[from].edges_out[key];
        let (parent, child) = if edge.optional() {
            (edge, other)
        } else {
            (other, edge)
        };
        if parent.kind != EdgeType::PeerOptional
            || child.kind != EdgeType::Peer
            || other.override_key.is_some()
            || !self.edge_valid(other)
            || modpkg_node_semver::intersects(&edge.spec, &other.spec) != Ok(false)
        {
            return false;
        }
        let plugin = &self.inventory.nodes[&child.from];
        self.project_parent(plugin)
            .is_some_and(|owner| owner.location == parent.from)
    }

    // #loadPeerSet: two mandatory consumers can hold a provider
    // against a direct parent's advisory. Unlike the single-child
    // repair, displacing it would invalidate multiple peer sets.
    pub(super) fn shared_child_provider(&self, edge: &Edge) -> bool {
        if edge.kind != EdgeType::PeerOptional
            || edge.override_key.is_some()
            || self.edge_valid(edge)
            || self.inventory.nodes[""].has_overrides()
        {
            return false;
        }
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return false;
        };
        target.in_node_modules() == Some("")
            && target.target.is_none()
            && target.name == target.package_name()
            && target.edges_out.is_empty()
            && target.edges_in.len() >= 3
            && target.edges_in.iter().all(|(from, key)| {
                if from == &edge.from {
                    return key == &edge.name;
                }
                let plugin = &self.inventory.nodes[from];
                let child = &plugin.edges_out[key];
                child.kind == EdgeType::Peer
                    && child.override_key.is_none()
                    && self.edge_valid(child)
                    && modpkg_node_semver::intersects(&child.spec, &edge.spec) == Ok(false)
                    && self
                        .project_parent(plugin)
                        .is_some_and(|owner| owner.location == edge.from)
            })
    }

    // A direct project dependency takes precedence over the peer request
    // of its own transitive dependency.
    pub(super) fn project_peer_wins(&self, edge: &Edge) -> bool {
        let Some(child) = self.inventory.get(&edge.from) else {
            return false;
        };
        self.project_parent(child)
            .is_some_and(|owner| self.competing_peer(edge, owner))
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
        // Relocation rewrites the owner of each pending ordinary
        // request. Keep bound or bundled subtrees at their original slot.
        if !child.edges_out.values().any(Edge::peer)
            || !child.edges_out.values().all(|edge| {
                if edge.peer() {
                    self.project_peer_wins(edge)
                } else {
                    child.pending_manifest() && pending_child(edge)
                }
            })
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

// Unplaced ordinary children run from the new location. Existing
// bindings and additional peers require a separate group walk.
fn pending_child(edge: &Edge) -> bool {
    matches!(edge.kind, EdgeType::Prod | EdgeType::Optional)
        && edge.to.is_none()
        && Range::parse(&edge.spec).is_ok()
}

impl Node {
    // Before the ordinary queue runs, replacing a fresh provider can
    // change its declared dependencies. Never discard a bound child,
    // a bundled dependency or a nested shrinkwrap.
    pub(crate) fn has_only_pending_dependencies(&self) -> bool {
        self.pending_manifest() && self.edges_out.values().all(pending_child)
    }

    pub(crate) fn pending_peer_consumer(&self, peer: &str) -> bool {
        self.pending_manifest()
            && self
                .edges_out
                .values()
                .all(|edge| edge.name == peer || pending_child(edge))
    }

    fn pending_manifest(&self) -> bool {
        self.package["hasShrinkwrap"] != true
            && self.package["bundleDependencies"].is_null()
            && self.package["bundledDependencies"].is_null()
    }
}

// Compare the normalized comparator sets without changing the raw
// spec used for manifest requests or the lock. Invalid specs cannot
// compare equal just because both failed to parse.
fn same_range(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let (Ok(a), Ok(b)) = (Range::parse(left), Range::parse(right)) else {
        return false;
    };
    a.format() == b.format()
}

#[derive(Default)]
struct SiblingMoves {
    moves: BTreeMap<String, String>,
    deferred: HashMap<String, BTreeMap<String, String>>,
    displaced: Vec<(String, String)>,
}

struct SiblingPlacement {
    preferred: usize,
    moves: BTreeMap<String, String>,
    optional_provider: Option<String>,
    private_anchor: Option<(usize, BTreeMap<String, String>)>,
    retired: Option<String>,
}

impl Tree {
    // #loadPeerSet has already looked ahead through the new provider.
    // A new peer may be missing or already provided by a compatible
    // parent or project pin visible from the replacement's final slot.
    // A private replacement can shadow a project-only pin without
    // displacing existing consumers. This also applies to an advisory
    // peer when the normal queue rechecks the conflicting provider.
    fn pending_replacement(&self, owner: &Node, candidate: &Node) -> bool {
        let root = &self.inventory.nodes[""];
        candidate.pending_manifest()
            && candidate.edges_out.values().all(|edge| {
                if !edge.peer() {
                    return pending_child(edge);
                }
                if edge.to.is_some() || Range::parse(&edge.spec).is_err() {
                    return false;
                }
                let pin = owner
                    .edges_out
                    .get(&edge.name)
                    .or_else(|| root.edges_out.get(&edge.name));
                let Some(slot) = self.resolve(&candidate.location, &edge.name) else {
                    return pin.is_none();
                };
                pin.is_some_and(|request| {
                    request.kind == EdgeType::Prod
                        && request.to.as_deref() == Some(slot.as_str())
                        && self.edge_valid(request)
                        && self.inventory.get(&slot).is_some_and(|node| {
                            let shadow = request.from.is_empty()
                                && node.edges_in.len() == 1
                                && candidate.in_node_modules() == Some(owner.location.as_str());
                            node.target.is_none()
                                && node.name == node.package_name()
                                && (node.dep_valid(&edge.spec) || shadow)
                        })
                })
            })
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
        let pin = owner.edges_out.get(&provider.name)?;
        let destination = child_location("", &consumer.name);
        if inner != child_location("", &provider.name)
            || outer != destination && outer != child_location(&owner.location, &consumer.name)
            || provider.target.is_some()
            || consumer.target.is_some()
            || !self.links_in(inner).is_empty()
            || !self.links_in(outer).is_empty()
            || root.edges_out.contains_key(&consumer.name)
            || root.edges_out.contains_key(&provider.name)
            || owner.bundles(&provider.name)
            || owner.bundles(&consumer.name)
            || pin.kind != EdgeType::Prod
            || pin.to.as_deref() != Some(inner)
            || !self.edge_valid(pin)
            || self.sole_owner(consumer)?.location != owner.location
            || peer.kind != EdgeType::Peer
            || peer.to.as_deref() != Some(inner)
            || self.edge_valid(peer)
            || modpkg_node_semver::intersects(&pin.spec, &peer.spec) != Ok(false)
            || !consumer.pending_peer_consumer(&peer.name)
            || provider
                .edges_in
                .iter()
                .any(|(from, _)| from != &owner.location && from != outer)
            || !provider.edges_out.values().any(Edge::peer)
            || provider.edges_out.values().any(|edge| {
                !(edge.kind == EdgeType::Peer && edge.to.is_none() || pending_child(edge))
            })
        {
            return None;
        }
        let mut moves = BTreeMap::new();
        moves.insert(
            inner.to_owned(),
            child_location(&owner.location, &provider.name),
        );
        if outer != destination {
            moves.insert(outer.to_owned(), destination);
        }
        Some(moves)
    }

    // #loadPeerSet checks the parent's conflicting request even
    // when its provider has no peers of its own. Keep the explicit
    // request private and leave the root free for the consumer's peer.
    fn split_ordinary_provider(
        &self,
        group: &super::PeerSet,
        owner: &Node,
        peers: &VecDeque<String>,
        start: usize,
    ) -> Option<SiblingPlacement> {
        use crate::can_place_dep::child_location;
        use crate::EdgeType::{Optional, Prod};

        let root = self.root()?;
        // A broad consumer may have already accepted the parent's pin.
        // Resolve the unsatisfied peer first when it can satisfy every
        // sibling, regardless of their order in the dependency step.
        let (preferred, peer) = peers.iter().enumerate().skip(start).find_map(|(i, loc)| {
            let consumer = self.inventory.get(loc)?;
            let edge = consumer.edges_out.values().find(|edge| edge.peer())?;
            (!self.edge_valid(edge)).then_some((i, edge))
        })?;
        let request = owner.edges_out.get(&peer.name)?;
        let provider = self.inventory.get(request.to.as_deref()?)?;
        let ordinary = |node: &Node| {
            node.target.is_none()
                && node.name == node.package_name()
                && !node.inert()
                && node.errors.is_empty()
                && node.package["inBundle"] != true
        };
        if self.original.is_some()
            || owner.bundles(&peer.name)
            || !ordinary(owner)
            || !ordinary(provider)
            || !provider.edges_out.values().all(pending_child)
            || provider.in_node_modules() != Some("")
            || !matches!(request.kind, Prod | Optional)
            || !self.edge_valid(request)
            || root.edges_out.contains_key(&peer.name)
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
                || !node.pending_peer_consumer(&peer.name)
                || !edge.peer()
                || edge.to != request.to
                || !matches!(sibling.kind, Prod | Optional)
                || sibling.to.as_deref() != Some(location.as_str())
                || !self.edge_valid(sibling)
                || root.edges_out.contains_key(&node.name)
                || !self.links_in(location).is_empty()
            {
                return None;
            }
            if same_range(&edge.spec, &peer.spec) {
                if self.edge_valid(edge) {
                    return None;
                }
            } else if peer.optional()
                || edge.optional()
                || !modpkg_node_semver::subset_with(&peer.spec, &edge.spec, Default::default())
                    .unwrap_or(false)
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
        // #loadPeerSet can refine a broad parent request to the
        // manifest already selected for the peer. Only retire a fresh
        // provider whose children are still pending and whose consumers
        // accept the new pin.
        let mut retired = None;
        if modpkg_node_semver::intersects(&request.spec, &peer.spec).ok()? {
            if !provider.has_only_pending_dependencies()
                || self.inventory.iter().any(|(loc, _)| {
                    loc.strip_prefix(&provider.location)
                        .is_some_and(|suffix| suffix.starts_with("/node_modules/"))
                })
            {
                return None;
            }
            if optional {
                // An optional peer has no lookahead manifest. Whether
                // the parent pin is required or optional, it must
                // accept every possible result before we retire it.
                if !modpkg_node_semver::subset_with(&peer.spec, &request.spec, Default::default())
                    .unwrap_or(false)
                {
                    return None;
                }
                retired = Some(provider.location.clone());
            } else {
                let key = (peer.name.clone(), peer.spec.clone());
                let pkg = group.manifests.get(&key)?;
                let candidate = Node::new(&provider.location, pkg.clone()).ok()?;
                if !ordinary(&candidate)
                    || !self.pending_replacement(owner, &candidate)
                    || !candidate.dep_valid(&peer.spec)
                {
                    return None;
                }
                // Intersecting ranges need not select compatible versions.
                // If neither selected version is shared, keep the parent's
                // provider private and let the peer take the outer slot.
                if candidate.dep_valid(&request.spec) {
                    retired = Some(provider.location.clone());
                }
            }
        }
        // #8726: no-save still hoists the consumer but leaves its
        // advisory peer invalid unless an explicit edit requests repair.
        if retired.is_none() && (!optional || !self.trust_optional_peers) {
            moves.insert(
                provider.location.clone(),
                child_location(&owner.location, &provider.name),
            );
        }
        Some(SiblingPlacement {
            preferred,
            moves,
            optional_provider: optional.then(|| peer.name.clone()),
            private_anchor: None,
            retired,
        })
    }

    // #loadPeerSet: a required peer can introduce a conflict with
    // an optional peer in the same step, even without a parent request.
    // Resolve the newly requested optional provider at the outer slot.
    fn split_missing_peer(
        &self,
        owner: &Node,
        peers: &VecDeque<String>,
        start: usize,
    ) -> Option<SiblingPlacement> {
        if self.original.is_some() || self.trust_optional_peers || peers.len() - start < 2 {
            return None;
        }
        let name = peers.iter().skip(start).find_map(|loc| {
            let node = self.inventory.get(loc)?;
            let edge = node.edges_out.values().next()?;
            (edge.kind == EdgeType::PeerOptional).then_some(&edge.name)
        })?;
        if owner.edges_out.contains_key(name)
            || self.inventory.nodes[""].edges_out.contains_key(name)
        {
            return None;
        }
        let mut required = Vec::new();
        let mut advisory = Vec::new();
        for (index, location) in peers.iter().enumerate().skip(start) {
            let node = self.inventory.get(location)?;
            let edge = node.edges_out.get(name)?;
            if node.in_node_modules() != Some("")
                || node.target.is_some()
                || node.edges_out.len() != 1
                || node.name != node.package_name()
                || owner.bundles(&node.name)
                || self.sole_owner(node)?.location != owner.location
                || edge.to.is_some()
                || !edge.peer()
            {
                return None;
            }
            if edge.optional() {
                advisory.push((index, edge));
            } else {
                required.push((index, edge));
            }
        }
        // Only a conflicting optional peer can displace the required
        // provider. Matching advisory consumers follow that provider.
        let initial = required.first()?.1;
        let (outer, optional) = advisory
            .iter()
            .copied()
            .find(|(_, edge)| !same_range(&edge.spec, &initial.spec))?;
        // A flexible sibling accepting both disjoint peer versions can
        // stay with the advisory consumer. Its required edge then keeps
        // the outer version in the lock on subsequent installs.
        if let Some((_, narrow)) = required.iter().copied().find(|(_, edge)| {
            modpkg_node_semver::intersects(&edge.spec, &optional.spec) == Ok(false)
        }) {
            required.retain(|(_, edge)| {
                let accepts = |spec: &str| {
                    modpkg_node_semver::subset_with(spec, &edge.spec, Default::default())
                        .unwrap_or(false)
                };
                !accepts(&optional.spec) || !accepts(&narrow.spec)
            });
        }
        let &(first, request) = required.first()?;
        if modpkg_node_semver::intersects(&request.spec, &optional.spec) != Ok(false) {
            return None;
        }
        // #325: a second disjoint required group can take the private
        // slot unless it requests the version already claimed by the
        // optional peer. Later consumers have no third slot.
        let (mut anchor, inner) = required
            .iter()
            .copied()
            .find(|(_, edge)| !same_range(&edge.spec, &request.spec))
            .filter(|(_, edge)| !same_range(&edge.spec, &optional.spec))
            .unwrap_or((first, request));
        if modpkg_node_semver::intersects(&inner.spec, &optional.spec) != Ok(false) {
            return None;
        }
        let mut moves = BTreeMap::new();
        let mut deferred = BTreeMap::new();
        for (index, edge) in advisory {
            if same_range(&edge.spec, &optional.spec) {
                continue;
            }
            if !same_range(&edge.spec, &inner.spec) {
                if required.len() != 1
                    || peers.len() - start != 3
                    || modpkg_node_semver::intersects(&edge.spec, &inner.spec) != Ok(false)
                    || modpkg_node_semver::intersects(&edge.spec, &optional.spec) != Ok(false)
                {
                    return None;
                }
                // With a single required peer, the first remaining
                // sibling gets the private provider in queue order.
                anchor = anchor.min(index);
            }
            let node = self.inventory.get(&edge.from)?;
            let dest = crate::can_place_dep::child_location(&owner.location, &node.name);
            moves.insert(edge.from.clone(), dest);
        }
        for (_, edge) in required {
            if !same_range(&edge.spec, &inner.spec)
                && modpkg_node_semver::intersects(&edge.spec, &inner.spec) != Ok(false)
            {
                return None;
            }
            let node = self.inventory.get(&edge.from)?;
            let dest = crate::can_place_dep::child_location(&owner.location, &node.name);
            if same_range(&edge.spec, &optional.spec) {
                deferred.insert(edge.from.clone(), dest);
            } else {
                moves.insert(edge.from.clone(), dest);
            }
        }
        Some(SiblingPlacement {
            preferred: outer,
            moves,
            optional_provider: Some(optional.name.clone()),
            private_anchor: Some((anchor, deferred)),
            retired: None,
        })
    }

    // With no parent request, the first contiguous group takes the
    // root. The next disjoint group needs a private provider before
    // any later consumer of the original version can move.
    fn plan_missing_siblings(&self, parent: &str, group: &[&Edge], plan: &mut SiblingMoves) {
        use crate::can_place_dep::child_location;

        let first = group[0].spec.as_str();
        let Some(split) = group.iter().position(|edge| !same_range(&edge.spec, first)) else {
            return;
        };
        let second = group[split].spec.as_str();
        if modpkg_node_semver::intersects(first, second) != Ok(false)
            || group[split..].iter().any(|edge| {
                !same_range(&edge.spec, first)
                    && !same_range(&edge.spec, second)
                    && (modpkg_node_semver::intersects(&edge.spec, second) != Ok(false)
                        || modpkg_node_semver::intersects(&edge.spec, first) != Ok(false))
            })
        {
            return;
        }
        for edge in &group[split..] {
            let target = child_location(parent, &self.inventory.nodes[&edge.from].name);
            if same_range(&edge.spec, first) {
                let anchor = &self.inventory.nodes[&group[split].from];
                plan.deferred
                    .entry(child_location(parent, &anchor.name))
                    .or_default()
                    .insert(edge.from.clone(), target);
            } else {
                plan.moves.insert(edge.from.clone(), target);
            }
        }
    }

    fn plan_declared_siblings(
        &self,
        source: &Node,
        name: &str,
        group: &[&Edge],
        strict: bool,
        plan: &mut SiblingMoves,
    ) -> Result<(), Error> {
        use crate::can_place_dep::child_location;

        let parent = source.location.as_str();
        if group.len() > 2 && self.original.is_some() {
            return Ok(());
        }
        let provider = child_location("", name);
        let Some(request) = source.edges_out.get(name) else {
            return Ok(());
        };
        if request.peer() || request.to.as_deref() != Some(&provider) {
            return Ok(());
        }
        let host = &self.inventory.nodes[&provider];
        let mut owners = HashSet::from([parent]);
        let movable = host.edges_out.is_empty()
            || self.original.is_none()
                && !source.bundles(name)
                && host.edges_out.values().all(pending_child);
        if !movable
            || group
                .iter()
                .any(|edge| edge.to != request.to || !owners.insert(edge.from.as_str()))
            || host.edges_in.len() != group.len() + 1
        {
            return Ok(());
        }
        // A broad parent can follow either peer. npm gives the first
        // consumer the outer slot and lets the second share the parent's
        // private provider, regardless of which version arrived first.
        let first = group[0];
        if let Some(split) = group
            .iter()
            .position(|edge| !same_range(&edge.spec, &first.spec))
        {
            let second = group[split];
            let covers = |edge: &&Edge| {
                !edge.optional()
                    && modpkg_node_semver::subset_with(
                        &edge.spec,
                        &request.spec,
                        Default::default(),
                    )
                    .unwrap_or(false)
            };
            let first_matches = self.edge_valid(first);
            let second_matches = self.edge_valid(second);
            // If neither matches the initial leaf, the second peer can
            // replace it in the private slot. All incoming ranges there
            // accept that replacement, even when it is a downgrade.
            let replace_leaf = !first_matches && !second_matches && host.edges_out.is_empty();
            if self.original.is_none()
                && request.kind == EdgeType::Prod
                && (first_matches != second_matches || replace_leaf)
                && group[split..].iter().all(|edge| {
                    same_range(&edge.spec, &second.spec)
                        || self.inventory.nodes[&edge.from].edges_out.len() == 1
                            && modpkg_node_semver::intersects(&edge.spec, &second.spec) == Ok(false)
                })
                && group.iter().all(covers)
                && modpkg_node_semver::intersects(&first.spec, &second.spec) == Ok(false)
            {
                if !first_matches {
                    plan.moves.insert(provider, child_location(parent, name));
                }
                for (index, edge) in group.iter().enumerate() {
                    let consumer = &self.inventory.nodes[&edge.from];
                    // Keep a later, incompatible sibling away from the
                    // private slot until its anchor can replace the initial
                    // selection. Otherwise the stale binding gets a vote.
                    let defer =
                        index > split && !second_matches && !same_range(&edge.spec, &second.spec);
                    if defer {
                        let anchor = &self.inventory.nodes[&second.from];
                        plan.deferred
                            .entry(child_location(parent, &anchor.name))
                            .or_default()
                            .insert(
                                child_location("", &consumer.name),
                                child_location(parent, &consumer.name),
                            );
                    }
                    let dest = if index < split || defer { "" } else { parent };
                    let target = child_location(dest, &consumer.name);
                    plan.moves.insert(edge.from.clone(), target);
                }
                return Ok(());
            }
        }
        // The first peer the parent cannot satisfy takes the root.
        // Consumers of the same range follow it, regardless of the
        // position of a compatible sibling in the dependency queue.
        let conflict = group.iter().find(|edge| {
            !(host.dep_valid(&edge.spec) || self.trust_optional_peers && edge.optional())
        });
        let Some(outer) = conflict else {
            // #8726: without saving, optional peers alone cannot
            // displace the ordinary provider or prevent hoisting.
            if self.trust_optional_peers && group.iter().any(|e| e.optional()) {
                for edge in group {
                    let consumer = &self.inventory.nodes[&edge.from];
                    let target = child_location("", &consumer.name);
                    plan.moves.insert(edge.from.clone(), target);
                }
            }
            return Ok(());
        };
        if group.iter().all(|edge| same_range(&edge.spec, &outer.spec))
            || group.iter().any(|edge| {
                !same_range(&edge.spec, &outer.spec)
                    && modpkg_node_semver::intersects(&edge.spec, &outer.spec) != Ok(false)
            })
        {
            return Ok(());
        }
        // A compatible optional peer can stay beside the owner's
        // provider. A disjoint optional group must still resolve
        // the provider it saw before that private placement.
        let optional = group.iter().any(|edge| edge.optional());
        // A third disjoint range cannot consume either placement.
        // Strict mode rejects that conflict even for an optional peer.
        let private_conflict = group
            .iter()
            .any(|edge| !same_range(&edge.spec, &outer.spec) && !self.edge_valid(edge));
        let advisory = optional
            && group
                .iter()
                .all(|edge| !same_range(&edge.spec, &outer.spec) || edge.optional());
        if advisory {
            let first = &self.inventory.nodes[&outer.from];
            let target = child_location("", &first.name);
            plan.displaced.push((target, name.to_owned()));
        }
        // #loadPeerSet checks each peer against the parent's
        // explicit provider before placement can separate them.
        if strict && (!advisory || private_conflict) && self.original.is_none() {
            return Err(Error::new("ERESOLVE", "could not resolve"));
        }
        plan.moves.insert(provider, child_location(parent, name));
        for edge in group {
            let dest = if same_range(&edge.spec, &outer.spec) {
                ""
            } else {
                parent
            };
            let consumer = &self.inventory.nodes[&edge.from];
            let target = child_location(dest, &consumer.name);
            plan.moves.insert(edge.from.clone(), target);
        }
        Ok(())
    }

    // In a depth-limited install these peers have only one eligible slot.
    // #loadPeerSet narrows a broad parent request to the first peer before
    // a later consumer can anchor the initially selected version.
    pub(in crate::arborist) fn private_peer_selection(
        &self,
        parent: &str,
        start: usize,
        group: &super::PeerSet,
        peers: &VecDeque<String>,
    ) -> Option<Node> {
        let owner = self.inventory.get(parent)?;
        let first = self.inventory.get(peers.get(start)?)?;
        let peer = first.edges_out.values().find(|edge| edge.peer())?;
        let pin = owner.edges_out.get(&peer.name)?;
        let host = self.inventory.get(pin.to.as_deref()?)?;
        if self.original.is_some()
            || !parent.starts_with("node_modules/")
            || self.inventory.nodes[""].has_overrides()
            || self.edge_valid(peer)
            || !matches!(pin.kind, EdgeType::Prod | EdgeType::Optional)
            || !self.edge_valid(pin)
            || owner.target.is_some()
            || owner.bundles(&peer.name)
            || host.inert()
            || host.package["inBundle"] == true
            || host.in_node_modules() != Some(parent)
            || host.target.is_some()
            || !host.has_only_pending_dependencies()
            || host.name != host.package_name()
            || !self.links_in(&host.location).is_empty()
            || host.edges_in.len() != peers.len() - start + 1
            || self.inventory.iter().any(|(loc, _)| {
                loc.strip_prefix(&host.location)
                    .is_some_and(|suffix| suffix.starts_with("/node_modules/"))
            })
        {
            return None;
        }
        let mut seen = HashSet::new();
        let mut shared_range = true;
        let mut optional = pin.optional();
        for location in peers.iter().skip(start) {
            let node = self.inventory.get(location)?;
            let request = node.edges_out.get(&peer.name)?;
            let sibling = owner.edges_out.get(&node.name)?;
            let same = same_range(&request.spec, &peer.spec);
            if !seen.insert(location)
                || node.in_node_modules() != Some(parent)
                || !node.pending_peer_consumer(&peer.name)
                || node.edges_in.len() != 1
                || sibling.to.as_deref() != Some(location.as_str())
                || !matches!(sibling.kind, EdgeType::Prod | EdgeType::Optional)
                || !self.edge_valid(sibling)
                || request.kind != EdgeType::Peer
                || request.to != pin.to
                || !same && modpkg_node_semver::intersects(&request.spec, &peer.spec) != Ok(false)
            {
                return None;
            }
            optional |= sibling.optional();
            shared_range &= same;
        }
        if optional && !shared_range {
            return None;
        }
        let key = (peer.name.clone(), peer.spec.clone());
        let next = Node::new(&host.location, group.manifests.get(&key)?.clone()).ok()?;
        (self.pending_replacement(owner, &next)
            && next.package_name() == host.package_name()
            && next.dep_valid(&pin.spec)
            && next.dep_valid(&peer.spec))
        .then_some(next)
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
        if let Some(moves) = group.after_provider.remove(parent) {
            // A later sibling can still resolve the old root provider.
            // Place the private provider before moving that sibling so
            // checkCanPlaceNoCurrent never needs to ignore a valid edge.
            if moves.keys().all(|from| {
                self.inventory.get(from).is_some_and(|node| {
                    node.edges_in.len() == 1 && node.edges_out.len() == 1 && peers.contains(from)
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
        if let Some(grouping) = self
            .split_ordinary_provider(group, source, peers, start)
            .or_else(|| self.split_missing_peer(source, peers, start))
        {
            if strict && grouping.optional_provider.is_none() && grouping.retired.is_none() {
                return Err(Error::new("ERESOLVE", "could not resolve"));
            }
            if grouping.moves.is_empty() {
                if grouping.retired.is_none() {
                    return Ok(false);
                }
            } else if !self.relocate_peer_set(grouping.moves, peers, pending) {
                return Ok(false);
            }
            let refine = grouping.retired.is_some();
            if let Some(slot) = grouping.retired {
                self.inventory.delete(&slot);
                self.resolve_edges();
            }
            let outer = grouping.preferred;
            peers.swap(start, outer);
            if let Some(name) = grouping
                .optional_provider
                .filter(|_| refine || !self.trust_optional_peers)
            {
                group.displaced.insert(peers[start].clone(), name);
                if let Some((anchor, deferred)) = grouping.private_anchor {
                    let index = if anchor == start { outer } else { anchor };
                    peers.swap(start + 1, index);
                    if !deferred.is_empty() {
                        group
                            .after_provider
                            .insert(peers[start + 1].clone(), deferred);
                    }
                }
            }
            return Ok(true);
        }
        if peers.len() - start == 1 {
            return Ok(false);
        }
        if peers.len() - start == 2 {
            for (inner, outer) in [(start, start + 1), (start + 1, start)] {
                if let Some(moves) = self.split_provider(source, &peers[inner], &peers[outer]) {
                    if strict && self.original.is_none() {
                        return Err(Error::new("ERESOLVE", "could not resolve"));
                    }
                    if !self.relocate_peer_set(moves, peers, pending) {
                        return Ok(false);
                    }
                    // Place the outer provider first, so its peers constrain
                    // the remaining group while resolving its dependencies.
                    peers.swap(start, outer);
                    group.outer_entries.insert(peers[start].clone());
                    return Ok(true);
                }
            }
        }
        let mut groups = HashMap::<&str, Vec<&Edge>>::new();
        for location in peers.iter().skip(start) {
            let Some(consumer) = self.inventory.get(location) else {
                continue;
            };
            if let Some(peer) = consumer.edges_out.values().find(|edge| edge.peer()) {
                let explicit_sibling =
                    self.original.is_none() && source.edges_out.contains_key(&peer.name);
                let movable = consumer.edges_out.len() == 1
                    || explicit_sibling
                        && !source.bundles(&consumer.name)
                        && consumer
                            .edges_out
                            .values()
                            .all(|edge| edge.name == peer.name || pending_child(edge));
                if (!peer.optional() || explicit_sibling)
                    && movable
                    && consumer.edges_in.len() == 1
                    && consumer.edges_in[0].0 == parent
                {
                    groups.entry(&peer.name).or_default().push(peer);
                }
            }
        }
        let mut plan = SiblingMoves::default();
        for (name, entries) in groups {
            if entries.len() < 2 {
                continue;
            }
            if source.edges_out.contains_key(name) {
                self.plan_declared_siblings(source, name, &entries, strict, &mut plan)?;
            } else if self.resolve(parent, name).is_none()
                && entries.iter().all(|edge| edge.to.is_none())
            {
                self.plan_missing_siblings(parent, &entries, &mut plan);
            }
        }
        plan.moves.retain(|from, to| from != to);
        let moved = self.relocate_peer_set(plan.moves, peers, pending);
        if moved {
            group.after_provider.extend(plan.deferred);
            group.displaced.extend(plan.displaced);
        }
        Ok(moved)
    }
}

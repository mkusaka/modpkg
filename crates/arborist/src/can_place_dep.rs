//! Placement checks for a candidate or a virtual peer group, from lib/can-place-dep.js.
mod group;
pub use group::{PeerConflict, PlacementReport};

use crate::{Edge, Node, Tree};
use modpkg_node_semver::compare;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Ok,
    Keep,
    Replace,
    Conflict,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CanPlaceDep {
    pub prefer_dedupe: bool,
    pub explicit_request: bool,
    pub force_peer_deps: bool,
}

pub(crate) fn child_location(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        format!("node_modules/{name}")
    } else {
        format!("{parent}/node_modules/{name}")
    }
}

// A virtual peer's source is not necessarily in the ideal inventory yet.
// Carry its accepted range with the request, including for peers of peers.
pub(crate) struct PeerConstraint {
    pub edge: Edge,
    pub blocked_at_root: bool,
    accept: Option<String>,
}

impl PeerConstraint {
    pub fn for_node(node: &Node) -> impl Iterator<Item = Self> + '_ {
        let peers = node.edges_out.values().filter(|e| e.peer());
        peers.map(move |edge| {
            let accept = node.package["acceptDependencies"][&edge.name].as_str();
            Self {
                edge: edge.clone(),
                blocked_at_root: false,
                accept: accept.map(str::to_owned),
            }
        })
    }

    pub fn satisfied_by(&self, provider: &Node) -> bool {
        peer_satisfied(&self.edge, provider, self.accept.as_deref())
    }
}

// A normalized child slot can be occupied by a differently spelled
// package. Node.satisfies(edge) still checks the exact requested name
// before considering either the primary or the accepted range.
fn peer_satisfied(edge: &Edge, provider: &Node, accept: Option<&str>) -> bool {
    provider.name == edge.name && provider.accepts_spec(&edge.spec, accept)
}

impl Node {
    // Arborist uses a CaseInsensitiveMap for both children and edgesOut.
    pub(crate) fn placement_edge(&self, name: &str) -> Option<&Edge> {
        self.edges_out.get(name).or_else(|| {
            let key = crate::case_insensitive_map::normalize(name);
            self.edges_out
                .values()
                .find(|edge| crate::case_insensitive_map::normalize(&edge.name) == key)
        })
    }

    pub(crate) fn accepts_peer(&self, edge: &Edge, provider: &Node) -> bool {
        let accept = self.package["acceptDependencies"][&edge.name].as_str();
        peer_satisfied(edge, provider, accept)
    }
}

impl Tree {
    // target.children is a CaseInsensitiveMap. Only direct children
    // occupy this slot, even when the request resolves to an ancestor.
    pub(crate) fn placement_child(&self, parent: &str, name: &str) -> Option<&Node> {
        let name = crate::case_insensitive_map::normalize(name);
        let mut location = child_location(parent, &name);
        let index = self.inventory.child_position(&mut location)?;
        self.inventory.nodes.get_index(index).map(|(_, node)| node)
    }
}

impl CanPlaceDep {
    /// The dependency, target and edge are mandatory in every build.
    ///
    /// ```compile_fail,E0061
    /// use modpkg_arborist::{CanPlaceDep, Tree};
    /// fn missing_dep(tree: &Tree) {
    ///     CanPlaceDep::default().check(tree);
    /// }
    /// ```
    ///
    /// ```compile_fail,E0061
    /// use modpkg_arborist::{CanPlaceDep, Node, Tree};
    /// fn missing_target(tree: &Tree, dep: &Node) {
    ///     CanPlaceDep::default().check(tree, dep);
    /// }
    /// ```
    ///
    /// ```compile_fail,E0061
    /// use modpkg_arborist::{CanPlaceDep, Node, Tree};
    /// fn missing_edge(tree: &Tree, target: &Node, dep: &Node) {
    ///     CanPlaceDep::default().check(tree, target, dep);
    /// }
    /// ```
    pub fn check(&self, tree: &Tree, target: &Node, edge: &Edge, dep: &Node) -> Placement {
        self.check_with_peer_override(tree, target, edge, dep, |_, _| false)
    }

    pub(crate) fn check_with_peer_override(
        &self,
        tree: &Tree,
        target: &Node,
        edge: &Edge,
        dep: &Node,
        allow_override: impl Fn(&Edge, &Node) -> bool,
    ) -> Placement {
        use Placement::*;
        let child = |name: &str| tree.placement_child(&target.location, name);
        let current = child(&edge.name);
        if !dep.errors.is_empty() {
            return if current.is_some() { Replace } else { Ok };
        }
        if let Some(declared) = target.placement_edge(&edge.name) {
            if declared.peer() && !tree.is_top_for_peers(target) {
                return Conflict;
            }
            // A virtual source can share the target's location. Only the
            // original request (or its queue clone) bypasses this constraint.
            if current.is_none() && declared != edge && !tree.satisfied_by(declared, dep) {
                return Conflict;
            }
        }
        // checkCanPlaceCurrent returns on identity before evaluating any
        // candidate peers. The same ordering applies in check_group.
        if let Some(installed) = current {
            if dep.matches_installed(installed, tree)
                && (tree.satisfied_by(edge, installed) || !tree.satisfied_by(edge, dep))
            {
                return if self.explicit_request || tree.changed_git_ref(edge, installed) {
                    Replace
                } else {
                    Keep
                };
            }
        }
        // A peer must resolve alongside its consumer. When an incompatible
        // provider is fixed at this level, the consumer has to stay deeper.
        let mut peer_conflict = false;
        for peer in dep.edges_out.values().filter(|e| e.peer()) {
            if let Some(provider) = child(&peer.name) {
                if !dep.accepts_peer(peer, provider) && !allow_override(peer, provider) {
                    // A direct project dependency can constrain a broad
                    // provider request. Keep the peer pending so the ideal
                    // queue can select a version satisfying every consumer.
                    let can_refine = edge.from.is_empty()
                        && target.location.is_empty()
                        && provider.target.is_none()
                        && target.placement_edge(&peer.name).is_some()
                        && provider.edges_in.iter().all(|(from, name)| {
                            // A root replacement removes the old consumer's
                            // peer edge. Only surviving constraints need to
                            // intersect the incoming peer range.
                            if current.is_some_and(|old| {
                                old.location == *from && !old.dep_valid(&edge.spec)
                            }) {
                                return true;
                            }
                            let constraint = &tree.inventory.nodes[from].edges_out[name].spec;
                            modpkg_node_semver::intersects(constraint, &peer.spec).unwrap_or(false)
                        });
                    let can_force = self.force_peer_deps
                        && target.location.is_empty()
                        && (edge.from.is_empty()
                            && tree.project_peer_conflict(dep, peer, provider)
                            || edge.kind == crate::EdgeType::Peer
                                && edge.override_key.is_none()
                                && dep.name == dep.package_name()
                                && dep.target.is_none()
                                && tree.forced_peer_group(&edge.from, peer, provider));
                    if !can_refine && !can_force {
                        peer_conflict = true;
                        break;
                    }
                }
            }
        }
        if let Some(current) = current {
            self.check_current(tree, target, edge, dep, current, peer_conflict)
        } else if peer_conflict {
            Conflict
        } else {
            self.check_no_current(tree, target, &edge.from, &edge.name, dep)
        }
    }

    fn check_current(
        &self,
        tree: &Tree,
        target: &Node,
        edge: &Edge,
        dep: &Node,
        current: &Node,
        peer_conflict: bool,
    ) -> Placement {
        use Placement::*;
        let dedupe = self.prefer_dedupe || edge.peer();
        let changed_ref = tree.changed_git_ref(edge, current);
        let satisfied = tree.satisfied_by(edge, current);
        if current.override_conflict(dep.override_context.as_ref()) {
            return Conflict;
        }
        // A conflict blocks the candidate, but the installed package may
        // still satisfy the request without introducing the candidate's peers.
        let keep = !changed_ref && satisfied && (!self.explicit_request || dedupe);
        if peer_conflict {
            return if keep { Keep } else { Conflict };
        }
        let try_replace = compare(dep.version(), current.version()).is_ok_and(|ord| ord.is_ge());
        let repair = edge.kind == crate::EdgeType::PeerOptional
            && edge.to.as_deref() == Some(current.location.as_str())
            && dep.edges_out.is_empty()
            && dep.name == dep.package_name()
            && tree.satisfied_by(edge, dep)
            && tree.project_advisory_conflict(edge);
        let can_replace = (try_replace || dedupe)
            && (repair || tree.can_replace_with(&current.location, dep, &[]));
        if try_replace && can_replace {
            return Replace;
        }
        if keep {
            return Keep;
        }
        if (dedupe && !try_replace && can_replace) || (!edge.peer() && target.location == edge.from)
        {
            return Replace;
        }
        Conflict
    }

    fn check_no_current(
        &self,
        tree: &Tree,
        target: &Node,
        source: &str,
        name: &str,
        dep: &Node,
    ) -> Placement {
        if target.location != source {
            if let Some(current) = tree.resolve(&target.location, name) {
                for (from, name) in &tree.inventory.nodes[&current].edges_in {
                    let other = &tree.inventory.nodes[from].edges_out[name];
                    // Node.isDescendantOf follows resolveParent through
                    // both package children and filesystem children.
                    let descendant = tree.ancestry(from).any(|n| n.location == target.location);
                    if descendant && tree.edge_valid(other) && !tree.satisfied_by(other, dep) {
                        return Placement::Conflict;
                    }
                }
            }
        }
        Placement::Ok
    }
}

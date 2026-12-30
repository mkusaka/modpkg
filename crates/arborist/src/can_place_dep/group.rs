//! Read-only virtual peer placement from npm/cli lib/can-place-dep.js.
use super::{CanPlaceDep, Placement};
use crate::{Edge, Error, Node, Tree};
use modpkg_node_semver::compare;
use std::collections::HashSet;

impl Placement {
    pub fn description(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Keep => "KEEP",
            Self::Conflict => "CONFLICT",
            Self::Replace => "REPLACE",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PeerConflict {
    pub edge: Edge,
    pub version: String,
    pub own: Placement,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PlacementReport {
    pub placement: Placement,
    pub own: Placement,
    pub conflicts: Vec<PeerConflict>,
}

impl PlacementReport {
    fn simple(placement: Placement) -> Self {
        Self {
            placement,
            own: placement,
            conflicts: vec![],
        }
    }
}

// CanPlaceDep evaluates peers recursively, but conflictChildren filters
// allChildren in breadth-first order. Keep sibling order at each depth.
#[derive(Default)]
struct PeerWalk {
    path: HashSet<String>,
    levels: Vec<Vec<PeerConflict>>,
}

impl PeerWalk {
    fn conflict(&mut self, conflict: PeerConflict) {
        let depth = self.path.len();
        if self.levels.len() < depth {
            self.levels.resize_with(depth, Vec::new);
        }
        self.levels[depth - 1].push(conflict);
    }
}

struct Check<'a> {
    policy: CanPlaceDep,
    tree: &'a Tree,
    group: &'a Tree,
    entry: &'a Edge,
    vulnerable: &'a dyn Fn(&Node) -> bool,
    members: Vec<&'a str>,
}

impl CanPlaceDep {
    /// Evaluate a preloaded virtual peer group without changing either graph.
    /// The entry and its peers are children of the virtual root. A caller
    /// without an audit report can pass a predicate that always returns false.
    pub fn check_group(
        &self,
        tree: &Tree,
        target: &Node,
        edge: &Edge,
        group: &Tree,
        vulnerable: impl Fn(&Node) -> bool,
    ) -> Result<PlacementReport, Error> {
        let check = Check {
            policy: *self,
            tree,
            group,
            entry: edge,
            vulnerable: &vulnerable,
            members: group
                .inventory
                .iter()
                .filter(|(_, n)| n.in_node_modules() == Some(""))
                .map(|(_, n)| n.name.as_str())
                .collect(),
        };
        let dep = check
            .candidate(&edge.name)
            .ok_or_else(|| Error::new("ENOENT", &edge.name))?;
        let deepest = tree
            .deepest_nesting_target(&edge.from, &edge.name)
            .ok_or_else(|| Error::new("ENOENT", &edge.from))?;
        let mut walk = PeerWalk::default();
        let mut report = check.visit(target, edge, dep, deepest, &mut walk);
        report.conflicts = walk.levels.into_iter().flatten().collect();
        Ok(report)
    }
}

impl Check<'_> {
    fn candidate(&self, name: &str) -> Option<&Node> {
        self.group.placement_child("", name)
    }

    fn visit(
        &self,
        target: &Node,
        edge: &Edge,
        dep: &Node,
        deepest: &Node,
        walk: &mut PeerWalk,
    ) -> PlacementReport {
        use Placement::*;
        let simple = PlacementReport::simple;
        let current = self.tree.placement_child(&target.location, &edge.name);
        if !dep.errors.is_empty() {
            return simple(if current.is_some() { Replace } else { Ok });
        }
        let direct = walk.path.is_empty();
        if let Some(declared) = target.placement_edge(&edge.name) {
            if declared.peer() && !self.tree.is_top_for_peers(target) {
                return simple(Conflict);
            }
            // The caller may own a copy of the installed request. Virtual
            // peers belong to a different graph even when their fields match.
            let same_request = std::ptr::eq(declared, edge) || direct && declared == edge;
            if current.is_none() && !same_request && !self.tree.satisfied_by(declared, dep) {
                return simple(Conflict);
            }
        }
        let Some(current) = current else {
            // The entire group shares its entry edge's shadowing boundary.
            let action =
                self.policy
                    .check_no_current(self.tree, target, &self.entry.from, &edge.name, dep);
            if action == Conflict {
                return simple(Conflict);
            }
            return self.peers(target, dep, deepest, walk, Ok);
        };
        let source = if direct { self.tree } else { self.group };
        let explicit = direct && self.policy.explicit_request;
        let prefer = self.policy.prefer_dedupe || edge.peer();
        let satisfied = source.satisfied_by(edge, current);
        if dep.matches_in(self.group, current, self.tree)
            && (satisfied || !source.satisfied_by(edge, dep))
        {
            return simple(if explicit { Replace } else { Keep });
        }

        // A safe downgrade can be tried before keeping a vulnerable version.
        // Incoming constraints and peer compatibility must still hold.
        let upgrade = compare(dep.version(), current.version()).is_ok_and(|order| {
            order.is_ge() || (self.vulnerable)(current) && !(self.vulnerable)(dep)
        });
        let can_replace = self.tree.can_replace_with(&current.location, dep, &[]);
        let keep = satisfied && (!explicit || prefer);
        if upgrade && can_replace {
            let mut report = self.peers(target, dep, deepest, walk, Replace);
            if report.placement == Conflict && keep {
                report.placement = Keep;
            }
            return report;
        }
        if keep {
            return simple(Keep);
        }
        if prefer && !upgrade && can_replace {
            return self.peers(target, dep, deepest, walk, Replace);
        }
        if target.location != deepest.location {
            return simple(Conflict);
        }
        if !edge.peer() && target.location == edge.from {
            return self.peers(target, dep, deepest, walk, Replace);
        }
        if (direct && !edge.peer()) || !self.displaceable(current, target, edge) {
            return simple(Conflict);
        }
        self.peers(target, dep, deepest, walk, Replace)
    }

    fn peers(
        &self,
        target: &Node,
        dep: &Node,
        deepest: &Node,
        walk: &mut PeerWalk,
        action: Placement,
    ) -> PlacementReport {
        let mut result = PlacementReport::simple(action);
        walk.path.insert(dep.location.clone());
        for edge in dep.edges_out.values().filter(|e| e.peer()) {
            let Some(peer) = edge
                .to
                .as_deref()
                .and_then(|to| self.group.inventory.get(to))
            else {
                continue;
            };
            if walk.path.contains(&peer.location) {
                continue;
            }
            let next = self
                .tree
                .deepest_nesting_target(&target.location, &peer.name)
                .unwrap_or(target);
            let limit = self
                .tree
                .deepest_nesting_target(&deepest.location, &peer.name)
                .unwrap_or(deepest);
            let report = self.visit(next, edge, peer, limit, walk);
            if report.placement == Placement::Conflict {
                result.placement = Placement::Conflict;
                walk.conflict(PeerConflict {
                    edge: edge.clone(),
                    version: peer.version().to_owned(),
                    own: report.own,
                });
            }
        }
        walk.path.remove(&dep.location);
        result
    }

    fn displaceable(&self, current: &Node, target: &Node, edge: &Edge) -> bool {
        for (entry, peers) in self.tree.peer_entry_sets(&current.location) {
            if std::ptr::eq(entry, edge) || entry == self.entry {
                continue;
            }
            let Some(node) = entry
                .to
                .as_deref()
                .and_then(|to| self.tree.inventory.get(to))
            else {
                return false;
            };
            if self.can_replace_entry(node) {
                continue;
            }
            // The old group must be able to move deeper as a unit.
            for location in peers {
                let peer = &self.tree.inventory.nodes[location];
                let Some(limit) = self.tree.deepest_nesting_target(&entry.from, &peer.name) else {
                    return false;
                };
                if self
                    .tree
                    .ancestry(&target.location)
                    .any(|n| std::ptr::eq(n, limit))
                {
                    return false;
                }
            }
        }
        true
    }

    fn can_replace_entry(&self, entry: &Node) -> bool {
        if let Some(candidate) = self.candidate(&entry.name) {
            return self
                .tree
                .can_replace_with(&entry.location, candidate, &self.members);
        }
        // Stop walking at replaced peers. Their new dependencies belong to
        // the candidate group, so their previous constraints no longer apply.
        let mut pending = vec![entry];
        let mut seen = HashSet::new();
        while let Some(node) = pending.pop() {
            if !seen.insert(node.location.as_str()) {
                continue;
            }
            for edge in node.edges_out.values() {
                if !edge.peer() || !self.tree.edge_valid(edge) {
                    continue;
                }
                if let Some(replacement) = self.candidate(&edge.name) {
                    if !self.tree.satisfied_by(edge, replacement) {
                        return false;
                    }
                } else if let Some(to) = &edge.to {
                    pending.extend(self.tree.inventory.get(to));
                }
            }
        }
        true
    }
}

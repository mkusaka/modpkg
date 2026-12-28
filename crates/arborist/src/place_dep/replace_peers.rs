//! Explicit root requests which can displace an existing virtual peer group.
//! Report the intermediate PlaceDep graph before the ideal queue revisits owners.
mod blocked;
mod cycle;
mod overlap;
mod transitive;
use super::child_location;
use crate::can_place_dep::PlacementReport;
use crate::node::explain::Explainer;
use crate::{CanPlaceDep, Edge, Error, Inventory, Node, Placement, Tree};
use indexmap::IndexSet;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;

fn conflict() -> Error {
    Error::new("ERESOLVE", "Cannot replace root peer set")
}

#[derive(Default)]
struct Changes {
    placements: Vec<(String, PlacementReport)>,
    removed: IndexSet<String>,
    owners: IndexSet<String>,
    need_evaluation: IndexSet<String>,
    warnings: Vec<Value>,
}

impl Tree {
    /// Place an explicit root request and its unsatisfied peers. The resulting
    /// graph is an intermediate ideal tree. Revisit every reported owner before
    /// installing. Failure must not publish any part of the peer walk.
    pub fn replace_root_peer_set(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        mut revisit: impl FnMut(&str),
        warn: impl FnMut(Value),
    ) -> Result<Vec<(String, PlacementReport)>, Error> {
        if !entry.from.is_empty() || !entry.prod() {
            return Err(conflict());
        }
        let changes = self.apply_project_group(entry, group, base, true)?;
        for owner in changes.owners {
            revisit(&owner);
        }
        changes.warnings.into_iter().for_each(warn);
        Ok(changes.placements)
    }

    /// Place a project request or a peer of a hoisted package. As in
    /// PlaceDep.needEvaluation, report owners pruned by this placement
    /// separately from ordinary invalid edges and child placements.
    pub fn place_project_group(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        explicit: bool,
        mut revisit: impl FnMut(&str),
        warn: impl FnMut(Value),
    ) -> Result<Vec<(String, PlacementReport)>, Error> {
        let changes = self.apply_project_group(entry, group, base, explicit)?;
        for owner in changes.need_evaluation {
            revisit(&owner);
        }
        changes.warnings.into_iter().for_each(warn);
        Ok(changes.placements)
    }

    fn apply_project_group(
        &mut self,
        entry: &Edge,
        group: &Tree,
        base: &Path,
        explicit: bool,
    ) -> Result<Changes, Error> {
        let owner = self.inventory.get(&entry.from).ok_or_else(conflict)?;
        let project = entry.from.is_empty() && entry.prod();
        let hoisted = entry.peer() && owner.in_node_modules() == Some("");
        if !(project || hoisted)
            || owner.edges_out.get(&entry.name) != Some(entry)
            || self.legacy_peer_deps
            || !self.flat_registry_set()
            || !group.flat_registry_set()
        {
            return Err(conflict());
        }
        let mut inventory = Inventory::default();
        for (_, node) in self.inventory.iter() {
            inventory.add(node.clone());
        }
        let mut staged = Self::from_inventory(inventory, false);
        let mut changes = Changes::default();
        let mut pending = VecDeque::from([(entry.from.clone(), entry.name.clone())]);
        let mut seen = IndexSet::new();
        while let Some((from, name)) = pending.pop_front() {
            let source = staged.inventory.get(&from).ok_or_else(conflict)?;
            let request = source.edges_out.get(&name).ok_or_else(conflict)?;
            if (!explicit || !from.is_empty()) && staged.edge_valid(request) {
                continue;
            }
            let slot = child_location("", &name);
            let dep = group.inventory.get(&slot).ok_or_else(conflict)?;
            if !seen.insert(name)
                || !staged.satisfied_by(request, dep)
                || dep.edges_out.values().any(|e| !e.peer())
            {
                return Err(conflict());
            }
            let target = staged.root().ok_or_else(conflict)?;
            let policy = CanPlaceDep {
                explicit_request: explicit,
                ..Default::default()
            };
            let clean = |_: &Node| false;
            let report = policy.check_group(&staged, target, request, group, clean)?;
            match report.placement {
                Placement::Ok => {}
                Placement::Replace => staged.retire_peers(dep, group, base, &mut changes)?,
                _ => return Err(conflict()),
            }
            let old = staged.previous_peer_targets(&slot);
            let next = Node::new(&slot, dep.package.clone())?;
            staged.inventory.add(next);
            staged.resolve_edges();
            staged.prune_stale_peers(old, &mut changes);
            let placed = &staged.inventory.nodes[&slot];
            let mut obsolete = Vec::new();
            for peer in placed.edges_out.values() {
                if staged.edge_valid(peer) {
                    continue;
                }
                let candidate = child_location("", &peer.name);
                if peer.to.is_some() && group.inventory.get(&candidate).is_none() {
                    continue;
                }
                if let Some(old) = peer.to.as_deref().and_then(|p| staged.inventory.get(p)) {
                    if old.edges_in.len() == 1 && old.edges_out.is_empty() {
                        obsolete.push(old.location.clone());
                    }
                }
                pending.push_back((slot.clone(), peer.name.clone()));
            }
            for location in obsolete {
                staged.inventory.delete(&location);
                changes.removed.insert(location);
            }
            staged.resolve_edges();
            changes.placements.push((slot, report));
        }
        for location in &changes.removed {
            self.inventory.delete(location);
        }
        for (location, _) in &changes.placements {
            self.inventory.add(staged.inventory.nodes[location].clone());
        }
        self.resolve_edges();
        Ok(changes)
    }

    fn flat_registry_set(&self) -> bool {
        self.inventory.iter().all(|(path, node)| {
            (path.is_empty() || node.in_node_modules() == Some(""))
                && node.target.is_none()
                && node.errors.is_empty()
                && !node.inert()
                && node.name == node.package_name()
                && node.package["overrides"].is_null()
                && node.package["workspaces"].is_null()
                && node.package["inBundle"] != true
                && node.package["bundleDependencies"].is_null()
                && node.package["bundledDependencies"].is_null()
                && node.package.get("resolved").is_none_or(|source| {
                    source.as_str().is_some_and(|url| {
                        url.starts_with("https://") || url.starts_with("http://")
                    })
                })
                && node.edges_out.values().all(|edge| {
                    (edge.prod() || edge.peer())
                        && edge.override_key.is_none()
                        && modpkg_node_semver::Range::parse(&edge.spec).is_ok()
                })
        })
    }

    // An incompatible production edge can acquire a deeper provider during
    // re-evaluation. A peer must move with its entry, or warn at the root.
    fn retire_peers(
        &mut self,
        dep: &Node,
        group: &Tree,
        base: &Path,
        changes: &mut Changes,
    ) -> Result<(), Error> {
        let old = self.inventory.get(&dep.location).ok_or_else(conflict)?;
        let mut retired = Vec::new();
        for (from, key) in &old.edges_in {
            let owner = &self.inventory.nodes[from];
            let edge = &owner.edges_out[key];
            if self.satisfied_by(edge, dep) {
                continue;
            }
            if from.is_empty() {
                return Err(conflict());
            }
            if edge.prod() {
                changes.owners.insert(from.clone());
                continue;
            }
            let entries = self.peer_entry_sets(from);
            if entries.is_empty() {
                return Err(conflict());
            }
            for (entry, _) in entries {
                if entry.from.is_empty() {
                    let warning = self.replacement_warning(edge, dep, group, base)?;
                    changes.warnings.push(warning);
                } else {
                    if entry.to.as_ref() != Some(from)
                        || owner.edges_in.len() != 1
                        || owner.edges_out.len() != 1
                    {
                        return Err(conflict());
                    }
                    changes.owners.insert(entry.from.clone());
                    if changes.placements.is_empty() {
                        changes.need_evaluation.insert(entry.from.clone());
                    }
                    retired.push(from.clone());
                }
            }
        }
        for location in retired {
            self.inventory.delete(&location);
            changes.removed.insert(location);
        }
        Ok(())
    }

    fn replacement_warning(
        &self,
        edge: &Edge,
        dep: &Node,
        group: &Tree,
        base: &Path,
    ) -> Result<Value, Error> {
        let explain = Explainer::new(self, base);
        let describe = |error| Error::new("ERESOLVE", error);
        if self
            .peer_closure(&dep.location, false)
            .contains(edge.from.as_str())
        {
            return self.cyclic_warning(&explain, edge, dep, base);
        }
        let current = explain.explain(&dep.location).map_err(describe)?;
        let mut candidate = Explainer::new(group, base)
            .with_source(&explain, "")
            .map_err(describe)?
            .explain_via(&dep.location, &explain, edge)
            .map_err(describe)?;
        candidate["whileInstalling"]["path"] = json!(base);
        Ok(json!(["ERESOLVE", "overriding peer dependency", {
            "code":"ERESOLVE", "current":current.as_ref(),
            "edge":candidate["dependents"][0], "dep":candidate,
            "isMine":true, "force":false, "strictPeerDeps":false
        }]))
    }
}

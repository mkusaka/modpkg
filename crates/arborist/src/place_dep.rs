//! Ancestor search for ordinary dependencies in lib/place-dep.js.
mod competing;
mod replace_peers;
mod retire;
mod virtual_peers;
use crate::can_place_dep::{child_location, PeerConstraint, PlacementReport};
use crate::case_insensitive_map::normalize;
use crate::{CanPlaceDep, Edge, Error, InstallStrategy, Node, Placement, Tree};
use std::collections::HashMap;

/// Index the pending and resolved requests by package name while constructing
/// an ideal tree. Reusing a complete lock never needs to build this index.
#[derive(Default)]
pub(crate) struct Requests {
    index: Option<HashMap<String, Vec<String>>>,
    need_evaluation: Option<Box<competing::Retired>>,
}

impl Requests {
    fn add(&mut self, tree: &mut Tree, next: Node, from: &str) {
        let location = next.location.clone();
        if tree.inventory.get(&location).is_some() {
            // Replacement can remove outgoing edges and invalidate ordering.
            self.index = None;
            let retired = tree.retired_dependencies(&next);
            // An old bundle belongs to the previous tarball, even when the
            // incoming version declares the same dependency range.
            if tree.inventory.nodes[&location]
                .package
                .get("bundleDependencies")
                .is_some()
                || tree.inventory.nodes[&location]
                    .package
                    .get("bundledDependencies")
                    .is_some()
            {
                let prefix = format!("{location}/node_modules/");
                let stale: Vec<_> = tree
                    .inventory
                    .iter()
                    .filter(|(loc, n)| loc.starts_with(&prefix) && n.package["inBundle"] == true)
                    .map(|(loc, _)| loc.to_owned())
                    .collect();
                for old in stale {
                    tree.inventory.delete(&old);
                }
            }
            tree.inventory.add(next);
            tree.resolve_edges();
            // A cycle can lead back to the node whose outgoing edges the
            // ideal queue is currently visiting. Defer its removal to prune.
            if !retired.contains(from) {
                tree.remove_retired_dependencies(retired);
            }
            return;
        }
        let index = self.index.get_or_insert_with(|| {
            let mut index = HashMap::<String, Vec<String>>::new();
            for (key, node) in tree.inventory.iter() {
                for name in node.edges_out.keys() {
                    let name = normalize(name).into_owned();
                    index.entry(name).or_default().push(key.to_owned());
                }
            }
            index
        });
        let name = normalize(&next.name).into_owned();
        let outgoing: Vec<_> = next.edges_out.keys().cloned().collect();
        tree.inventory.add(next);

        // Only edges with the inserted name can start resolving to the new
        // location. A nested placement can shadow an existing ancestor.
        if let Some(sources) = index.get(&name) {
            for from in sources {
                if tree.resolve(from, &name).as_deref() != Some(&location) {
                    continue;
                }
                // Keep the declaring node's spelling in both edge lists.
                let request = tree.inventory.nodes[from].placement_edge(&name).unwrap();
                let name = request.name.clone();
                let previous = tree.inventory.nodes[from].edges_out[&name]
                    .to
                    .replace(location.clone());
                if let Some(old) = previous {
                    tree.inventory.nodes[&old]
                        .edges_in
                        .retain(|(source, key)| source != from || key != &name);
                }
                tree.inventory.nodes[&location]
                    .edges_in
                    .push((from.clone(), name));
            }
        }
        for key in outgoing {
            let name = normalize(&key).into_owned();
            index.entry(name).or_default().push(location.clone());
            if let Some(to) = tree.resolve(&location, &key) {
                tree.inventory.nodes[&location].edges_out[&key].to = Some(to.clone());
                tree.inventory.nodes[&to]
                    .edges_in
                    .push((location.clone(), key));
            }
        }
    }
}

impl Tree {
    /// Apply an audit report to an existing direct registry leaf. The virtual
    /// group supplies the eligible candidate. Replacing a branch also needs
    /// dependency resolution and pruning, so leave it to the ideal tree builder.
    pub fn place_audit_leaf(
        &mut self,
        edge: &Edge,
        group: &Tree,
        vulnerable: impl Fn(&Node) -> bool,
    ) -> Result<PlacementReport, Error> {
        let invalid = || Error::new("EAUDIT", "Invalid audit placement");
        let target = self.inventory.get(&edge.from).ok_or_else(invalid)?;
        let location = child_location(&edge.from, &edge.name);
        if target.edges_out.get(&edge.name) != Some(edge)
            || edge.to.as_deref() != Some(location.as_str())
            || !self.edge_valid(edge)
        {
            return Err(invalid());
        }
        let current = self.inventory.get(&location).ok_or_else(invalid)?;
        let dep = group
            .inventory
            .get(&child_location("", &edge.name))
            .ok_or_else(invalid)?;
        if !current.edges_out.is_empty()
            || !dep.edges_out.is_empty()
            || !self.registry_branch_node(current)
            || !group.registry_branch_node(dep)
            || !self.satisfied_by(edge, dep)
        {
            return Err(invalid());
        }
        if !vulnerable(current) || vulnerable(dep) {
            return Ok(PlacementReport {
                placement: Placement::Keep,
                own: Placement::Keep,
                conflicts: vec![],
            });
        }
        let policy = CanPlaceDep::default();
        let report = policy.check_group(self, target, edge, group, vulnerable)?;
        if report.placement == Placement::Replace {
            // Only the audited slot may change. The group check considers every
            // incoming edge before an explicit request bypasses the valid edge.
            let explicit = CanPlaceDep {
                explicit_request: true,
                ..policy
            };
            self.place_dep_with_options(edge, dep, explicit, InstallStrategy::Nested)?;
        }
        Ok(report)
    }

    /// Named updates must revisit a valid locked edge without forcing replacement.
    pub fn place_updated_dep(&mut self, edge: &Edge, dep: &Node) -> Result<String, Error> {
        let mut requests = Requests::default();
        let placed = self.place_dep_request(
            edge,
            dep,
            CanPlaceDep::default(),
            &mut requests,
            &[],
            InstallStrategy::Hoisted,
        )?;
        let _ = requests.restore_peers(self);
        Ok(placed)
    }

    pub fn place_dep(&mut self, edge: &Edge, dep: &Node) -> Result<String, Error> {
        self.place_dep_with_options(edge, dep, CanPlaceDep::default(), InstallStrategy::Hoisted)
    }

    pub fn place_dep_with_options(
        &mut self,
        edge: &Edge,
        dep: &Node,
        policy: CanPlaceDep,
        strategy: InstallStrategy,
    ) -> Result<String, Error> {
        if let Some(to) = edge
            .to
            .as_deref()
            .filter(|_| !policy.explicit_request && self.edge_valid(edge))
        {
            return Ok(to.to_owned());
        }
        let mut requests = Requests::default();
        let placed = self.place_dep_request(edge, dep, policy, &mut requests, &[], strategy)?;
        let _ = requests.restore_peers(self);
        Ok(placed)
    }

    // place-dep.js can keep a transitive peer conflict at the last
    // eligible slot. Defer strict/force to the real edge. A fresh pin
    // can still be narrowed to a shared version by #loadPeerSet.
    fn defer_private_peer(
        &self,
        target: &Node,
        edge: &Edge,
        dep: &Node,
        peer: &Edge,
        provider: &Node,
    ) -> bool {
        use crate::EdgeType::{Optional, Prod};

        let Some(pin) = target.edges_out.get(&peer.name) else {
            return false;
        };
        if target.location != edge.from
            || !target.location.starts_with("node_modules/")
            || !matches!(edge.kind, Prod | Optional)
            || !matches!(pin.kind, Prod | Optional)
            || !peer.peer()
            || peer.override_key.is_some()
            || dep.edges_out.get(&peer.name) != Some(peer)
            || dep.target.is_some()
            || provider.target.is_some()
            || pin.to.as_deref() != Some(&provider.location)
            || !self.edge_valid(pin)
        {
            return false;
        }
        modpkg_node_semver::intersects(&pin.spec, &peer.spec).is_ok_and(|overlap| {
            !overlap
                || self.original.is_none()
                    && provider.has_only_pending_dependencies()
                    && (!peer.optional()
                        || modpkg_node_semver::subset_with(
                            &peer.spec,
                            &pin.spec,
                            Default::default(),
                        )
                        .unwrap_or(false))
        })
    }

    pub(crate) fn place_dep_request(
        &mut self,
        edge: &Edge,
        dep: &Node,
        policy: CanPlaceDep,
        requests: &mut Requests,
        peer_constraints: &[PeerConstraint],
        strategy: InstallStrategy,
    ) -> Result<String, Error> {
        let mut best = None;
        let mut target = self
            .deepest_nesting_target(&edge.from, &edge.name)
            .ok_or_else(|| Error::new("ENOENT", &edge.from))?;
        loop {
            let parent = target.location.as_str();
            let eligible = self.is_top_for_peers(target)
                || !target.placement_edge(&edge.name).is_some_and(Edge::peer);
            if eligible {
                // Nested installs cannot hoist. Shallow installs cannot
                // hoist into the project. Only defer at the last slot.
                let allow_override = |peer: &Edge, provider: &Node| {
                    let last = strategy == InstallStrategy::Nested
                        || strategy == InstallStrategy::Shallow
                            && !parent.contains("/node_modules/");
                    last && self.defer_private_peer(target, edge, dep, peer, provider)
                };
                let action =
                    policy.check_with_peer_override(self, target, edge, dep, allow_override);
                if action == Placement::Conflict
                    || peer_constraints.iter().any(|peer| {
                        parent.is_empty() && peer.blocked_at_root
                            || self
                                .placement_child(parent, &peer.edge.name)
                                .is_some_and(|provider| {
                                    !peer.satisfied_by(provider)
                                        && !allow_override(&peer.edge, provider)
                                })
                    })
                {
                    break;
                }
                best = Some((child_location(parent, &edge.name), action));
                // Test peer targets before applying the depth limit. A peer
                // provider must live alongside its consumer, never inside it.
                // A failed load belongs to the first attempted slot. Continuing
                // would let the placeholder replace an unrelated ancestor.
                if !dep.errors.is_empty() || strategy == InstallStrategy::Nested {
                    break;
                }
            }
            // An external filesystem top has no resolveParent. The project
            // root is not a placement candidate for its dependencies.
            let Some(next) = self.resolve_parent_location(target) else {
                break;
            };
            target = self
                .inventory
                .get(next)
                .ok_or_else(|| Error::new("ENOENT", next))?;
            if eligible && strategy == InstallStrategy::Shallow && self.is_project_root(target) {
                break;
            }
        }
        if best.is_none()
            && strategy == InstallStrategy::Hoisted
            && edge.peer()
            && peer_constraints.is_empty()
        {
            if let Some(location) = self.replace_competing_peer(edge, dep, requests) {
                return Ok(location);
            }
        }
        let (location, action) = best.ok_or_else(|| {
            Error::new(
                "ERESOLVE",
                format!("Cannot place {} from {}", edge.name, edge.from),
            )
        })?;
        if action != Placement::Keep {
            // npm links a matching physical ancestor instead of nesting the
            // same dependency cycle indefinitely (a1 -> b1 -> a2 -> b2 -> a1).
            let mut path = location.as_str();
            let mut target = dep.target.as_deref();
            while let Some((ancestor, _)) = path.rsplit_once("/node_modules/") {
                if target.is_some() {
                    break;
                }
                if let Some(node) = self.inventory.get(ancestor).filter(|n| {
                    n.name == dep.name
                        && n.version == dep.version
                        && n.package_name() == dep.package_name()
                }) {
                    if node.target.is_some()
                        || !ancestor.starts_with("node_modules/")
                        || !crate::diff::same_source(&node.package, &dep.package)
                    {
                        return Err(Error::new(
                            "ENOTSUP",
                            format!("Incompatible ancestor link at {location}"),
                        ));
                    }
                    target = Some(ancestor);
                    break;
                }
                path = ancestor;
            }
            let mut next = if let Some(target) = target {
                let source = self
                    .inventory
                    .get(target)
                    .filter(|node| node.target.is_none() && node.location != location)
                    .ok_or_else(|| Error::new("EMISSINGTARGET", target))?;
                crate::link::link_node(&location, source)?
            } else {
                Node::for_install(&location, dep.package.clone(), self.legacy_peer_deps)?
            };
            next.errors.clone_from(&dep.errors);
            if self.legacy_peer_deps {
                next.ignore_peers();
            }
            if action == Placement::Replace && self.inventory.get(&location).is_none() {
                self.align_replacement_slot(&next)?;
            }
            requests.add(self, next, &edge.from);
            self.apply_overrides()?;
        }
        if strategy == InstallStrategy::Hoisted
            && matches!(action, Placement::Keep | Placement::Replace)
            && edge.kind == crate::EdgeType::Prod
            && edge.override_key.is_none()
            && self.prune_placed_branches(&location, &edge.from, policy)
        {
            *requests = Requests::default();
        }
        Ok(location)
    }

    // PlaceDep.pruneDedupable also visits filesystem children. Only try
    // copies of this name whose next provider is the chosen root package.
    pub(crate) fn prune_placed_branches(
        &mut self,
        location: &str,
        from: &str,
        policy: CanPlaceDep,
    ) -> bool {
        let provider = &self.inventory.nodes[location];
        let by_name = || self.inventory.query("name", Some(&provider.name));
        if provider.in_node_modules() != Some("")
            || by_name().nth(1).is_none()
            || self.root().is_some_and(|root| {
                root.package.get("overrides").is_some() || root.package.get("workspaces").is_some()
            })
            || !self.registry_branch_node(provider)
        {
            return false;
        }
        let mut obsolete = HashMap::new();
        for node in by_name() {
            let Some(parent) = self.parent_of(&node.location) else {
                continue;
            };
            let Some(above) = self.ancestry(&parent.location).nth(1) else {
                continue;
            };
            if node.location == from
                || self.resolve(&above.location, &node.name).as_deref() != Some(location)
                || !self.registry_branch_node(node)
                || (node.version == provider.version
                    && (!crate::diff::same_source(&node.package, &provider.package)
                        || !crate::diff::same_declarations(
                            &node.package["dependencies"],
                            &provider.package["dependencies"],
                        )))
                || !self.can_prune_placed(node, provider, policy)
            {
                continue;
            }
            // The candidate may own private siblings as well as descendants.
            // Never walk up to unrelated project packages or back through the
            // candidate. Outside incoming edges keep shared dependencies alive.
            let group = obsolete.len();
            if node.edges_out.is_empty() {
                obsolete.insert(node.location.clone(), group);
                continue;
            }
            let scope = format!("{}/node_modules/", parent.location);
            let branch =
                self.gather_dep_set(indexmap::IndexSet::from([node.location.clone()]), |edge| {
                    edge.to.as_deref().is_some_and(|to| {
                        to != node.location && to.starts_with(&scope) && self.edge_valid(edge)
                    })
                });
            if branch.iter().any(|path| {
                let member = &self.inventory.nodes[path];
                path == from
                    || obsolete.contains_key(path)
                    || (path != &node.location
                        && (member.name == provider.name
                            || !self.registry_branch_node(member)
                            || member
                                .edges_in
                                .iter()
                                .any(|(owner, _)| !branch.contains(owner))))
            }) {
                continue;
            }
            obsolete.extend(branch.into_iter().map(|path| (path, group)));
        }
        if obsolete.is_empty() {
            return false;
        }
        // A physical child outside the closure (even an extraneous directory)
        // blocks its entire group. Never leave an orphaned inventory path.
        let mut blocked = std::collections::HashSet::new();
        for (path, _) in self.inventory.iter() {
            for (index, _) in path.match_indices('/') {
                let Some(group) = obsolete.get(&path[..index]) else {
                    continue;
                };
                if obsolete.get(path) != Some(group) {
                    blocked.insert(*group);
                }
            }
        }
        obsolete.retain(|_, group| !blocked.contains(group));
        if obsolete.is_empty() {
            return false;
        }
        for path in obsolete.into_keys() {
            self.inventory.delete(&path);
        }
        self.resolve_edges();
        true
    }

    fn registry_branch_node(&self, node: &Node) -> bool {
        node.target.is_none()
            && node.errors.is_empty()
            && !node.inert()
            && node.version.is_some()
            && node.name == node.package_name()
            && node.package["inBundle"] != true
            && node.package.get("bundleDependencies").is_none()
            && node.package.get("bundledDependencies").is_none()
            && !self
                .inventory
                .query("realpath", Some(&node.location))
                .any(|other| other.target.is_some())
            && node.edges_out.values().all(|edge| {
                edge.kind == crate::EdgeType::Prod
                    && edge.override_key.is_none()
                    && modpkg_node_semver::Range::parse(&edge.spec).is_ok()
                    && self.edge_valid(edge)
                    && edge
                        .to
                        .as_deref()
                        .and_then(|loc| self.inventory.get(loc))
                        .is_some_and(|child| {
                            child.target.is_none() && child.package["inBundle"] != true
                        })
            })
            && (node.package["resolved"].is_null()
                || node.package["resolved"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("https://") || url.starts_with("http://")))
            && node.edges_in.iter().all(|(from, key)| {
                let edge = &self.inventory.nodes[from].edges_out[key];
                edge.kind == crate::EdgeType::Prod
                    && !edge.spec.starts_with("npm:")
                    && edge.override_key.is_none()
                    && self.edge_valid(edge)
            })
            && self.registry_package_names(node) == [node.name.as_str()]
    }
}

#[cfg(test)]
mod descendants;

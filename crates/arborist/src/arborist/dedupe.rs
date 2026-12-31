//! Ancestor replacement from lib/node.js canDedupe and lib/place-dep.js.
use crate::{Error, Tree};

impl Tree {
    /// Prefer already-installed ancestors when every incoming edge remains
    /// satisfied. Work deepest-first so a successful parent replacement can
    /// discard any remaining private dependency subtree.
    pub fn dedupe(&mut self) -> Result<usize, Error> {
        self.replace_nested(false, None, None)
    }

    /// Check whether this nested copy could be removed in favor of an
    /// ancestor. Workspaces and other filesystem children resolve via root.
    pub fn can_dedupe(&self, location: &str, prefer_dedupe: bool, explicit_request: bool) -> bool {
        let Some(node) = self.inventory.get(location) else {
            return false;
        };
        // The read-only query supports links. The mutation path keeps its
        // separate guards for physical targets and incoming edges.
        // Node.inDepBundle is determined by the current owner, not a
        // possibly stale inBundle bit. dedupe_candidate still protects
        // marked payloads from mutation.
        if self.in_dependency_bundle(node) {
            return false;
        }
        // npm walks resolveParent twice, including filesystem parents
        // of workspace targets. Mutating dedupe still requires an actual
        // nested package slot and checks its replacement separately.
        let mut parents = self.ancestry(location).skip(1);
        let Some(parent) = parents.next() else {
            return false;
        };
        // Dummy lookup parents are not inventory nodes. Count their
        // step when finding resolveParent.resolveParent and allow the
        // grandparent itself to be a dummy hosting a sibling provider.
        let ancestor = if self.lookup_parent_slot(node).is_some() {
            parent.location.as_str()
        } else if let Some(slot) = self.lookup_parent_slot(parent) {
            slot
        } else if let Some(grandparent) = parents.next() {
            grandparent.location.as_str()
        } else {
            return false;
        };
        // Unlinked consumers no longer vote, even before resolve_edges
        // compacts the reverse index. Keep mutation guards separate.
        if self.live_incoming(node).next().is_none() {
            return true;
        }
        let Some(other) = self.resolve(ancestor, &node.name) else {
            return false;
        };
        let replacement = &self.inventory.nodes[&other];
        // Node.canDedupe checks identity before canReplace. Identical
        // archives may disagree about their declared version.
        replacement.matches_in(self, node, self)
            || (self.can_replace_with(location, replacement, &[])
                && self.prefer_replacement(node, replacement, prefer_dedupe, explicit_request))
    }

    // Placement mutates the tree immediately. Require every incoming edge
    // to accept the chosen provider even if the archive identity matches.
    pub(crate) fn can_prune_placed(
        &self,
        node: &crate::Node,
        provider: &crate::Node,
        policy: crate::CanPlaceDep,
    ) -> bool {
        if !self.dedupe_candidate(node) {
            return false;
        }
        if node.edges_in.is_empty() {
            return true;
        }
        let prefer = policy.prefer_dedupe;
        self.valid_dedupe(node, provider)
            && self.prefer_replacement(node, provider, prefer, policy.explicit_request)
    }

    fn prefer_replacement(
        &self,
        node: &crate::Node,
        replacement: &crate::Node,
        prefer_dedupe: bool,
        explicit_request: bool,
    ) -> bool {
        if prefer_dedupe || explicit_request || replacement.matches(node) {
            return true;
        }
        let overridden = self.overridden(node);
        // Node.version follows a live package edit, or a link's target.
        // The initial manifest version can be stale at placement time.
        let new = self.attached_version(replacement);
        let old = self.attached_version(node);
        !new.is_empty()
            && !old.is_empty()
            && (new == old
                || modpkg_node_semver::compare(new, old)
                    .is_ok_and(|cmp| cmp.is_eq() || (!overridden && cmp.is_gt())))
    }

    fn dedupe_candidate(&self, node: &crate::Node) -> bool {
        node.target.is_none()
            && node.package["inBundle"] != true
            && node
                .location
                .rsplit_once("/node_modules/")
                .is_some_and(|(parent, _)| self.inventory.get(parent).is_some())
            && !self.in_dependency_bundle(node)
    }

    fn dedupe_ancestor(&self, node: &crate::Node) -> Option<&crate::Node> {
        let (parent, _) = node.location.rsplit_once("/node_modules/")?;
        self.parent_of(parent).or_else(|| self.fs_parent_of(parent))
    }

    fn dedupe_replacement(&self, node: &crate::Node) -> Option<String> {
        let ancestor = self.dedupe_ancestor(node)?;
        let other = self.resolve(&ancestor.location, &node.name)?;
        self.valid_dedupe(node, &self.inventory.nodes[&other])
            .then_some(other)
    }

    fn valid_dedupe(&self, node: &crate::Node, replacement: &crate::Node) -> bool {
        if replacement.target.is_some()
            || node.package_name() != replacement.package_name()
            || replacement.package["inBundle"] == true
        {
            return false;
        }
        for (from, name) in &node.edges_in {
            let mut edge = self.inventory.nodes[from].edges_out[name].clone();
            edge.to = Some(replacement.location.clone());
            if !self.edge_valid(&edge) {
                return false;
            }
        }
        true
    }

    // A frozen lock may contain an obsolete nested copy shadowing an
    // already locked ancestor. Keep every valid placement during ci.
    pub(super) fn repair_shadowed_edges(&mut self) -> Result<(), Error> {
        self.replace_nested(true, None, None).map(|_| ())
    }

    /// Limit update-time deduplication to locked peer providers whose
    /// replacement was hoisted in this update. Do not restructure other
    /// valid parts of the lockfile as a side effect of updating one package.
    pub(super) fn dedupe_updated_peers(&mut self, prior: &Tree) -> Result<(), Error> {
        self.replace_nested(false, Some(prior), None).map(|_| ())
    }

    // During an explicit install the project's bundled dependencies are
    // ordinary registry nodes until the next pack. Re-evaluate only copies
    // nested under a requested bundle or duplicating a requested sibling.
    pub(super) fn dedupe_requested_bundles(&mut self, requests: &[String]) -> Result<(), Error> {
        let names = super::bundles::names(&self.root().unwrap().package)?;
        if !requests.iter().any(|name| names.contains(name)) {
            return Ok(());
        }
        let members = self.project_bundle_members()?;
        let mut eligible = std::collections::HashSet::new();
        for location in &members {
            let Some((parent, _)) = location.rsplit_once("/node_modules/") else {
                continue;
            };
            let node = &self.inventory.nodes[location];
            let Some(owner) = self.inventory.get(parent) else {
                continue;
            };
            if !members.contains(parent)
                || !(requests.contains(&node.name) || requests.contains(&owner.name))
                || !self.can_dedupe(location, false, false)
            {
                continue;
            }
            if self
                .dedupe_replacement(node)
                .is_some_and(|replacement| members.contains(&replacement))
            {
                eligible.insert(location.clone());
            }
        }
        if !eligible.is_empty() {
            self.replace_nested(false, None, Some(&eligible))?;
        }
        Ok(())
    }

    fn replace_nested(
        &mut self,
        frozen: bool,
        prior: Option<&Tree>,
        eligible: Option<&std::collections::HashSet<String>>,
    ) -> Result<usize, Error> {
        let initial = self.inventory.iter().len();
        // npm's dedupe prepares named update requests. Here the public
        // operation queues locations directly. Internal repair passes do
        // not apply user requests, and replacement runs after preparation.
        let preparing = if !frozen && prior.is_none() && eligible.is_none() {
            crate::timing::start_user_requests()
        } else {
            None
        };
        let mut nested: Vec<_> = self
            .inventory
            .iter()
            .filter(|(loc, node)| {
                eligible.is_none_or(|locations| locations.contains(*loc))
                    && self.dedupe_candidate(node)
            })
            .map(|(loc, _)| loc.to_owned())
            .collect();
        nested.sort_by_key(|loc| std::cmp::Reverse(loc.matches('/').count()));
        drop(preparing);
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
            let Some(replacement) = self.dedupe_replacement(node) else {
                continue;
            };
            if let Some(prior) = prior {
                let ancestor = &self.inventory.nodes[&replacement];
                if prior.inventory.get(&loc).is_none()
                    || prior
                        .inventory
                        .get(&replacement)
                        .is_some_and(|old| old.version == ancestor.version)
                    || node.version != ancestor.version
                    || !crate::diff::same_source(&node.package, &ancestor.package)
                    || !node
                        .edges_in
                        .iter()
                        .all(|(from, name)| self.inventory.nodes[from].edges_out[name].peer())
                {
                    continue;
                }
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
        if !frozen && prior.is_none_or(|_| initial != self.inventory.iter().len()) {
            // Public dedupe cleans installed slots. A detached filesystem
            // top is a source directory, even if no link points to it.
            self.prune_stale(false, prior.is_none() && eligible.is_none());
        }
        Ok(initial - self.inventory.iter().len())
    }
}

impl Tree {
    /// Promote identical registry leaves, replacing a compatible root leaf.
    /// Re-resolve every edge before committing the new placement. A root
    /// copy can also affect unrelated peers or optional requests.
    pub fn hoist_duplicate_leaves(&mut self) -> Result<(usize, usize), Error> {
        let (added, removed, _) = self.hoist_registry_packages(false)?;
        Ok((added, removed))
    }

    /// Return added, removed and replaced locations separately for reify output.
    pub fn hoist_with_changes(&mut self) -> Result<(usize, usize, usize), Error> {
        self.hoist_registry_packages(true)
    }

    // An ordinary dependency already visible at the project root keeps
    // the same provider after both of its consumers move to that root.
    // Private slots, unresolved peer groups and overrides need separate placement.
    // The root dependency itself stays put, including any private or
    // cyclic descendants. Only the edge out of the moving package changes.
    fn shared_root_dependencies(
        &self,
        node: &crate::Node,
        paths: &[String],
        drop_only: bool,
        retired: &mut Vec<String>,
    ) -> bool {
        use crate::EdgeType::{Optional, Prod};

        node.errors.is_empty()
            && node.override_context.is_none()
            && node.edges_out.values().all(|edge| {
                if edge.spec != edge.raw_spec || node.bundles(&edge.name) {
                    return false;
                }
                if edge.peer() {
                    // #problemEdges never requests an absent advisory.
                    // Keep it absent even if another group moves later.
                    if edge.override_key.is_some()
                        || modpkg_node_semver::Range::parse(&edge.spec).is_err()
                    {
                        return false;
                    }
                    if edge.to.is_none() {
                        return edge.optional()
                            && self
                                .inventory
                                .query("name", Some(&edge.name))
                                .next()
                                .is_none();
                    }
                } else if !matches!(edge.kind, Prod | Optional) {
                    return false;
                }
                let Some(to) = edge.to.as_deref().and_then(|loc| self.inventory.get(loc)) else {
                    return false;
                };
                to.in_node_modules() == Some("")
                    && to.name == edge.name
                    && to.package_name() == edge.name
                    && to.target.is_none()
                    && to.errors.is_empty()
                    && !to.inert()
                    && to.package["inBundle"] != true
                    && self.edge_valid(edge)
                    && self.registry_package_names(to) == [edge.name.as_str()]
                    && (!edge.peer()
                        || self.fixed_peer_provider(to, node)
                        || self.retire_peer_leaf(to, paths, drop_only, retired))
            })
    }

    // During dedupe, #problemEdges does not request an optional peer
    // merely because the old copy of a plugin could see it. Limit this
    // to a unique leaf used only by the moving group and the root.
    // When the whole group is being dropped even its required peers
    // can become unused, but a required root peer must still be kept.
    fn retire_peer_leaf(
        &self,
        provider: &crate::Node,
        paths: &[String],
        drop_only: bool,
        retired: &mut Vec<String>,
    ) -> bool {
        if retired.contains(&provider.location) {
            return true;
        }
        let source = &provider.package["resolved"];
        if provider.version.is_none()
            || self.in_dependency_bundle(provider)
            || !(source.is_null()
                || source
                    .as_str()
                    .is_some_and(|s| s.starts_with("https://") || s.starts_with("http://")))
            || provider.override_context.is_some()
            || !provider.edges_out.is_empty()
            || self.inventory.query("name", Some(&provider.name)).count() != 1
            || !provider.edges_in.iter().all(|(from, key)| {
                let owner = &self.inventory.nodes[from];
                let edge = &owner.edges_out[key];
                let removable = if from.is_empty() {
                    edge.kind == crate::EdgeType::PeerOptional
                } else {
                    paths.contains(from) && edge.peer() && (drop_only || edge.optional())
                };
                removable
                    && !owner.bundles(key)
                    && edge.override_key.is_none()
                    && self.edge_valid(edge)
            })
        {
            return false;
        }
        let location = provider.location.as_str();
        let prefix = format!("{location}/");
        if self
            .inventory
            .iter()
            .any(|(p, n)| p.starts_with(&prefix) || n.target.as_deref() == Some(location))
        {
            return false;
        }
        retired.push(provider.location.clone());
        true
    }

    // npm dedupe can move a plugin while its peer stays at root.
    // A direct root dependency can also anchor the provider through
    // its own valid request. An advisory alone cannot keep it alive.
    fn fixed_peer_provider(&self, provider: &crate::Node, plugin: &crate::Node) -> bool {
        use crate::EdgeType::{Dev, Optional, Peer, PeerOptional, Prod};

        let root = &self.inventory.nodes[""];
        if let Some(pin) = root.placement_edge(&provider.name) {
            if pin.name != provider.name
                || pin.to.as_deref() != Some(provider.location.as_str())
                || !self.edge_valid(pin)
            {
                return false;
            }
            if pin.kind != PeerOptional {
                return matches!(pin.kind, Prod | Dev | Optional | Peer);
            }
        }
        let anchored = |node: &crate::Node| {
            node.edges_in.iter().any(|(from, key)| {
                let owner = &self.inventory.nodes[from];
                let request = &owner.edges_out[key];
                // A workspace link pins its target as firmly as a direct
                // registry request, and its dev edges participate too.
                let workspace = self.is_workspace(owner)
                    && root
                        .edges_out
                        .get(owner.package_name())
                        .is_some_and(|edge| edge.workspace() && self.edge_valid(edge));
                let direct = owner.in_node_modules() == Some("")
                    && root.edges_out.get(&owner.name).is_some_and(|edge| {
                        matches!(edge.kind, Prod | Dev | Optional | Peer)
                            && edge.to.as_deref() == Some(from.as_str())
                            && self.edge_valid(edge)
                    });
                (workspace || direct)
                    && owner.target.is_none()
                    && !owner.inert()
                    && owner.override_context.is_none()
                    && !owner.bundles(key)
                    && (matches!(request.kind, Prod | Optional | Peer)
                        || workspace && request.kind == Dev)
                    && self.edge_valid(request)
            })
        };
        // A required peer travels with the promoted plugin. Its provider
        // stays reachable even if the root declaration is only advisory.
        anchored(provider)
            || plugin
                .edges_out
                .get(&provider.name)
                .is_some_and(|edge| edge.kind == Peer)
                && (anchored(plugin)
                    || root.edges_out.get(&plugin.name).is_some_and(|request| {
                        // The root may currently lack the very plugin that
                        // this promotion would install. Its required peer
                        // must then survive even if every workspace only
                        // requested the plugin as an optional peer.
                        matches!(request.kind, Prod | Dev | Optional | Peer)
                            && request.to.is_none()
                            && request.override_key.is_none()
                            && modpkg_node_semver::Range::parse(&request.spec).is_ok()
                            && self.satisfied_by(request, plugin)
                    }))
    }

    // A named update drops workspace-local copies that were requested
    // only as optional peers. Do not promote them into a new root slot.
    // All outgoing peers must still pass shared_root_dependencies,
    // which checks whether each provider is retained or also retired.
    fn advisory_workspace_group(&self, name: &str, paths: &[String]) -> bool {
        let advisory = paths.iter().all(|path| {
            let Some(node) = self.inventory.get(path) else {
                return false;
            };
            let [(from, key)] = node.edges_in.as_slice() else {
                return false;
            };
            let owner = &self.inventory.nodes[from];
            let edge = &owner.edges_out[key];
            let source = &node.package["resolved"];
            edge.kind == crate::EdgeType::PeerOptional
                && node.in_node_modules() == Some(from.as_str())
                && self.is_workspace(owner)
                && !owner.bundles(key)
                && node.edges_out.values().all(crate::Edge::peer)
                && node.errors.is_empty()
                && !node.inert()
                && node.override_context.is_none()
                && edge.override_key.is_none()
                && self.edge_valid(edge)
                && (source.is_null()
                    || source.as_str().is_some_and(|url| {
                        url.starts_with("https://") || url.starts_with("http://")
                    }))
        });
        advisory
            && self.inventory.query("name", Some(name)).count() == paths.len()
            && self.inventory.nodes[""]
                .placement_edge(name)
                .is_none_or(|edge| edge.kind == crate::EdgeType::PeerOptional)
    }

    fn hoist_registry_packages(&mut self, shared: bool) -> Result<(usize, usize, usize), Error> {
        let mut protected = std::collections::HashSet::new();
        for (location, node) in self.inventory.iter() {
            if let Some((parent, _)) = location.rsplit_once("/node_modules/") {
                protected.insert(parent);
            }
            if let Some(target) = node.target.as_deref() {
                protected.insert(target);
            }
        }
        let mut groups = std::collections::BTreeMap::<String, Vec<String>>::new();
        for (location, node) in self.inventory.iter() {
            if self.dedupe_candidate(node)
                && !protected.contains(location)
                && !node.edges_in.is_empty()
                && (node.edges_out.is_empty() || shared)
                && node.version.is_some()
                && node.name == node.package_name()
                && self.registry_package_names(node) == [node.name.as_str()]
            {
                groups
                    .entry(node.name.clone())
                    .or_default()
                    .push(location.into());
            }
        }
        // Check destinations before mutating the inventory borrowed by protected.
        groups.retain(|name, _| !protected.contains(format!("node_modules/{name}").as_str()));
        let mut added = 0;
        let mut removed = 0;
        let mut changed = 0;
        for (name, paths) in groups {
            let Some(first) = self.inventory.get(&paths[0]) else {
                continue;
            };
            // Earlier groups can change which provider is visible. Check
            // the active graph before each move, including every consumer.
            let target = format!("node_modules/{name}");
            let replacing = self.inventory.get(&target).is_some();
            if !replacing && paths.len() < 2 {
                continue;
            }
            let drop_only = !replacing && self.advisory_workspace_group(&name, &paths);
            let mut retired = Vec::new();
            if paths.iter().any(|path| {
                self.inventory.get(path).is_none_or(|n| {
                    n.package != first.package
                        || !n.edges_out.is_empty()
                            && !self.shared_root_dependencies(n, &paths, drop_only, &mut retired)
                })
            }) {
                continue;
            }
            if let Some(current) = self.inventory.get(&target) {
                if !first.edges_out.is_empty()
                    || current.target.is_some()
                    || current.package["inBundle"] == true
                    || !current.edges_out.is_empty()
                    || current.version.is_none()
                    || current.version == first.version
                    || current.name != current.package_name()
                    || self.registry_package_names(current) != [name.as_str()]
                    || !self.can_replace_with(&target, first, &[])
                {
                    continue;
                }
                let valid = |node: &crate::Node| {
                    let source = &node.package["resolved"];
                    node.errors.is_empty()
                        && (source.is_null()
                            || source.as_str().is_some_and(|url| {
                                url.starts_with("https://") || url.starts_with("http://")
                            }))
                        && node.edges_in.iter().all(|(from, key)| {
                            self.edge_valid(&self.inventory.nodes[from].edges_out[key])
                        })
                };
                let invalid = paths.iter().any(|path| !valid(&self.inventory.nodes[path]));
                if !valid(current) || invalid {
                    continue;
                }
            }
            let promoted = if drop_only {
                None
            } else {
                Some(crate::Node::new(&target, first.package.clone())?)
            };
            let old: Vec<_> = paths
                .iter()
                .chain(&retired)
                .chain(replacing.then_some(&target))
                .filter_map(|p| self.inventory.delete(p))
                .collect();
            if let Some(promoted) = promoted {
                self.inventory.add(promoted);
            }
            self.resolve_edges();
            if self.apply_overrides().is_err()
                || self
                    .inventory
                    .iter()
                    .any(|(_, node)| node.edges_out.values().any(|edge| !self.edge_valid(edge)))
            {
                self.inventory.delete(&target);
                for node in old {
                    self.inventory.add(node);
                }
                self.resolve_edges();
                self.apply_overrides()?;
                continue;
            }
            added += usize::from(!replacing && !drop_only);
            changed += usize::from(replacing);
            removed += paths.len() + retired.len();
        }
        Ok((added, removed, changed))
    }
}

impl crate::Arborist {
    // A v1 lock serializes a linked project's dependencies under its link.
    // During a forced repair npm places the project's private, unconflicted
    // registry closure at the root. Keep each pin and move the whole group
    // only when no other edge could acquire a different provider.
    pub(crate) fn hoist_linked_pins(&self, tree: &mut Tree, owner: &str) -> Result<(), Error> {
        if self.install_strategy != crate::InstallStrategy::Hoisted
            || tree.original.as_ref().is_none_or(|lock| lock.version != 1)
        {
            return Ok(());
        }
        let prefix = format!("{owner}/node_modules/");
        let mut members = std::collections::BTreeMap::new();
        for (path, node) in tree.inventory.iter() {
            if !path.starts_with(&prefix) {
                continue;
            }
            let destination = format!("node_modules/{}", node.name);
            if node.in_node_modules() != Some(owner)
                || node.target.is_some()
                || node.package["inBundle"] == true
                || !tree.legacy_registry_pin(node)
                || tree.inventory.get(&destination).is_some()
                || node.edges_out.values().any(|edge| {
                    let target = edge.to.as_deref().unwrap_or_default();
                    edge.peer() || !tree.edge_valid(edge) || !target.starts_with(&prefix)
                })
            {
                return Ok(());
            }
            members.insert(node.name.clone(), path.to_owned());
        }
        for (path, node) in tree.inventory.iter() {
            if path == owner || path.starts_with(&prefix) {
                continue;
            }
            if node.edges_out.keys().any(|name| members.contains_key(name)) {
                return Ok(());
            }
        }
        for path in members.into_values() {
            tree.move_node(&path, "", true)?;
        }
        Ok(())
    }
}

// npm/cli 7acc3775 lib/node.js canDedupe and version getter.
// npm 11.21.3 compares current releases after an in-place package edit,
// even when different integrity values rule out the identity shortcut.
#[cfg(test)]
#[test]
fn dedupe_compares_current_package_versions() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let nested = "node_modules/a/node_modules/util";
    let slot = "node_modules/util";
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"a":"1","util":"*"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"*"}},
            (slot):{"version":"0.5.0","integrity":"old"},
            (nested):{"version":"1.0.0","integrity":"private"}
        }
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for (new, old, expected) in [
        ("0.5.0", "1.0.0", false),
        ("1.0.0", "1.0.0", true),
        ("2.0.0", "1.0.0", true),
        ("2.0.0", "3.0.0", false),
    ] {
        tree.inventory.nodes[slot].package["version"] = json!(new);
        tree.inventory.nodes[nested].package["version"] = json!(old);
        assert_eq!(tree.can_dedupe(nested, false, false), expected);
        assert!(tree.can_dedupe(nested, true, false));
    }
}

// npm/cli 7acc3775 test/node.js "canDedupe()" and Node.canDedupe's
// no-consumer branch. Only a live incoming edge requires an ancestor.
#[cfg(test)]
#[test]
fn a_detached_consumer_cannot_pin_a_private_copy() {
    use crate::{Arborist, Node, Shrinkwrap};
    use serde_json::json;

    let owner = "node_modules/a/node_modules/owner";
    let slot = "node_modules/a/node_modules/y";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"a":"1"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"owner":"1"}},
        (owner):{"version":"1.0.0","dependencies":{"y":"1"}},
        (slot):{"version":"1.0.0"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert!(!tree.can_dedupe(slot, false, false));
    tree.inventory.delete(owner).unwrap();
    assert!(tree.can_dedupe(slot, false, false));
    let replacement = Node::new(owner, json!({"version":"2.0.0"})).unwrap();
    tree.inventory.add(replacement);
    assert!(tree.can_dedupe(slot, false, false));
    assert!(!tree.can_dedupe("node_modules/a", true, true));
}

// npm/cli 7acc3775 lib/node.js canDedupe and lib/link.js get version.
// A target may change after both aliases captured their package objects.
#[cfg(test)]
#[test]
fn dedupe_reads_both_link_versions_before_reloading_edges() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    let nested = "node_modules/b/node_modules/a";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"project","dependencies":{"a":"file:local","b":"1"}},
        "local":{"name":"a","version":"1.0.0"},
        "other":{"name":"a","version":"2.0.0"},
        "node_modules/a":{"link":true,"resolved":"local"},
        "node_modules/b":{"version":"1.0.0","dependencies":{"a":"*"}},
        (nested):{"link":true,"resolved":"other"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for (top, child, expected) in [
        ("1.0.0", "2.0.0", false),
        ("3.0.0", "2.0.0", true),
        ("3.0.0", "3.0.0", true),
        ("3.0.0", "4.0.0", false),
    ] {
        tree.inventory.nodes["local"].package["version"] = json!(top);
        tree.inventory.nodes["other"].package["version"] = json!(child);
        assert_eq!(tree.can_dedupe(nested, false, false), expected);
        assert!(tree.can_dedupe(nested, true, false));
    }
}

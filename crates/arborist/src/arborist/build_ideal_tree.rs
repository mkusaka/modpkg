//! Queue of pending dependency requests from lib/arborist/build-ideal-tree.js.
//! The caller supplies registry manifests. Ordinary dependency and simple peer placement
//! is supported; reject unimplemented policies before returning a tree.
mod legacy_peers;
mod preview;
use crate::{Arborist, Edge, Error, Flags, Inventory, Node, Tree};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};

/// npm's default buildIdealTree can leave bundled edges missing until
/// extraction. Keep such a graph inspectable without making it a reify input.
#[derive(Debug)]
pub struct IdealPreview(Tree);

impl std::ops::Deref for IdealPreview {
    type Target = Tree;

    fn deref(&self) -> &Tree {
        &self.0
    }
}

impl Arborist {
    pub fn build_ideal_tree(
        root: Value,
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        Self::build_ideal_tree_with_lock(root, None, fetch)
    }

    pub fn build_ideal_tree_with_lock(
        root: Value,
        lock: Option<&Tree>,
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        Self::build_ideal_tree_with_updates(root, lock, &[], fetch)
    }

    pub fn build_ideal_tree_with_updates(
        root: Value,
        lock: Option<&Tree>,
        update_names: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        Self::new(".").build_ideal_tree_at(root, lock, update_names, fetch)
    }

    pub fn build_ideal_tree_at(
        &self,
        root: Value,
        lock: Option<&Tree>,
        update_names: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        self.build_ideal_tree_detailed(root, lock, update_names, fetch)
            .map_err(|failure| failure.error)
    }

    /// Include the conflicting provider for callers that render an ERESOLVE report.
    pub fn build_ideal_tree_detailed(
        &self,
        root: Value,
        lock: Option<&Tree>,
        update_names: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Box<crate::IdealTreeError>> {
        let mut current = None;
        let extract = |node: &Node, _: &std::path::Path| {
            Err(Error::new(
                "ENOTSUP",
                format!("Bundle extraction required for {}", node.location),
            ))
        };
        self.plan_ideal_tree(root, lock, update_names, fetch, Some(extract), &mut current)
            .map_err(|error| Box::new(crate::IdealTreeError { error, current }))
    }

    pub fn build_ideal_tree_with_bundles(
        &self,
        root: Value,
        lock: Option<&Tree>,
        update_names: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        extract: impl FnMut(&Node, &std::path::Path) -> Result<(), Error>,
    ) -> Result<Tree, Error> {
        self.plan_ideal_tree(root, lock, update_names, fetch, Some(extract), &mut None)
    }

    /// Inspect dependency placement before downloading bundled archives.
    /// An actual tree may already contain some or all of the bundled nodes.
    pub fn preview_ideal_tree(
        &self,
        root: Value,
        lock: Option<&Tree>,
        update_names: &[String],
        mut fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<IdealPreview, Error> {
        type Extract = fn(&Node, &std::path::Path) -> Result<(), Error>;
        let mut root = root;
        let links = self.defer_preview_links(&mut root)?;
        let legacy = !self.legacy_peer_deps
            && lock
                .and_then(|tree| tree.original.as_ref())
                .is_some_and(|lock| lock.version == 1);
        let mut peers = legacy_peers::Supplement::default();
        let gather = |edge: &Edge| {
            let pkg = fetch(edge)?;
            if legacy {
                peers.record(&pkg);
            }
            Ok(pkg)
        };
        let mut tree =
            self.plan_ideal_tree(root, lock, update_names, gather, None::<Extract>, &mut None)?;
        if legacy {
            peers.record_bundled(&tree, &mut fetch);
        }
        peers.apply(&mut tree)?;
        let mut preview = IdealPreview::with_metadata_links(tree)?;
        self.attach_preview_links(&mut preview, links, lock)?;
        Ok(preview)
    }

    fn conflicting_peer(&self, tree: &Tree, edge: &Edge, dep: &Node) -> Option<Value> {
        let target = tree.deepest_nesting_target(&edge.from, &edge.name)?;
        let provider = dep.edges_out.values().find_map(|peer| {
            if !peer.peer() {
                return None;
            }
            let location = tree.resolve(&target.location, &peer.name)?;
            let node = tree.inventory.get(&location)?;
            (!dep.accepts_peer(peer, node)).then_some(node)
        })?;
        let root = tree.root()?;
        let path = std::path::absolute(&self.path).ok()?;
        Some(serde_json::json!({
            "name":provider.name,
            "version":provider.version,
            "location":provider.location,
            "whileInstalling":{"name":root.name,"version":root.version,"path":path}
        }))
    }

    fn plan_ideal_tree(
        &self,
        root: Value,
        lock: Option<&Tree>,
        update_names: &[String],
        mut fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        mut extract: Option<impl FnMut(&Node, &std::path::Path) -> Result<(), Error>>,
        current: &mut Option<Value>,
    ) -> Result<Tree, Error> {
        let _ideal = crate::timing::start("idealTree");
        let init = crate::timing::start("idealTree:init");
        let rules =
            crate::package_extensions::PackageExtensions::new(root.get("packageExtensions"))?;
        let previous = lock
            .and_then(|tree| tree.original.as_ref())
            .and_then(|sw| sw.packages.get(""))
            .and_then(|entry| entry["packageExtensionsHash"].as_str());
        let changed = previous != rules.hash.as_deref();
        // A filesystem seed without a public lock can still have missing
        // requests. Explicit edits only invalidate the names being edited.
        let yarn = if self.yarn_hints
            && lock.is_none_or(|tree| tree.original.is_none())
            && !self.named_update
            && crate::Shrinkwrap::no_npm_lock(&self.path)
        {
            crate::Shrinkwrap::load_yarn(&self.path)
        } else {
            None
        };
        // Apply repairs once, including manifests fetched while resolving peer sets.
        let mut fetch = |edge: &Edge| {
            let value = match &yarn {
                Some(yarn) if !update_names.contains(&edge.name) => yarn.fetch(edge, &mut fetch)?,
                _ => fetch(edge)?,
            };
            rules.candidate(value)
        };
        let global_archive = self.global_install
            && self.install_strategy == crate::InstallStrategy::Shallow
            && lock.is_none();
        let mut inventory = Inventory::default();
        let mut root_node = Node::for_install("", root, self.legacy_peer_deps)?;
        super::rebuild::expand_bin_directory(&self.path, &mut root_node.package)?;
        // npm uses the project folder name only in the outer lock header.
        // A caller replaying an in-memory lock without a local project
        // should not acquire the process working directory as its name.
        // Preview real projects with the directory name indexed as name
        // and the manifest name indexed separately as packageName.
        let project_preview = extract.is_none() && self.path.join("package.json").is_file();
        if (root_node.name.is_empty() || project_preview)
            && (lock.is_none_or(|tree| tree.original.is_none())
                || self.path.join("package.json").is_file())
        {
            if let Ok(path) = self.path.canonicalize() {
                root_node.name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .into();
            }
        }
        let locals = self.load_local_nodes(&mut root_node, &self.overlays)?;
        let module_paths = super::workspace_modules::module_paths(&root_node, &locals);
        inventory.add(root_node);
        if let Some(locked) = lock {
            let previous_bundle = locked.project_bundle_members()?;
            for (loc, node) in locked.inventory.iter() {
                if loc.is_empty() {
                    continue;
                }
                if node.inert()
                    || node.target.is_some()
                    || (!loc.starts_with("node_modules/")
                        && super::workspace_modules::split(loc, &module_paths).is_none())
                {
                    continue;
                }
                // The lock holds the effective manifest, so changing a
                // matching rule requires fetching the original manifest again.
                if changed
                    && (node.package.get("packageExtensionsApplied").is_some()
                        || rules.would_match(
                            node.package_name(),
                            node.version.as_deref().unwrap_or_default(),
                        ))
                {
                    continue;
                }
                // Named refs cannot be compared against a pinned commit. A
                // changed root spec needs to be resolved again by pacote.
                if node.package["resolved"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("git+"))
                    && loc == format!("node_modules/{}", node.name)
                {
                    if let Some(old) = locked.original.as_ref().and_then(|l| l.packages.get("")) {
                        let previous = [
                            "dependencies",
                            "devDependencies",
                            "optionalDependencies",
                            "peerDependencies",
                        ]
                        .iter()
                        .find_map(|section| old[section][&node.name].as_str());
                        if inventory.nodes[""]
                            .edges_out
                            .get(&node.name)
                            .map(|edge| edge.raw_spec.as_str())
                            != previous
                        {
                            continue;
                        }
                    }
                }
                let mut retained = node.clone();
                retained.requested_optional_peer = false;
                retained.override_context = None;
                if previous_bundle.contains(loc) {
                    retained
                        .package
                        .as_object_mut()
                        .unwrap()
                        .shift_remove("inBundle");
                }
                for edge in retained.edges_out.values_mut() {
                    edge.reset_override(&retained.package);
                }
                inventory.add(retained);
            }
        }
        for (_, node) in locals.nodes {
            inventory.add(node);
        }
        let original = lock.and_then(|tree| tree.original.clone());
        let mut tree = Tree {
            supplied_virtual_root: false,
            unsaved_header: None,
            explicit_requests: Default::default(),
            unreviewed_scripts: Vec::new(),
            patch_recovery: None,
            peer_replacements: Vec::new(),
            trust_optional_peers: !self.save && update_names.is_empty() && self.removals.is_empty(),
            legacy_peer_deps: self.legacy_peer_deps,
            overlays: self.overlays.clone(),
            inventory,
            original,
        };
        tree.resolve_edges();
        tree.apply_overrides()?;
        // Pre-requires locks have no transitive edges until inflation.
        // Pruning these entries first discards their exact versions.
        let ancient = tree.original.as_ref().is_some_and(|lock| lock.ancient);
        let mut deferred_slots = Vec::new();
        if !ancient {
            // A provider referenced only by optional peers would be
            // pruned before #findHoistableNode can see the conflict.
            if !tree.trust_optional_peers
                && self.install_strategy == crate::InstallStrategy::Hoisted
                && tree.original.is_some()
            {
                let policy = crate::CanPlaceDep {
                    force_peer_deps: self.force_peer_deps,
                    prefer_dedupe: self.prefer_dedupe,
                    explicit_request: false,
                };
                tree.promote_root_peer_pins(
                    policy,
                    update_names,
                    lock,
                    &self.removals,
                    &mut deferred_slots,
                )?;
            }
            tree.prune_stale_except(true, false, &deferred_slots, false);
        }
        tree.inflate_legacy(update_names, &mut fetch, self.legacy_warnings);
        if ancient {
            tree.reload_edges()?;
            tree.prune_for_install(true);
        }

        // #nodeFromSpec (#9342): validate before #loadPeerSet walks a
        // manifest's peers. Local packages may legitimately omit a version.
        let mut fetch = |edge: &Edge| match fetch(edge) {
            Ok(ref pkg)
                if pkg["version"].as_str().is_none_or(str::is_empty) && edge.registry_request() =>
            {
                Err(Error::new("EINCOMPLETEMANIFEST", &edge.name))
            }
            Err(ref err)
                if err.code == "EFETCH" && err.message == "EMANIFESTMISMATCH: missing version" =>
            {
                Err(Error::new("EINCOMPLETEMANIFEST", &edge.name))
            }
            other => other,
        };

        // A stale nested dependency can shadow a valid hoisted copy. Remove
        // it before indexing requests, but only if every consumer can reuse
        // the ancestor (including consumers other than the direct parent).
        let shadows: Vec<_> = tree
            .inventory
            .iter()
            .filter_map(|(loc, node)| {
                let (owner, _) = loc.rsplit_once("/node_modules/")?;
                let edge = tree.inventory.get(owner)?.edges_out.get(&node.name)?;
                (edge.to.as_deref() == Some(loc)
                    && !edge.peer()
                    && !tree.edge_valid(edge)
                    && node.target.is_none()
                    && node.package["inBundle"] != true)
                    .then(|| loc.to_owned())
            })
            .collect();
        for loc in shadows {
            let node = &tree.inventory.nodes[&loc];
            let (owner, _) = loc.rsplit_once("/node_modules/").unwrap();
            let parent = owner
                .rsplit_once("/node_modules/")
                .map_or("", |(path, _)| path);
            let Some(provider) = tree.resolve(parent, &node.name) else {
                continue;
            };
            if node.edges_in.iter().all(|(from, name)| {
                let mut candidate = tree.inventory.nodes[from].edges_out[name].clone();
                candidate.to = Some(provider.clone());
                tree.edge_valid(&candidate)
            }) {
                tree.inventory.delete(&loc);
                tree.resolve_edges();
            }
        }
        let mut peers = super::load_peer_set::PeerSet::for_strategy(self.install_strategy);
        let mut requests = crate::place_dep::Requests::default();
        let mut pending = super::deps_queue::DepsQueue::default();
        pending.push(String::new());
        // A filtered install resolves requested workspace manifests first.
        // Other members still populate the public lock, but must not take
        // a hoisted slot merely because their path sorts first.
        let mut deferred_members = super::deps_queue::DepsQueue::default();
        // Place each new peer group before processing unrelated branches.
        // Otherwise two competing consumers can both be hoisted while their
        // incompatible providers are still waiting on the ordinary queue.
        let mut peer_queue = VecDeque::new();
        let mut deferred_peers = VecDeque::new();
        let mut failures = Vec::<(Edge, Error)>::new();
        let mut repaired = HashSet::new();
        let mut retried_peers = HashSet::new();
        let mut replacements = HashSet::new();
        let mut visited = HashSet::new();
        let mut updated = Vec::new();
        drop(init);
        let deps = crate::timing::start("idealTree:buildDeps");
        let mut loads = None;
        while let Some((from, peer_only)) = peer_queue
            .pop_front()
            .or_else(|| deferred_peers.pop_front())
            .map(|loc| (loc, true))
            .or_else(|| {
                pending
                    .pop_with_deferred(&mut deferred_members)
                    .map(|loc| (loc, false))
            })
        {
            let Some(source) = tree.inventory.get(&from) else {
                continue;
            };
            if self.unfollowed_sibling(&from) {
                continue;
            }
            if !visited.insert((from.clone(), source.version.clone(), peer_only)) {
                continue;
            }
            // Peer-only passes are a preparatory part of placement, not a
            // second visit to the package's normal dependency queue.
            let _node = if peer_only {
                None
            } else {
                crate::timing::start_node("idealTree", &from)
            };
            if let Some(extract) = &mut extract {
                if !peer_only
                    && lock.is_some()
                    && (tree.incomplete_bundle(source, true)?
                        || self.linked && tree.implicit_bundle(source)?)
                {
                    tree.load_bundle(&from, extract, false, Some(&mut replacements), &mut loads)?;
                    requests = crate::place_dep::Requests::default();
                }
            }
            let source = &tree.inventory.nodes[&from];
            let mut names: Vec<_> = source
                .edges_out
                .values()
                .filter(|edge| !peer_only || edge.peer())
                .map(|edge| edge.name.clone())
                .collect();
            // build-ideal-tree.js places sibling tasks in English name order.
            names.sort_by(|a, b| super::deps_queue::compare_paths(a, b));
            let first_peer = peer_queue.len();
            for name in names {
                let edge = tree.inventory.nodes[&from].edges_out[&name].clone();
                if tree.local_bundle_edge(&edge)
                    || extract.is_none() && tree.pending_archive_member(&edge)
                {
                    continue;
                }
                let workspace = !from.is_empty()
                    && tree
                        .inventory
                        .get(&from)
                        .is_some_and(|owner| owner.is_top() && tree.is_workspace(owner));
                edge.check_remote(workspace)?;
                if edge.spec.to_ascii_lowercase().starts_with("git+file:")
                    && ((!from.is_empty() && !workspace)
                        || !edge.spec.starts_with("git+file:///")
                        || edge.raw_spec != edge.spec)
                {
                    return Err(Error::new(
                        "EINVALIDGIT",
                        "Local git dependencies require a direct project declaration",
                    ));
                }
                let tarball = super::local::is_tarball(&edge.spec);
                if tarball && !from.is_empty() {
                    let parent = &tree.inventory.nodes[&from];
                    if parent.is_top() && !tree.is_workspace(parent)
                        || super::local::archive_request(&from, &parent.package, &edge.raw_spec)
                            .as_deref()
                            != Some(&edge.spec)
                    {
                        return Err(Error::new(
                            "ENOTSUP",
                            "Local archives require a project, workspace or archive parent",
                        ));
                    }
                    self.validate_tarball(&edge.spec)?;
                }
                let directory = !tarball
                    && (edge.spec.starts_with("file:")
                        || edge.spec.starts_with("./")
                        || edge.spec.starts_with("../"));
                let selected = if from.is_empty() {
                    self.overlays.is_empty() || self.include_workspace_root
                } else {
                    self.overlays.contains_key(&from)
                };
                // A named update should resolve the optional peer's own
                // range before a pending ordinary dependency can narrow it
                // (#9249). A missing peer alone never requests installation.
                let explicit = !directory
                    && update_names.contains(&name)
                    // #problemEdges keeps a valid workspace before checking
                    // named updates or explicit add requests. The consumer
                    // can use a registry range even though the owner links it.
                    && !edge
                        .to
                        .as_deref()
                        .and_then(|to| tree.inventory.get(to))
                        .is_some_and(|to| tree.is_workspace(to) && tree.edge_valid(&edge))
                    && (selected
                        || self.named_update
                            && (!edge.peer() || !peer_only && tree.named_peer_provider(&edge, lock))
                        || (peer_only
                            && self.overlays.is_empty()
                            && edge.kind == crate::EdgeType::PeerOptional
                            && edge.to.is_none()
                            && tree.has_pending_request(&edge)));
                let displaced = peers.take_displaced(&edge);
                if !explicit
                    && !displaced
                    && (edge.to.is_some() || edge.peer())
                    && tree.edge_installable(&edge)
                {
                    if let Some(to) = edge.to {
                        let next = tree.inventory.nodes[&to].target.clone().unwrap_or(to);
                        if edge.kind == crate::EdgeType::Workspace
                            && !self.overlays.is_empty()
                            && !self.overlays.contains_key(&next)
                        {
                            deferred_members.push(next);
                        } else {
                            pending.push(next);
                        }
                    }
                    continue;
                }
                // #fetchManifest caches a registry request across the
                // siblings reporting the same unsatisfied range.
                let retry_private = !explicit
                    && tree.retry_private_peer(&edge)
                    && retried_peers.insert((edge.name.clone(), edge.spec.clone()));
                if !explicit && !retry_private && self.check_peer_override(&tree, &edge)? {
                    continue;
                }
                if !displaced
                    && tree.trust_optional_peers
                    && edge.kind == crate::EdgeType::PeerOptional
                    && !tree.can_narrow_private_pin(&edge)
                    && (tree.original.is_some() || !tree.shadows_ancestor_pin(&edge))
                {
                    continue;
                }
                if !explicit
                    && !edge.from.contains("/node_modules/")
                    && tree.locked_optional_peer(&edge)
                    && !tree.can_refine_provider(&edge)
                {
                    // A hoisted transitive peer cannot nest its provider.
                    // Only repair a stale lock when its other consumers can
                    // accept a shared version satisfying this peer (#8726).
                    continue;
                }
                if directory
                    && edge.optional()
                    && self.directory_blocked(&edge, &tree.inventory.nodes[""])
                {
                    failures.push((edge, self.directory_error()));
                    continue;
                }
                if directory
                    && !self.linked
                    && !self.install_links
                    && edge.to.is_none()
                    && !self.directory_blocked(&edge, &tree.inventory.nodes[""])
                {
                    if let Some(unpack) = &mut extract {
                        if tree.add_archive_link(&edge, unpack)? {
                            requests = crate::place_dep::Requests::default();
                            continue;
                        }
                    }
                }
                if directory
                    && extract.is_none()
                    && tree.pending_metadata_link(&edge).is_some()
                    && !self.directory_blocked(&edge, &tree.inventory.nodes[""])
                {
                    continue;
                }
                if edge.kind == crate::EdgeType::Workspace || directory {
                    return Err(Error::new(
                        "ERESOLVE",
                        format!("Invalid local package {name}"),
                    ));
                }
                // A failed root provider cannot be replaced by a different
                // version for its peer consumer. Resolve the failure boundary
                // once all consumers have entered the graph.
                if edge.peer()
                    && edge.to.is_none()
                    && failures
                        .iter()
                        .any(|(failed, _)| failed.from.is_empty() && failed.name == edge.name)
                {
                    continue;
                }
                if edge.kind == crate::EdgeType::PeerOptional
                    && !explicit
                    && !update_names.contains(&name)
                    && self.install_strategy == crate::InstallStrategy::Hoisted
                    && tree.promote_optional_peer(&edge).is_some()
                {
                    requests = crate::place_dep::Requests::default();
                    continue;
                }
                let fetched = peers.cached_manifest(&edge).map_or_else(|| fetch(&edge), Ok);
                let manifest = match fetched {
                    Err(e) if displaced || retry_private => return Err(e),
                    Err(e)
                        if (edge.to.is_none() || tree.shadowed_optional_failure(&edge, &edge))
                            && tree.optional_failure_candidate(&edge)
                            && e.optional_fetch_failure(&edge)
                            && (!e.offline_cache_miss()
                                || edge.to.is_none() && edge.registry_request()) =>
                    {
                        // Record the unresolved private request. Recheck
                        // any visible hoisted candidate at finalization.
                        failures.push((Edge { to: None, ..edge }, e));
                        continue;
                    }
                    Err(e) if e.offline_cache_miss() && tree.locked_optional_peer(&edge) => {
                        continue;
                    }
                    Err(e)
                        if edge.optional()
                            && matches!(
                                e.code,
                                "ETARGET" | "E404" | "EALLOWGIT" | "EALLOWREMOTE"
                            ) =>
                    {
                        continue
                    }
                    other => other?,
                };
                let location = format!("node_modules/{name}");
                let mut dep = Node::for_install(&location, manifest, self.legacy_peer_deps)?;
                dep.override_context = tree.inventory.nodes[&from]
                    .override_context
                    .as_ref()
                    .map(|context| context.child(&edge));
                if !dep.dep_valid(&edge.spec) {
                    return Err(Error::new(
                        "ETARGET",
                        format!("No matching version for {name}@{}", edge.spec),
                    ));
                }
                if retry_private && self.check_peer_override(&tree, &edge)? {
                    continue;
                }
                if !explicit
                    && (self.install_strategy == crate::InstallStrategy::Nested
                        || self.install_strategy == crate::InstallStrategy::Shallow
                            && from.matches("/node_modules/").count() == 1)
                    && !self.strict_peer_conflicts()
                    && tree.private_pin_rejects(&edge, &dep)
                {
                    tree.peer_replacements.push(edge);
                    continue;
                }
                if from.is_empty()
                    && explicit
                    && self.install_strategy == crate::InstallStrategy::Hoisted
                    && tree.nest_previous_peers(&edge, &dep, &mut peer_queue, &mut pending)
                {
                    requests = crate::place_dep::Requests::default();
                }
                let mut constraints = peers.load(&tree, &from, &dep, &mut fetch)?;
                if self.force_peer_deps && edge.kind == crate::EdgeType::Peer {
                    if peer_only && tree.competing_peer_cycle(&edge, &constraints, &peer_queue) {
                        continue;
                    }
                    // A peer of a peer can close a direct conflict during
                    // lookahead. Recheck the real consumer at placement.
                    constraints.retain(|peer| {
                        let key = crate::can_place_dep::child_location("", &peer.edge.name);
                        !tree.inventory.get(&key).is_some_and(|provider| {
                            tree.forced_peer_group(&from, &peer.edge, provider)
                        })
                    });
                }
                let policy = crate::CanPlaceDep {
                    // A named update still fetches a newer candidate, but
                    // keeps the old one if another consumer needs its range.
                    explicit_request: explicit && !self.named_update,
                    force_peer_deps: self.force_peer_deps,
                    prefer_dedupe: self.prefer_dedupe,
                };
                if self.install_strategy == crate::InstallStrategy::Hoisted
                    && peers.refine_group(
                        &mut tree,
                        &from,
                        &dep,
                        self.strict_peer_conflicts(),
                        policy,
                        &mut pending,
                    )?
                {
                    // A retired private plugin can return at the same path and
                    // version under a new provider. Walk its outgoing edges again.
                    visited.retain(|(loc, _, _)| tree.inventory.get(loc).is_some());
                    requests = crate::place_dep::Requests::default();
                }
                let strategy = if !replacements.is_empty()
                    && replacements.contains(&crate::can_place_dep::child_location(&from, &name))
                {
                    crate::InstallStrategy::Nested
                } else {
                    self.install_strategy
                };
                let previous_size = tree.inventory.iter().len();
                let placement = tree.place_dep_request(
                    &edge,
                    &dep,
                    policy,
                    &mut requests,
                    &constraints,
                    strategy,
                );
                let mut placed = placement.inspect_err(|error| {
                    if error.code == "ERESOLVE" {
                        *current = self.conflicting_peer(&tree, &edge, &dep);
                    }
                })?;
                // Replacement and deduplication can detach an entire branch.
                // A later edge may restore the same location and version with
                // a new set of children, so the old visit must not suppress it.
                if tree.inventory.iter().len() < previous_size {
                    visited.retain(|(loc, _, _)| tree.inventory.get(loc).is_some());
                }
                if let Some(owners) = requests.restore_peers(&mut tree) {
                    visited.retain(|(loc, _, peers)| {
                        (*peers || !owners.contains(loc)) && tree.inventory.get(loc).is_some()
                    });
                    for owner in owners {
                        pending.push(owner);
                    }
                }
                if tree.inventory.nodes[&placed].target.is_some() {
                    // A cycle link refers to an ancestor already processed.
                    continue;
                }
                if self.install_strategy == crate::InstallStrategy::Hoisted
                    && (!self.strict_peer_conflicts()
                        || tree.trust_optional_peers
                            && tree.inventory.nodes[&placed]
                                .edges_out
                                .values()
                                .filter(|edge| edge.peer())
                                .all(|peer| peer.kind == crate::EdgeType::PeerOptional))
                    && tree.hoist_competing_consumer(&mut placed, &mut peer_queue, &mut pending)
                {
                    requests = crate::place_dep::Requests::default();
                }
                if explicit
                    && from.is_empty()
                    && self.install_strategy == crate::InstallStrategy::Hoisted
                    && lock
                        .and_then(|prior| prior.inventory.get(&placed))
                        .is_some_and(|prev| prev.version != dep.version)
                {
                    updated.push(placed.clone());
                }
                if displaced || explicit && edge.kind == crate::EdgeType::PeerOptional {
                    tree.inventory.nodes[&placed].requested_optional_peer = true;
                }
                if !super::bundles::names(&tree.inventory.nodes[&placed].package)?.is_empty() {
                    if let Some(extract) = &mut extract {
                        tree.load_bundle(
                            &placed,
                            extract,
                            global_archive,
                            Some(&mut replacements),
                            &mut loads,
                        )?;
                        requests = crate::place_dep::Requests::default();
                    }
                }
                if tree.inventory.nodes[&placed]
                    .edges_out
                    .values()
                    .any(Edge::peer)
                {
                    peer_queue.push_back(placed.clone());
                }
                // npm/cli #8726: a peerOptional was valid while missing. A
                // later branch can introduce an incompatible provider. Revisit
                // its consumers once per provider version to avoid churn.
                let provider = &tree.inventory.nodes[&placed];
                for (consumer, key) in &provider.edges_in {
                    let dependent = &tree.inventory.nodes[consumer];
                    let peer = &dependent.edges_out[key];
                    if peer.kind == crate::EdgeType::PeerOptional
                        && !tree.edge_valid(peer)
                        && repaired.insert((
                            consumer.clone(),
                            placed.clone(),
                            provider.version.clone(),
                        ))
                        && visited.remove(&(consumer.clone(), dependent.version.clone(), false))
                    {
                        pending.push(consumer.clone());
                    }
                }
                pending.push(placed);
            }
            if from.is_empty()
                && self.install_strategy == crate::InstallStrategy::Hoisted
                && peer_queue.len() > 1
                && !tree.inventory.nodes[""].has_overrides()
            {
                tree.order_root_peers(&mut peer_queue, &mut deferred_peers);
            }
            // Finish the forced or newly split outer group before its
            // private counterpart can claim a conflicting provider.
            if peer_only
                && (peers.advance_outer(&from, &peer_queue, first_peer) || self.force_peer_deps)
                && first_peer > 0
                && first_peer < peer_queue.len()
                && !from.contains("/node_modules/")
            {
                peer_queue.rotate_left(first_peer);
            }
            if from.is_empty() && !deferred_slots.is_empty() {
                for slot in deferred_slots.drain(..) {
                    tree.retry_updated_owner_peer(&slot, update_names);
                }
                requests = crate::place_dep::Requests::default();
            }
            // Providers kept alive only by a removed request must not force
            // the updated package's new peer group below the root.
            if from.is_empty() && !updated.is_empty() {
                tree.prune_updated_requests(&updated);
                requests = crate::place_dep::Requests::default();
            }
            let split = if self.install_strategy == crate::InstallStrategy::Hoisted {
                tree.split_sibling_peers(
                    &from,
                    first_peer,
                    self.strict_peer_conflicts(),
                    &mut peers,
                    &mut peer_queue,
                    &mut pending,
                )?
            } else if let Some(next) =
                tree.private_peer_selection(&from, first_peer, &peers, &peer_queue)
            {
                if next.edges_out.values().any(Edge::peer) {
                    peer_queue.push_back(next.location.clone());
                }
                tree.inventory.delete(&next.location);
                tree.inventory.add(next);
                tree.resolve_edges();
                true
            } else {
                false
            };
            if split {
                requests = crate::place_dep::Requests::default();
            }
        }
        drop(deps);
        let fix_flags = crate::timing::start("idealTree:fixDepFlags");
        // #initTree calls loadVirtual({ root }), marking the flags suspect
        // even if the dependency pass made no edits. #fixDepFlags prunes
        // extraneous peers on every lock replay, after resolving the group.
        tree.prune_stale_except(tree.original.is_none(), false, &[], true);
        if let Some(prior) = lock.filter(|_| !updated.is_empty()) {
            tree.dedupe_updated_peers(prior)?;
        }
        if lock.is_some()
            && !update_names.is_empty()
            && self.install_strategy == crate::InstallStrategy::Hoisted
        {
            tree.dedupe_requested_bundles(update_names)?;
        }
        tree.mark_optional_failures(failures)?;
        drop(fix_flags);
        for (loc, node) in tree.inventory.iter() {
            if node.inert() || self.unfollowed_sibling(loc) {
                continue;
            }
            if !loc.starts_with("node_modules/")
                && loc.contains("/node_modules/")
                && super::workspace_modules::split(loc, &module_paths).is_none()
            {
                return Err(Error::new(
                    "ENOTSUP",
                    format!("Nested external directory dependency at {loc}"),
                ));
            }
            if let Some(edge) = node.edges_out.values().find(|edge| {
                !(tree.edge_installable(edge)
                    || tree.local_bundle_edge(edge)
                    || extract.is_none()
                        && (tree.pending_archive_member(edge)
                            || tree.pending_metadata_link(edge).is_some())
                    || tree.workspace_peer_won(edge)
                    || self.force_peer_deps && tree.project_peer_override(edge)
                    || !self.strict_peer_conflicts() && tree.accepted_peer_override(edge)
                    || tree.locked_optional_peer(edge)
                    || tree.trust_optional_peers && edge.kind == crate::EdgeType::PeerOptional)
            }) {
                return Err(Error::new(
                    "ERESOLVE",
                    format!("Unresolved {} from {}", edge.name, node.location),
                ));
            }
        }
        self.resolve_patches(&mut tree)?;
        tree.mark_project_bundle_members()?;
        if extract.is_some() {
            // Include the layout scan even if no package needed extraction.
            loads
                .get_or_insert_with(|| crate::timing::Batch::new("reify:loadBundles"))
                .measure(|| tree.validate_bundle_layout(false, global_archive))?;
        }
        Ok(tree)
    }
}

impl Edge {
    pub(super) fn registry_request(&self) -> bool {
        modpkg_npm_package_arg::resolve(Some(&self.name), &self.spec, std::path::Path::new("."))
            .is_ok_and(|spec| spec.registry == Some(true))
    }
}

impl Error {
    fn offline_cache_miss(&self) -> bool {
        self.code == "ENOTCACHED"
            || self.code == "EFETCH" && self.message.starts_with("ENOTCACHED:")
    }

    // #nodeFromSpec records registry HTTP failures before #pruneFailedOptional
    // decides whether the requester can be omitted. The CLI preserves the
    // status in npm-registry-fetch's Display string under EFETCH.
    pub(super) fn optional_fetch_failure(&self, edge: &Edge) -> bool {
        if self.optional_resolution_failure() {
            return true;
        }
        let code = match self.code {
            "EFETCH" => self.message.strip_suffix(": registry request failed"),
            code => Some(code),
        };
        code.is_some_and(|code| {
            matches!(
                code.as_bytes(),
                b"E408" | b"E429" | [b'E', b'5', b'0'..=b'9', b'0'..=b'9']
            )
        }) && edge.registry_request()
    }

    pub(super) fn optional_resolution_failure(&self) -> bool {
        self.offline_cache_miss()
            || matches!(
                self.code,
                "ETARGET" | "E404" | "ENOVERSIONS" | "EINCOMPLETEMANIFEST"
            )
            || self.code == "EFETCH"
                && (self.message.starts_with("ETARGET:")
                    || self.message.starts_with("E404:")
                    || self.message.starts_with("ENOVERSIONS:"))
    }
}

impl Tree {
    fn pending_archive_member(&self, edge: &Edge) -> bool {
        let owner = &self.inventory.nodes[&edge.from];
        // #problemEdges skips an archive's own bundled names even
        // when they resolve to an incompatible hoisted package. Only
        // previews use this path. Reification still reads the archive.
        !owner.is_top() && owner.bundles(&edge.name) && !self.is_workspace(owner)
    }

    pub(super) fn independent_project_pin(&self, name: &str, node: &Node) -> bool {
        use crate::EdgeType::{Dev, Optional, Peer, Prod};

        let root = &self.inventory.nodes[""];
        root.edges_out.get(name).is_some_and(|pin| {
            matches!(pin.kind, Prod | Dev | Optional | Peer)
                && pin.to.as_deref() == Some(node.location.as_str())
                && pin.registry_request()
                && node.in_node_modules() == Some("")
                && node.target.is_none()
                && node.package_name() == name
                && !root.has_overrides()
                && self.edge_valid(pin)
        })
    }

    // PlaceDep stops at the first eligible location for a load
    // failure. A nested optional consumer's missing peer is its
    // sibling, not a root provider visible to unrelated branches.
    fn failed_peer_parent(&self, edge: &Edge) -> Option<&str> {
        let owner = self.inventory.get(&edge.from)?;
        if owner.target.is_some() {
            return None;
        }
        let parent = owner.in_node_modules()?;
        if self.inventory.nodes[""].edges_out.contains_key(&edge.name)
            && (parent.is_empty()
                || !edge
                    .to
                    .as_deref()
                    .and_then(|to| self.inventory.get(to))
                    .is_some_and(|node| self.independent_project_pin(&edge.name, node)))
        {
            return None;
        }
        if parent.is_empty() {
            return Some("");
        }
        if self.inventory.nodes[""].has_overrides() {
            return None;
        }
        // A deeper nested install has the same first target. Check
        // every physical ancestor so an intervening request, bundle
        // or link cannot turn a shared provider into a private failure.
        let private_request = |host: &Node, child: &Node| {
            host.target.is_none()
                && host.placement_edge(&edge.name).is_none()
                && !host.bundles(&edge.name)
                && host.edges_out.get(&child.name).is_some_and(|request| {
                    matches!(
                        request.kind,
                        crate::EdgeType::Prod | crate::EdgeType::Optional
                    ) && request.to.as_deref() == Some(child.location.as_str())
                        && self.edge_valid(request)
                })
        };
        let mut child = owner;
        let mut at = parent;
        while !at.is_empty() {
            let host = self.inventory.get(at)?;
            if !private_request(host, child) {
                // A shallow group can have several sibling requesters
                // or a cycle between them. Require a path back to the
                // group and reject edges that leave its private scope.
                if at != parent
                    || host.in_node_modules() != Some("")
                    || host.placement_edge(&child.name).is_some()
                {
                    return None;
                }
                let mut seen = indexmap::IndexSet::from([child.location.as_str()]);
                let mut cursor = 0;
                let mut rooted = false;
                while cursor < seen.len() {
                    let dep = self.inventory.get(seen[cursor])?;
                    cursor += 1;
                    for (from, name) in &dep.edges_in {
                        let requester = self.inventory.get(from)?;
                        if name != &dep.name || !private_request(requester, dep) {
                            return None;
                        }
                        if from == parent {
                            rooted = true;
                        } else if requester.in_node_modules() == Some(parent) {
                            seen.insert(requester.location.as_str());
                        } else {
                            return None;
                        }
                    }
                }
                if !rooted {
                    return None;
                }
            }
            child = host;
            at = host.in_node_modules()?;
        }
        Some(parent)
    }

    pub(super) fn optional_failure_candidate(&self, edge: &Edge) -> bool {
        match edge.kind {
            crate::EdgeType::Optional => return true,
            crate::EdgeType::PeerOptional => {
                return self.original.is_none()
                    && edge.to.is_some()
                    && self.failed_peer_parent(edge).is_some();
            }
            crate::EdgeType::Prod => {}
            crate::EdgeType::Peer if self.failed_peer_parent(edge).is_some() => {}
            _ => return false,
        }
        self.calc_dep_flags(Flags::default())[edge.from.as_str()].optional
    }

    // A later peer or sibling can hoist an incompatible copy after an
    // optional request failed. Keep that failure at its private path,
    // provided no other consumer would resolve through the new slot.
    fn shadowed_optional_failure(&self, edge: &Edge, current: &Edge) -> bool {
        // Required children of an optional branch use the same error
        // boundary. mark_optional_failures checks reachability again
        // once the complete graph (including shared owners) is known.
        let peer = edge.peer();
        if !(matches!(edge.kind, crate::EdgeType::Optional | crate::EdgeType::Prod)
            || peer && self.failed_peer_parent(current).is_some())
            || edge.spec != edge.raw_spec
            || modpkg_node_semver::Range::parse(&edge.spec).is_err()
            || self.edge_valid(current)
        {
            return false;
        }
        let Some(node) = current.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return false;
        };
        let mut request = current.clone();
        request.to.clone_from(&edge.to);
        if request != *edge
            || node.in_node_modules() != Some("")
            || node.target.is_some()
            || node.package_name() != edge.name
            || node.edges_in.len() < 2
            || node.inert()
            || self.inventory.nodes[&edge.from].target.is_some()
            || self.inventory.nodes[&edge.from].bundles(&edge.name)
        {
            return false;
        }
        // A direct non-advisory pin stays visible outside the failing
        // branch. A nested host can shadow it only when every ancestor
        // is an ordinary package and the pin is independently valid.
        let pinned = self.independent_project_pin(&edge.name, node);
        if peer && !pinned {
            return false;
        }
        let mut at = edge.from.as_str();
        loop {
            let Some(parent) = crate::node::package_parent(at) else {
                return false;
            };
            if parent.is_empty() {
                break;
            }
            let Some(host) = self.inventory.get(parent) else {
                return false;
            };
            if !pinned || host.target.is_some() || host.bundles(&edge.name) {
                return false;
            }
            at = parent;
        }
        node.edges_in.iter().all(|(from, key)| {
            if from.is_empty() {
                return pinned && key == &edge.name;
            }
            if from == &edge.from {
                return true;
            }
            let owner = &self.inventory.nodes[from];
            owner.in_node_modules() == Some("")
                && owner.target.is_none()
                && self.edge_valid(&owner.edges_out[key])
        })
    }

    // #pruneFailedOptional retains the error in the ideal inventory for
    // diagnostics. The entire branch stays off disk, but resolved members
    // still belong to the public lock.
    fn mark_optional_failures(&mut self, failures: Vec<(Edge, Error)>) -> Result<(), Error> {
        let mut failed = Vec::new();
        for (edge, err) in failures {
            let current = self
                .inventory
                .get(&edge.from)
                .and_then(|n| n.edges_out.get(&edge.name));
            let Some(current) = current else {
                continue;
            };
            if current != &edge && !self.shadowed_optional_failure(&edge, current) {
                continue;
            }
            let parent = if edge.peer() {
                let Some(parent) = self.failed_peer_parent(current) else {
                    continue;
                };
                parent
            } else {
                edge.from.as_str()
            };
            let loc = crate::can_place_dep::child_location(parent, &edge.name);
            if self.inventory.get(&loc).is_some() {
                continue;
            }
            let mut node = Node::new(&loc, serde_json::json!({}))?;
            node.errors.push(err);
            self.inventory.add(node);
            let advisory =
                (edge.kind == crate::EdgeType::PeerOptional).then_some((edge.from, edge.name));
            failed.push((loc, advisory));
        }
        if failed.is_empty() {
            return Ok(());
        }
        self.resolve_edges();
        let flags = self.calc_dep_flags(Flags::default());
        let mut inert = indexmap::IndexSet::new();
        let mut warnings = Vec::new();
        for (loc, advisory) in failed {
            if !flags[loc.as_str()].optional {
                return Err(self.inventory.nodes[&loc].errors[0].clone());
            }
            if let Some((from, name)) = advisory {
                let request = &self.inventory.nodes[&from].edges_out[&name];
                warnings.push(request.clone());
            }
            inert.extend(self.optional_set(&loc, &inert).unwrap());
        }
        self.peer_replacements.extend(warnings);
        for loc in inert {
            self.inventory.nodes[&loc].failed_optional = true;
        }
        Ok(())
    }

    // #queueNamedUpdates and #problemEdges include peer requests. A
    // provider owned exclusively by peers has no ordinary
    // edge to trigger the update. Refresh it on the consumer's normal
    // visit, not on the preparatory peer pass or after a fresh placement.
    fn named_peer_provider(&self, edge: &Edge, lock: Option<&Tree>) -> bool {
        let Some(to) = edge.to.as_deref() else {
            return false;
        };
        let Some(locked) = lock.and_then(|tree| tree.inventory.get(to)) else {
            return false;
        };
        let node = &self.inventory.nodes[to];
        edge.peer()
            && edge.override_key.is_none()
            && edge.raw_spec == edge.spec
            && modpkg_node_semver::Range::parse(&edge.spec).is_ok()
            && node.version.is_some()
            && node.package == locked.package
            && node.edges_in == locked.edges_in
            && (node.package["resolved"].is_null()
                || node.package["resolved"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("https://") || url.starts_with("http://")))
            && node.name == node.package_name()
            && node.target.is_none()
            && node.package["inBundle"] != true
            && self.edge_valid(edge)
            && (node.edges_in.len() == 1 && !edge.optional() || self.shared_peer_provider(node))
            && (node.edges_out.is_empty() || self.peer_uses_root_pins(node))
    }

    // A provider can rely on ordinary project pins without owning a
    // private branch. These packages stay required even if a replacement
    // drops the request. The normal placement pass checks new ranges.
    fn peer_uses_root_pins(&self, node: &Node) -> bool {
        let root = &self.inventory.nodes[""];
        node.in_node_modules() == Some("")
            && root.package.get("workspaces").is_none()
            && node.package.get("bundleDependencies").is_none()
            && node.package.get("bundledDependencies").is_none()
            && node.edges_out.values().all(|edge| {
                edge.kind == crate::EdgeType::Prod
                    && edge.override_key.is_none()
                    && edge.raw_spec == edge.spec
                    && modpkg_node_semver::Range::parse(&edge.spec).is_ok()
                    && self.edge_valid(edge)
                    && root
                        .edges_out
                        .get(&edge.name)
                        .is_some_and(|pin| pin.kind == crate::EdgeType::Prod)
                    && edge
                        .to
                        .as_deref()
                        .and_then(|path| self.inventory.get(path))
                        .is_some_and(|child| {
                            child.edges_out.is_empty()
                                && child.errors.is_empty()
                                && child.package["inBundle"] != true
                                && self.independent_project_pin(&edge.name, child)
                        })
            })
    }

    // Like Node.canReplaceWith, let each peer try its candidate against
    // every consumer. If the broad range's latest release is incompatible,
    // KEEP leaves the original lock in place for the narrower request.
    fn shared_peer_provider(&self, node: &Node) -> bool {
        let root = &self.inventory.nodes[""];
        let workspaces = !root.package["workspaces"].is_null()
            && root.edges_out.values().any(Edge::workspace);
        node.in_node_modules() == Some("")
            && !root.edges_out.contains_key(&node.name)
            && !root.has_overrides()
            // The provider must still be required. An optional peer can
            // narrow a shared update, never introduce an absent package.
            && node.edges_in.iter().any(|(from, key)| {
                self.inventory.nodes[from].edges_out[key].kind == crate::EdgeType::Peer
            })
            && node.edges_in.iter().all(|(from, key)| {
                let consumer = &self.inventory.nodes[from];
                let peer = &consumer.edges_out[key];
                // A workspace elsewhere in the graph cannot constrain a
                // provider held only by direct root consumers. Keep shared
                // workspace branches and filtered edits on the normal path.
                let root_only = !workspaces
                    || self.overlays.is_empty()
                        && matches!(consumer.edges_in.as_slice(), [(from, _)] if from.is_empty());
                root_only
                    && consumer.in_node_modules() == Some("")
                    && consumer.target.is_none()
                    && consumer.name == consumer.package_name()
                    && consumer.package["inBundle"] != true
                    && peer.peer()
                    && peer.override_key.is_none()
                    && peer.raw_spec == peer.spec
                    && modpkg_node_semver::Range::parse(&peer.spec).is_ok()
                    && self.edge_valid(peer)
            })
    }

    fn has_pending_request(&self, peer: &Edge) -> bool {
        // #9249 bypasses reuse for named updates, but a missing optional
        // peer alone cannot claim the root slot. When the first pending
        // direct owner already requests a subset of the peer range, let
        // that ordinary request place the provider before the peer pass.
        if self.original.is_none() && crate::node::package_parent(&peer.from) == Some("") {
            let first = self
                .inventory
                .iter()
                .map(|(_, node)| node)
                .filter(|node| {
                    node.in_node_modules() == Some("")
                        && node
                            .edges_out
                            .values()
                            .any(|edge| !edge.peer() && edge.to.is_none())
                })
                .min_by(|a, b| super::deps_queue::compare_paths(&a.location, &b.location));
            if first
                .and_then(|node| node.edges_out.get(&peer.name))
                .is_some_and(|edge| {
                    matches!(edge.kind, crate::EdgeType::Prod | crate::EdgeType::Optional)
                        && edge.to.is_none()
                        && modpkg_node_semver::subset_with(
                            &edge.spec,
                            &peer.spec,
                            Default::default(),
                        )
                        .unwrap_or(false)
                })
            {
                return false;
            }
        }
        self.inventory.iter().any(|(_, node)| {
            node.edges_out.get(&peer.name).is_some_and(|other| {
                !other.peer()
                    && !other.optional()
                    && other.to.is_none()
                    && modpkg_node_semver::intersects(&other.spec, &peer.spec).unwrap_or(false)
            })
        })
    }

    fn can_refine_provider(&self, edge: &Edge) -> bool {
        edge.to
            .as_deref()
            .and_then(|to| self.inventory.get(to))
            .is_some_and(|provider| {
                provider.edges_in.iter().all(|(from, name)| {
                    let constraint = &self.inventory.nodes[from].edges_out[name].spec;
                    modpkg_node_semver::intersects(constraint, &edge.spec).unwrap_or(false)
                })
            })
    }

    // #loadPeerSet places a fresh consumer below an incompatible
    // ancestor. Even with save disabled, its empty private slot must
    // isolate it from another branch or a required project peer.
    fn shadows_ancestor_pin(&self, edge: &Edge) -> bool {
        use crate::EdgeType::{Dev, Optional, Prod};

        let Some((parent, _)) = edge.from.rsplit_once("/node_modules/") else {
            return false;
        };
        let Some(owner) = self.inventory.get(parent) else {
            return false;
        };
        let Some(provider) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return false;
        };
        parent.starts_with("node_modules/")
            && owner.target.is_none()
            && !owner.edges_out.contains_key(&edge.name)
            && !self.inventory.nodes[""].has_overrides()
            && provider.target.is_none()
            && provider.name == provider.package_name()
            && !self.edge_valid(edge)
            && self
                .ancestry(parent)
                .skip(1)
                .any(|node| provider.in_node_modules() == Some(node.location.as_str()))
            && provider.edges_in.iter().any(|(from, name)| {
                let pin = &self.inventory.nodes[from].edges_out[name];
                (matches!(pin.kind, Prod | Dev | Optional)
                    || from.is_empty() && pin.kind == crate::EdgeType::Peer)
                    && self.edge_valid(pin)
                    && modpkg_node_semver::intersects(&pin.spec, &edge.spec).is_ok()
            })
    }

    // #8726: no-save skips repairs of incompatible optional peers.
    // A fresh private leaf is still narrowed when every incoming
    // request accepts the entire peer range.
    fn can_narrow_private_pin(&self, edge: &Edge) -> bool {
        let Some((parent, _)) = edge.from.rsplit_once("/node_modules/") else {
            return false;
        };
        let Some(host) = edge.to.as_deref().and_then(|loc| self.inventory.get(loc)) else {
            return false;
        };
        self.original.is_none()
            && parent.starts_with("node_modules/")
            && !self.inventory.nodes[""].has_overrides()
            && host.in_node_modules() == Some(parent)
            && host.name == host.package_name()
            && host.target.is_none()
            && host.edges_out.is_empty()
            && host.edges_in.iter().any(|(from, _)| from == parent)
            && host.edges_in.iter().all(|(from, name)| {
                let request = &self.inventory.nodes[from].edges_out[name];
                modpkg_node_semver::subset_with(&edge.spec, &request.spec, Default::default())
                    .unwrap_or(false)
            })
    }

    // A direct private pin and its peer may have overlapping ranges
    // even though neither selected version satisfies both. There is no
    // alternative slot in a nested or first-level shallow install.
    fn private_pin_rejects(&self, edge: &Edge, candidate: &Node) -> bool {
        if edge.kind != crate::EdgeType::Peer
            || edge.override_key.is_some()
            || !candidate.edges_out.is_empty()
            || candidate.name != candidate.package_name()
            || self.inventory.nodes[""].has_overrides()
        {
            return false;
        }
        let Some((parent, _)) = edge.from.rsplit_once("/node_modules/") else {
            return false;
        };
        let Some(provider) = self.placement_child(parent, &edge.name) else {
            return false;
        };
        let Some(owner) = self.inventory.get(parent) else {
            return false;
        };
        let consumer = &self.inventory.nodes[&edge.from];
        parent.starts_with("node_modules/")
            && owner.target.is_none()
            && !owner.bundles(&edge.name)
            && consumer.target.is_none()
            && provider.target.is_none()
            && provider.edges_out.is_empty()
            && provider.name == provider.package_name()
            && edge.to.as_deref() == Some(&provider.location)
            && !provider.dep_valid(&edge.spec)
            && owner.edges_out.get(&consumer.name).is_some_and(|direct| {
                direct.kind == crate::EdgeType::Prod
                    && direct.to.as_deref() == Some(&edge.from)
                    && self.edge_valid(direct)
            })
            && owner.edges_out.get(&edge.name).is_some_and(|pin| {
                pin.kind == crate::EdgeType::Prod
                    && pin.to == edge.to
                    && self.edge_valid(pin)
                    && modpkg_node_semver::intersects(&pin.spec, &edge.spec) == Ok(true)
                    && !candidate.dep_valid(&pin.spec)
            })
    }

    // #problemEdges revisits an invalid private peer from the previous
    // install. Fetch its requested version before #loadPeerSet decides
    // whether to warn or fail. A hoisted alternative is a separate case.
    fn retry_private_peer(&self, edge: &Edge) -> bool {
        let (Some(lock), Some(to)) = (&self.original, edge.to.as_deref()) else {
            return false;
        };
        let Some((parent, _)) = edge.from.rsplit_once("/node_modules/") else {
            return false;
        };
        edge.peer()
            && edge.registry_request()
            && edge.raw_spec == edge.spec
            && to == crate::can_place_dep::child_location(parent, &edge.name)
            && self.placement_child("", &edge.name).is_none()
            && lock
                .packages
                .get(&edge.from)
                .is_some_and(|pkg| pkg["peerDependencies"][&edge.name] == edge.spec)
            && lock.packages.contains_key(to)
            && self.overridden_peer(edge)
    }

    // npm tolerates a preexisting transitive peerOptional conflict when an
    // offline registry cannot provide a nested replacement or a newly placed
    // provider was pruned as extraneous. Keep edge_valid accurate for diagnostics.
    pub(super) fn locked_optional_peer(&self, edge: &Edge) -> bool {
        if edge.kind != crate::EdgeType::PeerOptional
            || edge.from.is_empty()
            || self.root().is_some_and(|root| {
                root.edges_out
                    .values()
                    .any(|direct| direct.to.as_deref() == Some(&edge.from))
            })
            || edge.spec != edge.raw_spec
        {
            return false;
        }
        let (Some(lock), Some(to)) = (&self.original, edge.to.as_deref()) else {
            return false;
        };
        if to != format!("node_modules/{}", edge.name) && !self.shadows_ancestor_pin(edge) {
            return false;
        }
        let Some(old) = lock.packages.get(&edge.from) else {
            return false;
        };
        old["peerDependencies"][&edge.name] == edge.spec
            && crate::node::dependency_metadata(&old["peerDependenciesMeta"], &edge.name)
                .is_some_and(crate::node::optional_peer)
            && [edge.from.as_str(), to].iter().all(|&location| {
                self.inventory.get(location).is_some_and(|node| {
                    node.target.is_none()
                        && node.version.is_some()
                        && lock.packages.get(location).is_some_and(|pkg| {
                            pkg["version"] == node.package["version"]
                                && pkg["resolved"] == node.package["resolved"]
                                && pkg["integrity"] == node.package["integrity"]
                        })
                })
            })
    }

    fn prune_updated_requests(&mut self, updated: &[String]) {
        // An invalid old provider is not a dependency of the new version.
        // Ignore just those edges during reachability analysis. Another
        // consumer can still keep an incompatible peer group in place.
        for loc in updated {
            let Some(node) = self.inventory.get(loc) else {
                continue;
            };
            let changed: Vec<_> = node
                .edges_out
                .values()
                .filter(|edge| !edge.peer() && edge.to.is_some() && !self.edge_valid(edge))
                .map(|edge| edge.name.clone())
                .collect();
            for name in changed {
                self.inventory.nodes[loc].edges_out[&name].to = None;
            }
        }
        self.prune_for_install(true);
        self.resolve_edges();
    }

    pub(super) fn prune_extraneous(&mut self) {
        self.prune_for_install(false);
    }
    fn prune_for_install(&mut self, keep_optional_peers: bool) {
        self.prune_stale(keep_optional_peers, false);
    }

    pub(super) fn prune_stale(&mut self, keep_optional_peers: bool, installed_only: bool) {
        self.prune_stale_except(keep_optional_peers, installed_only, &[], false);
    }

    fn prune_stale_except(
        &mut self,
        keep_optional_peers: bool,
        installed_only: bool,
        deferred: &[String],
        preserve_flags: bool,
    ) {
        let flags = self.flags_for_install(Flags::default(), keep_optional_peers);
        let mut stale = Vec::new();
        let mut overlaps = indexmap::IndexSet::new();
        for (&loc, state) in &flags {
            if !state.extraneous
                || self.shadowed_local(loc, None)
                || installed_only && crate::node::package_parent(loc).is_none()
                || deferred.iter().any(|slot| slot == loc)
            {
                continue;
            }
            stale.push(loc.to_owned());
            // #fixDepFlags runs before #idealTreePrune. A reachable but
            // extraneous optional peer can contribute an optional path
            // to a surviving dev dependency. A disconnected package has
            // all flags set and cannot supply this path.
            if self.original.is_some() && state.peer && state.optional && !state.dev {
                let node = &self.inventory.nodes[loc];
                // Link targets are reached without an outgoing edge.
                let children = node
                    .edges_out
                    .values()
                    .filter(|edge| edge.kind != crate::EdgeType::Dev)
                    .filter_map(|edge| edge.to.as_deref());
                for to in children.chain(node.target.as_deref()) {
                    if flags
                        .get(to)
                        .is_some_and(|f| !f.extraneous && (f.dev_optional || f.optional))
                    {
                        overlaps.insert(to);
                    }
                }
            }
        }
        if stale.is_empty() {
            return;
        }
        let overlaps = overlaps.into_iter().map(str::to_owned).collect();
        let mut removed = Vec::new();
        for loc in stale {
            if let Some(node) = self.inventory.delete(&loc) {
                if preserve_flags && !keep_optional_peers {
                    removed.extend(node.edges_in);
                }
            }
        }
        self.resolve_edges();
        self.inventory.pruned_optional_paths = overlaps;
        // npm retains the flags calculated just before pruning. Keep
        // the actual fallback edge visible for inspection without adding
        // an optional path to the previously shadowed provider.
        for (from, name) in removed {
            let Some(source) = self.inventory.get(&from) else {
                continue;
            };
            let edge = &source.edges_out[&name];
            if edge.kind == crate::EdgeType::PeerOptional {
                if let Some(to) = edge.to.clone() {
                    self.inventory
                        .pruned_peer_fallbacks
                        .entry(from)
                        .or_default()
                        .push(to);
                }
            }
        }
    }
}

// npm/cli 7acc3775 #pruneFailedOptional. A later valid provider or
// a changed request must not acquire an obsolete private load failure.
#[cfg(test)]
#[test]
fn late_hoists_recheck_the_failed_optional_request() {
    use crate::Shrinkwrap;
    use serde_json::json;

    for (requested, failed, shadow) in [("1", "1", false), ("2", "99", false), ("2", "2", true)] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"dependencies":{"group":"1","plugin":"1"}},
                "node_modules/group":{"version":"1.0.0","optionalDependencies":{"x":requested}},
                "node_modules/plugin":{"version":"1.0.0","dependencies":{"x":"1"}},
                "node_modules/x":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let owner = tree.inventory.get("node_modules/group").unwrap();
        let mut edge = owner.edges_out["x"].clone();
        edge.to = None;
        edge.spec = failed.to_owned();
        edge.raw_spec = failed.to_owned();
        tree.mark_optional_failures(vec![(edge, Error::new("ETARGET", "missing x"))])
            .unwrap();
        let private = tree.inventory.get("node_modules/group/node_modules/x");
        assert_eq!(private.is_some_and(Node::inert), shadow);
        assert!(!tree.inventory.get("node_modules/x").unwrap().inert());
    }
}

// npm/cli 7acc3775 test/calc-dep-flags.js "multiple links to one
// target keep the most permissive flags", combined with #fixDepFlags.
// The stale peer links have no edgesOut. Their shared target retains
// its devOptional overlap when only the dev alias survives pruning.
#[cfg(test)]
#[test]
fn advisory_links_preserve_one_optional_path_to_a_shared_dev_target() {
    use serde_json::json;

    let lock = crate::Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"plugin":"1"},"devDependencies":{"alias":"file:tools"}},
        "node_modules/plugin":{
            "version":"1.0.0","peerDependencies":{"tools":"1","other":"1"},
            "peerDependenciesMeta":{"tools":{"optional":true},"other":{"optional":true}}
        },
        "node_modules/tools":{"link":true,"resolved":"tools"},
        "node_modules/other":{"link":true,"resolved":"tools"},
        "node_modules/alias":{"link":true,"resolved":"tools"},
        "tools":{"name":"tools","version":"1.0.0","dependencies":{"kid":"1"}},
        "tools/node_modules/kid":{"version":"1.0.0"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let before = tree.calc_dep_flags(Flags::default());
    assert!(before["tools"].dev_optional);
    assert!(before["tools/node_modules/kid"].dev_optional);
    tree.prune_stale_except(false, false, &[], true);
    assert_eq!(tree.inventory.pruned_optional_paths, ["tools"]);
    let after = tree.calc_dep_flags(Flags::default());
    assert!(!after.contains_key("node_modules/tools"));
    assert!(!after.contains_key("node_modules/other"));
    assert!(after["node_modules/alias"].dev);
    assert!(after["tools"].dev_optional);
    assert!(after["tools/node_modules/kid"].dev_optional);
}

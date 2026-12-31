//! Queue of pending dependency requests from lib/arborist/build-ideal-tree.js.
//! The caller supplies registry manifests. Ordinary dependency and simple peer placement
//! is supported; reject unimplemented policies before returning a tree.
mod bundle_flags;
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

    fn absent_root_optional(&self, lock: Option<&Tree>, name: &str) -> bool {
        let location = crate::can_place_dep::child_location("", name);
        if lock.is_some_and(|previous| previous.inventory.get(&location).is_some()) {
            return false;
        }
        // Do not use a metadata miss to discard an earlier installation,
        // archive pin, dangling link or an ambiguous node_modules parent.
        let mut path = self.path.clone();
        for component in std::path::Path::new(&location).components() {
            let std::path::Component::Normal(part) = component else {
                return false;
            };
            path.push(part);
            match path.symlink_metadata() {
                Ok(info) if info.is_dir() => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return true,
                _ => return false,
            }
        }
        false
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
        let mut root_node = Node::new("", root)?;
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
            unsaved_header: None,
            optional_save_requests: Default::default(),
            explicit_requests: Default::default(),
            unreviewed_scripts: Vec::new(),
            patch_recovery: None,
            peer_replacements: Vec::new(),
            pre_bundle_providers: Default::default(),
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
        if !ancient {
            tree.prune_for_install(true);
        }
        tree.inflate_legacy(update_names, &mut fetch, self.legacy_warnings);
        if ancient {
            tree.reload_edges()?;
            tree.prune_for_install(true);
        }

        let mut mutated = !update_names.is_empty();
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
                mutated = true;
            }
        }
        let mut peers = super::load_peer_set::PeerSet::default();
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
                    mutated = true;
                }
            }
            let source = &tree.inventory.nodes[&from];
            let mut names: Vec<_> = source
                .edges_out
                .values()
                .filter(|edge| !peer_only || edge.peer())
                .map(|edge| edge.name.clone())
                .collect();
            names.sort();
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
                    && (selected
                        || self.named_update
                            && (!edge.peer() || !peer_only && tree.named_peer_leaf(&edge, lock))
                        || (peer_only
                            && self.overlays.is_empty()
                            && edge.kind == crate::EdgeType::PeerOptional
                            && edge.to.is_none()
                            && tree.has_pending_request(&edge)));
                // A broad alias request can accept an ancestor's tarball even
                // when the already placed sibling peer cannot use its version.
                let chosen_alias = peers.take_declared_alias(&edge);
                let accepts_provider = chosen_alias.as_ref().is_none_or(|(_, constraints)| {
                    edge.to
                        .as_deref()
                        .and_then(|loc| tree.inventory.get(loc))
                        .is_some_and(|provider| {
                            constraints.iter().all(|p| p.satisfied_by(provider))
                        })
                });
                if !explicit
                    && accepts_provider
                    && (edge.to.is_some() || edge.peer())
                    && tree.edge_installable(&edge)
                    && !(self.install_strategy == crate::InstallStrategy::Nested
                        && lock.is_none()
                        && update_names.is_empty()
                        && !self.global_install
                        && self.overlays.is_empty()
                        && tree.inherits_bundled_sibling(&edge))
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
                if !explicit && self.check_peer_override(&tree, &edge)? {
                    continue;
                }
                if tree.trust_optional_peers && edge.kind == crate::EdgeType::PeerOptional {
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
                            mutated = true;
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
                    mutated = true;
                    continue;
                }
                let (chosen, sibling_peers) = chosen_alias.map_or_else(
                    || (peers.take(&edge), Vec::new()),
                    |(manifest, constraints)| (Some(manifest), constraints),
                );
                let fetched = chosen.map_or_else(|| fetch(&edge), Ok);
                let fetched = match fetched {
                    Ok(ref pkg)
                        if !pkg["version"].is_string()
                            && modpkg_node_semver::Range::parse(&edge.spec).is_ok() =>
                    {
                        Err(Error::new("EINCOMPLETEMANIFEST", &name))
                    }
                    Err(ref err)
                        if err.code == "EFETCH"
                            && err.message == "EMANIFESTMISMATCH: missing version" =>
                    {
                        Err(Error::new("EINCOMPLETEMANIFEST", &name))
                    }
                    other => other,
                };
                let manifest = match fetched {
                    Err(e)
                        if edge.to.is_none()
                            && (edge.kind == crate::EdgeType::Optional
                                || edge.kind == crate::EdgeType::Prod
                                    && tree.calc_dep_flags(Flags::default())[from.as_str()]
                                        .optional)
                            && (matches!(e.code, "ETARGET" | "E404" | "EINCOMPLETEMANIFEST")
                                || e.uncached_public_packument
                                    && edge.from.is_empty()
                                    && edge.kind == crate::EdgeType::Optional
                                    && self.absent_root_optional(lock, &edge.name)
                                || e.code == "EFETCH"
                                    && (e.message.starts_with("ETARGET:")
                                        || e.message.starts_with("E404:"))) =>
                    {
                        failures.push((edge, e));
                        continue;
                    }
                    Err(e)
                        if (e.code == "ENOTCACHED"
                            || e.code == "EFETCH" && e.message.starts_with("ENOTCACHED:"))
                            && tree.locked_optional_peer(&edge) =>
                    {
                        continue;
                    }
                    Err(e)
                        if edge.optional()
                            && matches!(
                                e.code,
                                "ETARGET" | "E404" | "EALLOWGIT" | "EALLOWREMOTE"
                            ) =>
                    {
                        continue;
                    }
                    other => other?,
                };
                let mut dep = Node::new(&format!("node_modules/{name}"), manifest)?;
                dep.override_context = tree.inventory.nodes[&from]
                    .override_context
                    .as_ref()
                    .map(|context| context.child(&edge));
                if self.legacy_peer_deps {
                    dep.ignore_peers();
                }
                if !dep.dep_valid(&edge.spec) {
                    return Err(Error::new(
                        "ETARGET",
                        format!("No matching version for {name}@{}", edge.spec),
                    ));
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
                if self.install_strategy == crate::InstallStrategy::Hoisted
                    && peers.refine_group(
                        &mut tree,
                        &from,
                        &dep,
                        self.strict_peer_deps,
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
                constraints.extend(sibling_peers);
                let previous_size = tree.inventory.iter().len();
                let placement = tree.place_dep_request(
                    &edge,
                    &dep,
                    crate::CanPlaceDep {
                        // A named update still fetches a newer candidate, but
                        // keeps the old one if another consumer needs its range.
                        explicit_request: explicit && !self.named_update,
                        force_peer_deps: self.force_peer_deps,
                        prefer_dedupe: self.prefer_dedupe,
                    },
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
                if let Some(owner) = requests.restore_peers(&mut tree) {
                    visited.retain(|(loc, _, peers)| {
                        (*peers || loc != &owner) && tree.inventory.get(loc).is_some()
                    });
                    pending.push(owner);
                }
                if tree.inventory.nodes[&placed].target.is_some() {
                    // A cycle link refers to an ancestor already processed.
                    mutated = true;
                    continue;
                }
                if !self.strict_peer_deps
                    && self.install_strategy == crate::InstallStrategy::Hoisted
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
                if explicit && edge.kind == crate::EdgeType::PeerOptional {
                    tree.inventory.nodes[&placed].requested_optional_peer = true;
                }
                mutated = true;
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
                && tree.inventory.nodes[""].package["overrides"].is_null()
            {
                tree.order_root_peers(&mut peer_queue, &mut deferred_peers);
            }
            // Finish the first forced root group before an adjacent group
            // claims one of its providers via a conflicting peer.
            if self.force_peer_deps
                && peer_only
                && first_peer > 0
                && first_peer < peer_queue.len()
                && !from.contains("/node_modules/")
            {
                peer_queue.rotate_left(first_peer);
            }
            // Providers kept alive only by a removed request must not force
            // the updated package's new peer group below the root.
            if from.is_empty() && !updated.is_empty() {
                tree.prune_updated_requests(&updated);
                requests = crate::place_dep::Requests::default();
            }
            if self.install_strategy == crate::InstallStrategy::Hoisted
                && tree.split_sibling_peers(&from, first_peer, &mut peer_queue, &mut pending)
            {
                requests = crate::place_dep::Requests::default();
            }
        }
        drop(deps);
        let fix_flags = crate::timing::start("idealTree:fixDepFlags");
        // build-ideal-tree.js #fixDepFlags resets flags and prunes extraneous
        // nodes after mutating a tree loaded from disk. A fresh tree or an
        // unchanged lock may still contain a nested optional peer provider.
        if loads.is_some()
            && lock.is_none()
            && self.install_strategy == crate::InstallStrategy::Hoisted
            && !self.global_install
            && self.overlays.is_empty()
            && update_names.is_empty()
        {
            tree.remember_required_bundle_providers();
        }
        tree.prune_for_install(tree.original.is_none() || !mutated);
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
                    || !self.strict_peer_deps && tree.overridden_peer(edge)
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

impl Tree {
    fn pending_archive_member(&self, edge: &Edge) -> bool {
        let owner = &self.inventory.nodes[&edge.from];
        edge.to.is_none() && !owner.is_top() && owner.bundles(&edge.name)
    }

    // #pruneFailedOptional retains the error in the ideal inventory for
    // diagnostics, but excludes failed branches from both disk and the lock.
    fn mark_optional_failures(&mut self, failures: Vec<(Edge, Error)>) -> Result<(), Error> {
        let mut failed = Vec::new();
        for (edge, err) in failures {
            let current = self
                .inventory
                .get(&edge.from)
                .and_then(|n| n.edges_out.get(&edge.name));
            if current != Some(&edge) {
                continue;
            }
            let loc = crate::can_place_dep::child_location(&edge.from, &edge.name);
            if self.inventory.get(&loc).is_some() {
                continue;
            }
            let mut node = Node::new(&loc, serde_json::json!({}))?;
            node.errors.push(err);
            self.inventory.add(node);
            failed.push(loc);
        }
        if failed.is_empty() {
            return Ok(());
        }
        self.resolve_edges();
        let flags = self.calc_dep_flags(Flags::default());
        let mut inert = indexmap::IndexSet::new();
        for loc in failed {
            if !flags[loc.as_str()].optional {
                return Err(self.inventory.nodes[&loc].errors[0].clone());
            }
            inert.extend(self.optional_set(&loc, &inert).unwrap());
        }
        for loc in inert {
            self.inventory.nodes[&loc].failed_optional = true;
        }
        Ok(())
    }

    // #queueNamedUpdates and #problemEdges include peer requests. A
    // provider owned exclusively by mandatory peers has no ordinary
    // edge to trigger the update. Refresh it on the consumer's normal
    // visit, not on the preparatory peer pass or after a fresh placement.
    fn named_peer_leaf(&self, edge: &Edge, lock: Option<&Tree>) -> bool {
        let Some(to) = edge.to.as_deref() else {
            return false;
        };
        let Some(locked) = lock.and_then(|tree| tree.inventory.get(to)) else {
            return false;
        };
        let node = &self.inventory.nodes[to];
        edge.kind == crate::EdgeType::Peer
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
            && node.edges_out.is_empty()
            && self.edge_valid(edge)
            && (node.edges_in.len() == 1 || self.shared_peer_leaf(node))
    }

    // Like Node.canReplaceWith, let each peer try its candidate against
    // every consumer. If the broad range's latest release is incompatible,
    // KEEP leaves the original lock in place for the narrower request.
    fn shared_peer_leaf(&self, node: &Node) -> bool {
        let root = &self.inventory.nodes[""];
        node.in_node_modules() == Some("")
            && !root.edges_out.contains_key(&node.name)
            && root.package["workspaces"].is_null()
            && root.package["overrides"].is_null()
            && node.edges_in.iter().all(|(from, key)| {
                let consumer = &self.inventory.nodes[from];
                let peer = &consumer.edges_out[key];
                consumer.in_node_modules() == Some("")
                    && consumer.target.is_none()
                    && consumer.name == consumer.package_name()
                    && consumer.package["inBundle"] != true
                    && peer.kind == crate::EdgeType::Peer
                    && peer.override_key.is_none()
                    && peer.raw_spec == peer.spec
                    && modpkg_node_semver::Range::parse(&peer.spec).is_ok()
                    && self.edge_valid(peer)
            })
    }

    fn has_pending_request(&self, peer: &Edge) -> bool {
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
        if to != format!("node_modules/{}", edge.name) {
            return false;
        }
        let Some(old) = lock.packages.get(&edge.from) else {
            return false;
        };
        old["peerDependencies"][&edge.name] == edge.spec
            && old["peerDependenciesMeta"][&edge.name]["optional"] == true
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
        let stale: Vec<_> = self
            .flags_for_install(Flags::default(), keep_optional_peers)
            .into_iter()
            .filter(|(loc, flags)| flags.extraneous && !self.shadowed_local(loc, None))
            .map(|(loc, _)| loc.to_owned())
            .collect();
        if !stale.is_empty() {
            for loc in stale {
                self.inventory.delete(&loc);
            }
            self.resolve_edges();
        }
    }
}

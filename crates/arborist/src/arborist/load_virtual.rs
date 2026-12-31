//! Read the root, load ordinary nodes, then resolve links as in load-virtual.js.
use crate::{Arborist, Error, Inventory, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};

mod conflict;
mod damaged;
mod inspection;

#[derive(Clone, Copy, PartialEq, Eq)]
enum VirtualLoad {
    Strict,
    SuppliedMetadata,
    Disk,
    Inspection,
}

#[derive(Clone, Copy)]
enum WorkspaceSource<'a> {
    Lock,
    Live(&'a modpkg_map_workspaces::Workspaces),
    Supplied(&'a Node),
}

impl VirtualLoad {
    fn reads_disk(self) -> bool {
        matches!(self, Self::Inspection | Self::Disk)
    }

    fn package(self, package: Value, live: bool) -> Result<Value, Error> {
        if self.reads_disk() {
            crate::node::inspected_package(package, live)
        } else {
            Ok(package)
        }
    }

    fn link(self, meta: &Value) -> bool {
        // #loadFromShrinkwrap tests truthiness. Install validation and
        // the in-memory resolver still require a literal boolean.
        match self {
            Self::Strict | Self::SuppliedMetadata => meta["link"] == true,
            Self::Disk | Self::Inspection => crate::node::truthy(&meta["link"]),
        }
    }
}

// npm/cli 7acc3775 #loadNode derives the install name from the path,
// even when the project declares a different registry name.
fn virtual_root_folder(path: &std::path::Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    let name = path.file_name()?.to_str()?;
    let parent = path.parent()?.file_name().and_then(|s| s.to_str());
    match parent {
        Some(scope) if scope.starts_with('@') => Some(format!("{scope}/{name}")),
        _ => Some(name.to_owned()),
    }
}

impl Arborist {
    pub fn load_virtual(&self) -> Result<Tree, Error> {
        let lock = Shrinkwrap::load_virtual_metadata(&self.path)?;
        // PackageJson.normalize rejects a scalar before constructing
        // the root. Inspection falls back to the lock in that case.
        let manifest = super::reify::read_manifest(&self.path)
            .ok()
            .filter(|pkg| pkg.is_object() || pkg.is_array());
        let folder = virtual_root_folder(&self.path);
        self.read_disk_virtual(lock, manifest, VirtualLoad::Disk, folder)
    }

    /// Reuse a caller-provided virtual tree for one Arborist operation. The
    /// caller owns invalidation when a lock or manifest changes.
    pub fn load_virtual_cached<'a>(&self, slot: &'a mut Option<Tree>) -> Result<&'a Tree, Error> {
        if slot.is_none() {
            *slot = Some(self.load_virtual()?);
        }
        Ok(slot.as_ref().expect("loaded virtual tree"))
    }

    /// Hydrate a caller-owned tree, preferring the supplied lock metadata.
    /// An explicit root permits a missing lock. Strict installs still require
    /// a valid lockfile and use load_virtual_for_install instead.
    pub fn load_virtual_into<'a>(
        &self,
        root: &'a mut Tree,
        metadata: Option<Shrinkwrap>,
    ) -> Result<&'a mut Tree, Error> {
        let package = root
            .root()
            .ok_or_else(|| Error::new("ENOENT", "Missing root"))?;
        let supplied_virtual_root = metadata.is_none();
        let lock = match metadata {
            Some(lock) => lock,
            None => match Shrinkwrap::load_virtual_metadata(&self.path) {
                Ok(lock) => lock,
                Err(error) if error.code == "ENOLOCK" => {
                    Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{}}))?
                }
                Err(error) => return Err(error),
            },
        };
        // loadVirtual({root}) returns from #loadFromShrinkwrap before
        // assertRootOverrides only when the caller supplies root.meta.
        let mode = if supplied_virtual_root {
            VirtualLoad::Strict
        } else {
            VirtualLoad::SuppliedMetadata
        };
        let manifest = Some(package.package.clone());
        let hydrated = self.read_virtual_nodes(
            std::sync::Arc::new(lock),
            manifest,
            mode,
            None,
            WorkspaceSource::Supplied(package),
        )?;
        *root = hydrated;
        root.supplied_virtual_root = supplied_virtual_root;
        Ok(root)
    }

    pub fn load_virtual_for_install(&self) -> Result<Tree, Error> {
        self.validated_install_tree(Shrinkwrap::load(&self.path)?)
    }

    // Disk and CLI snapshot installs must honor the same per-invocation
    // directory grants. A lock entry alone never authorizes a sibling.
    fn validated_install_tree(&self, lock: Shrinkwrap) -> Result<Tree, Error> {
        lock.validate_install_locations(self.legacy_peer_deps, |location| {
            self.directories
                .as_ref()
                .is_some_and(|dirs| dirs.allows_location(&self.path, location))
        })?;
        self.read_virtual(lock, super::reify::read_manifest(&self.path).ok())
    }

    /// Use the same bytes for strict validation, virtual loading and the
    /// eventual save decision. No snapshot is shared across installs.
    pub fn load_install_snapshot<'a>(
        &self,
        bytes: &'a [u8],
    ) -> Result<(Tree, crate::shrinkwrap::InstallReference<'a>), Error> {
        let (lock, fields) = match Shrinkwrap::parse_at(&self.path, bytes) {
            // npm install can reconcile a package-lock conflict. CI and
            // load_virtual retain their strict, read-only parsing behavior.
            Err(err) if err.code == "EJSONPARSE" => {
                let lock = conflict::version_conflicts(self, bytes).ok_or(err)?;
                // Force rendering even if the result equals the local side.
                (lock, Value::Null)
            }
            result => result?,
        };
        let tree = self.validated_install_tree(lock)?;
        let original = tree
            .original
            .clone()
            .expect("virtual tree retains its lock");
        let reference = crate::shrinkwrap::InstallReference {
            bytes,
            fields: if original.version == 1 {
                Value::Null
            } else {
                fields
            },
            original,
        };
        Ok((tree, reference))
    }

    pub fn load_from_shrinkwrap(lock: Shrinkwrap, manifest: Option<Value>) -> Result<Tree, Error> {
        Self::new(".").read_virtual(lock, manifest)
    }

    pub(super) fn read_virtual(
        &self,
        lock: Shrinkwrap,
        manifest: Option<Value>,
    ) -> Result<Tree, Error> {
        self.read_virtual_shared(std::sync::Arc::new(lock), manifest)
    }

    pub(super) fn read_virtual_shared(
        &self,
        lock: std::sync::Arc<Shrinkwrap>,
        manifest: Option<Value>,
    ) -> Result<Tree, Error> {
        self.read_virtual_nodes(
            lock,
            manifest,
            VirtualLoad::Strict,
            None,
            WorkspaceSource::Lock,
        )
    }

    fn read_virtual_nodes(
        &self,
        lock: std::sync::Arc<Shrinkwrap>,
        manifest: Option<Value>,
        mode: VirtualLoad,
        folder: Option<String>,
        workspaces: WorkspaceSource<'_>,
    ) -> Result<Tree, Error> {
        // Keep the parsed lock intact as the original. Only node manifests
        // need mutable copies. Paths, link records and extras stay borrowed.
        let inspect = mode == VirtualLoad::Inspection;
        let has_root = lock.packages.contains_key("");
        let live_root = manifest.is_some();
        let replace_root = live_root && has_root;
        let root = manifest
            .or_else(|| lock.packages.get("").cloned())
            .unwrap_or_else(|| json!({}));
        let root = mode.package(root, live_root)?;
        // A live self-link reloads the root after its first snapshot.
        // Keep absent, null and empty names distinct from folder inference.
        let refresh_name = mode.reads_disk() && live_root && !crate::node::truthy(&root["name"]);
        let live_name = refresh_name.then(|| root.get("name").cloned());
        let mut root_node = Node::for_install("", root, self.legacy_peer_deps)?;
        if let Some(name) = folder {
            root_node.name = name;
            if !crate::node::truthy(&root_node.package["name"]) {
                root_node.package["name"] = root_node.name.clone().into();
            }
        }
        if mode.reads_disk() {
            crate::node::inspect_id(&mut root_node.package, live_root)?;
        }
        if let WorkspaceSource::Supplied(source) = workspaces {
            // Loading into an existing project does not re-infer its
            // installation name from the published package.
            root_node.name.clone_from(&source.name);
            root_node.manifest_name = source.manifest_name;
            root_node.manifest_name.restore(&mut root_node.package);
            root_node.inherit_workspaces(source)?;
        } else if matches!(workspaces, WorkspaceSource::Lock)
            && !root_node.package["workspaces"].is_null()
        {
            let base = std::path::Path::new("");
            // An explicit manifest replaces a lock root in its original slot.
            // Keep the previous remove-and-append order for a consumed root.
            let entries = lock
                .packages
                .iter()
                .filter_map(|(location, pkg)| {
                    if location.is_empty() {
                        replace_root.then_some(("", &root_node.package))
                    } else {
                        Some((location.as_str(), pkg))
                    }
                })
                .chain((!replace_root).then_some(("", &root_node.package)));
            let workspaces =
                modpkg_map_workspaces::map_virtual_entries(&root_node.package, entries, base)
                    .map_err(|e| Error::new(e.code, e.message))?;
            root_node.load_workspaces(workspaces, base)?;
        }
        let count = lock.packages.len() + usize::from(!has_root);
        let link_count = lock
            .packages
            .iter()
            .filter(|(location, pkg)| !location.is_empty() && mode.link(pkg))
            .count();
        let mut inventory = Inventory::with_virtual_capacity(count, count - link_count);
        let mut first_self_link = None;
        if let Some(name) = live_name.filter(|_| link_count > 0) {
            first_self_link = inspection::refresh_self_link(&mut root_node, &lock, name)?;
        }
        inventory.add(root_node);
        let mut links = Vec::with_capacity(link_count);
        for (location, meta) in &lock.packages {
            if location.is_empty() {
                continue;
            }
            if mode.link(meta) {
                links.push((location, meta));
            } else {
                let package = mode.package(meta.clone(), false)?;
                let mut node = Node::for_install(location, package, self.legacy_peer_deps)?;
                // #loadNode fills a falsy name from the package folder
                // before inventory indexing or the creation of aliases.
                // Keep the original lock and strict install inputs intact.
                if mode.reads_disk() && !crate::node::truthy(&node.package["name"]) {
                    node.package["name"] = node.name.clone().into();
                }
                if mode.reads_disk() {
                    crate::node::inspect_id(&mut node.package, false)?;
                }
                // npm constructs non-links in lock order. A later parent
                // changes isTop but does not undo the initial dev edges.
                // Install paths never trust dev specs from nested records.
                if mode.reads_disk()
                    && matches!(meta["devDependencies"], Value::Object(_) | Value::Array(_))
                    && node
                        .in_node_modules()
                        .is_some_and(|parent| inventory.get(parent).is_none())
                {
                    node.inspect_as_top()?;
                }
                // Non-links are loaded before links. When Node.root later
                // attaches a Link it detaches the old physical subtree at
                // that slot. Skip indexing those rows for inspection only.
                if inspect
                    && link_count > 0
                    && location.match_indices('/').any(|(i, _)| {
                        let parent = lock.packages.get(&location[..i]);
                        parent.is_some_and(|meta| mode.link(meta))
                    })
                {
                    continue;
                }
                node.locked_git = node.package["resolved"]
                    .as_str()
                    .is_some_and(crate::dep_valid::git_resolution);
                inventory.add(node);
            }
        }
        for (location, meta) in links {
            let target = meta["resolved"]
                .as_str()
                .ok_or_else(|| Error::new("EMISSINGTARGET", location))?;
            let normalized = Shrinkwrap::link_target_key(target);
            let target = normalized.as_ref();
            let target_node = inventory.get(target).ok_or_else(|| Error::new("EMISSINGTARGET",
                format!("Missing target in lock file: \"{target}\" is referenced by \"{location}\" but does not exist.\nTo fix:\n1. rm package-lock.json\n2. npm install")))?;
            // Link destinations must be physical nodes, as for
            // Tree::link_destination. An earlier link is not a target.
            if target_node.target.is_some() {
                return Err(Error::new("EMISSINGTARGET", target));
            }
            // A link has no outgoing requests. Revalidating declarations
            // at a different location can incorrectly enable target dev
            // dependencies. Keep the separate strict install preflight.
            let snapshot = first_self_link.take_if(|link| link.location == *location);
            let link = if let Some(link) = snapshot {
                link
            } else if mode.reads_disk() {
                crate::link::link_node(location, target_node)?
            } else {
                Node::with_target_mode(
                    location,
                    target_node.package.clone(),
                    Some(target.to_owned()),
                    self.legacy_peer_deps,
                )?
            };
            inventory.add(link);
        }
        if inspect {
            // #resolveLinks runs after every physical node. The last link
            // wins its case-insensitive slot even if listed first on disk.
            let count = inventory.nodes.len();
            inventory = inventory.inspected_children();
            if inventory.nodes.len() != count {
                for index in 0..inventory.nodes.len() {
                    let node = &inventory.nodes[index];
                    if let Some(target) = node.target.as_deref() {
                        if inventory.get(target).is_none() {
                            return Err(Error::new("EMISSINGTARGET", target));
                        }
                    } else if node.package.get("devDependencies").is_some()
                        && node
                            .in_node_modules()
                            .is_some_and(|parent| inventory.get(parent).is_none())
                    {
                        // A later child of a displaced spelling was
                        // constructed without a parent in Node.root.
                        inventory.nodes[index].inspect_as_top()?;
                    }
                }
            }
        }
        inventory.virtual_inspection = mode.reads_disk();
        let mut tree = Tree::from_inventory(inventory, self.legacy_peer_deps);
        tree.original = Some(lock);
        // #setWorkspaces discovers the live names before checking root
        // overrides. A stale lock name must not trigger EOVERRIDE first.
        match workspaces {
            WorkspaceSource::Live(members) if !members.is_empty() => {
                tree.set_workspaces(members.clone(), &self.path)?;
            }
            _ => {
                tree.resolve_edges();
                tree.propagate_overrides(mode != VirtualLoad::SuppliedMetadata)?;
            }
        }
        Ok(tree)
    }
}

impl Tree {
    /// npm's checkRootEdges. A lock reconstructed in memory or an ancient
    /// shrinkwrap cannot provide a reliable comparison with the manifest.
    pub fn flags_suspect(&self, loaded_from_disk: bool) -> Result<bool, Error> {
        // loadVirtual({ root }) marks the descendants suspect before
        // checkRootEdges. Supplying root.meta instead uses the normal path.
        if self.supplied_virtual_root {
            return Ok(true);
        }
        if !loaded_from_disk {
            return Ok(false);
        }
        let Some(lock) = self.original.as_ref().filter(|l| !l.ancient) else {
            return Ok(false);
        };
        let Some(root) = self.root() else {
            return Ok(true);
        };
        let Some(pkg) = lock.packages.get("") else {
            return Ok(!root.edges_out.is_empty());
        };
        if !pkg.is_object() {
            return Err(Error::new("EINVALIDPACKAGEDATA", ""));
        }

        // checkRootEdges compares declarations without rebuilding a second
        // dependency graph. Keep shadowed declarations except for the
        // production copy of an optional dependency.
        use crate::node::{dependency_entries, dependency_metadata, optional_peer};
        use crate::EdgeType::*;
        let peers = &pkg["peerDependenciesMeta"];
        let optional = &pkg["optionalDependencies"];
        let mut count = 0;
        let mut changed = false;
        for (field, kind) in [
            ("devDependencies", Dev),
            ("optionalDependencies", Optional),
            ("peerDependencies", Peer),
            ("dependencies", Prod),
        ] {
            for (key, raw) in dependency_entries(&pkg[field]) {
                let name = key.as_ref();
                if kind == Prod && dependency_metadata(optional, name).is_some() {
                    continue;
                }
                // #checkRootEdges compares type and spec only. The live
                // root already validated its own declarations. A stale
                // non-string lock spec compares unequal below, and the
                // lock's acceptDependencies do not participate.
                let expected = if kind == Peer
                    && dependency_metadata(peers, name).is_some_and(optional_peer)
                {
                    PeerOptional
                } else {
                    kind
                };
                if changed {
                    continue;
                }
                // checkRootEdges looks up edges in a CaseInsensitiveMap
                // but deletes from a Set of exact names. A duplicate spelling
                // can match the same edge without covering another request.
                let Some(live) = root.placement_edge(name) else {
                    changed = true;
                    continue;
                };
                count += usize::from(live.name == name);
                changed = live.kind != expected || Some(live.spec.as_str()) != raw.as_str();
            }
        }
        if !pkg["workspaces"].is_null() {
            let base = std::path::Path::new("");
            let members = modpkg_map_workspaces::map_virtual_entries(
                pkg,
                lock.packages
                    .iter()
                    .map(|(path, value)| (path.as_str(), value)),
                base,
            )
            .map_err(|e| Error::new(e.code, e.message))?;
            // checkRootEdges visits every spelling in the lock's virtual
            // map. A later case variant can replace the live slot, but
            // cannot satisfy the first member's distinct directory too.
            changed |= members.iter().any(|(name, path)| {
                !path.as_os_str().is_empty() && !root.edges_out.contains_key(name)
            });
            // Retain workspace-specific normalization, including "." and
            // duplicate names, without cloning unrelated manifest fields.
            let projection = json!({"name":pkg["name"],"workspaces":pkg["workspaces"]});
            let mut expected = Node::new("", projection)?;
            expected.load_workspaces(members, base)?;
            count += expected.edges_out.len();
            changed |= expected.edges_out.iter().any(|(name, edge)| {
                root.edges_out
                    .get(name)
                    .is_none_or(|live| !live.workspace() || live.spec != edge.spec)
            });
        }
        Ok(changed || root.edges_out.len() != count)
    }

    /// Preserve the lock's flags if its declarations still match. An edited
    /// manifest invalidates even transitive flags, including optional peers.
    pub fn virtual_flags(&self) -> Result<indexmap::IndexMap<&str, crate::Flags>, Error> {
        let Some(lock) = &self.original else {
            return Ok(self.calc_dep_flags(crate::Flags::default()));
        };
        if self.flags_suspect(true)? {
            return Ok(self.calc_dep_flags(crate::Flags::default()));
        }
        let mut flags = indexmap::IndexMap::new();
        for (loc, node) in self.inventory.iter() {
            // loadVirtual resets the project root and copies all five
            // flags from the target when constructing each link.
            let target = node.target.as_deref().unwrap_or(loc);
            if target.is_empty() {
                flags.insert(loc, crate::Flags::default());
                continue;
            }
            let meta = lock.packages.get(target).unwrap_or(&Value::Null);
            let flag = |key: &str| crate::node::truthy(&meta[key]);
            let dev = flag("dev");
            let optional = flag("optional");
            let data = crate::Flags {
                dev,
                optional,
                peer: flag("peer"),
                extraneous: flag("extraneous"),
                dev_optional: dev || optional || flag("devOptional"),
            };
            flags.insert(loc, data);
        }
        Ok(flags)
    }

    /// Recompute outgoing and incoming edges after a batch of direct inventory
    /// edits. Resolve the graph before propagating root override rules.
    pub fn reload_edges(&mut self) -> Result<(), Error> {
        for index in 0..self.inventory.nodes.len() {
            // Link.version follows the live target, while package and pkgid
            // keep their snapshots when the target manifest changes.
            let link = &self.inventory.nodes[index];
            let target = link.target.as_deref().and_then(|loc| self.inventory.get(loc));
            if let Some(target) = target {
                let version = target.package["version"].as_str();
                if link.version.as_deref() != version {
                    self.inventory.nodes[index].version = version.map(str::to_owned);
                }
            }
            let node = &mut self.inventory.nodes[index];
            node.override_context = None;
            for edge in node.edges_out.values_mut() {
                if edge.override_key.is_some() {
                    edge.reset_override(&node.package);
                }
            }
        }
        self.resolve_edges();
        self.apply_overrides()
    }

    pub(crate) fn resolve_edges(&mut self) {
        let count = self.inventory.nodes.len();
        let mut filled = Vec::new();
        for node in self.inventory.nodes.values_mut() {
            if self.legacy_peer_deps {
                node.ignore_peers();
            }
            // Fresh inventories have no incoming lists to reuse.
            if filled.is_empty() && !node.edges_in.is_empty() {
                filled.resize(count, 0usize);
            }
        }
        // Only values change during resolution. Both IndexMaps keep their
        // insertion order, including when an edge points back to its source.
        let mut candidate = String::new();
        for source in 0..count {
            for slot in 0..self.inventory.nodes[source].edges_out.len() {
                let (from, node) = self.inventory.nodes.get_index(source).unwrap();
                let (name, edge) = node.edges_out.get_index(slot).unwrap();
                let Some(target) = self.resolve_index(from, name, &mut candidate) else {
                    self.inventory.nodes[source].edges_out[slot].to = None;
                    continue;
                };
                let changed = edge.to.as_ref() != Some(&candidate);
                let incoming = &self.inventory.nodes[target].edges_in;
                let position = if let Some(next) = filled.get_mut(target) {
                    let position = *next;
                    *next += 1;
                    position
                } else {
                    incoming.len()
                };
                // Resolve every request from scratch. Reuse a pair only if
                // both identities still match in the new traversal order.
                let prior = incoming.get(position);
                if prior.is_none_or(|(loc, dep)| loc != from || dep != name) {
                    let request = (from.clone(), name.clone());
                    let entries = &mut self.inventory.nodes[target].edges_in;
                    if position == entries.len() {
                        entries.push(request);
                    } else {
                        entries[position] = request;
                    }
                }
                if changed {
                    self.inventory.nodes[source].edges_out[slot].to = Some(candidate.clone());
                }
            }
        }
        for (node, size) in self.inventory.nodes.values_mut().zip(filled) {
            node.edges_in.truncate(size);
        }
        // A post-prune peer fallback lasts only while the edge stays
        // attached to that provider. If a private provider intervenes,
        // removing it later creates an ordinary edge to the ancestor.
        let nodes = &self.inventory.nodes;
        self.inventory.pruned_peer_fallbacks.retain(|from, targets| {
            let Some(source) = nodes.get(from) else {
                return false;
            };
            targets.retain(|to| {
                source.edges_out.values().any(|edge| {
                    edge.kind == crate::EdgeType::PeerOptional && edge.to.as_ref() == Some(to)
                })
            });
            !targets.is_empty()
        });
    }

    pub(crate) fn resolve(&self, from: &str, name: &str) -> Option<String> {
        let mut candidate = String::new();
        self.resolve_index(from, name, &mut candidate)?;
        Some(candidate)
    }

    fn resolve_index(&self, from: &str, name: &str, candidate: &mut String) -> Option<usize> {
        // Normalize only the requested child name. Parent locations are
        // already resolved inventory identities and must retain their case.
        let name = crate::case_insensitive_map::normalize(name);
        let mut parent = from;
        loop {
            candidate.clear();
            candidate.reserve(parent.len() + "/node_modules/".len() + name.len());
            if !parent.is_empty() {
                candidate.push_str(parent);
                candidate.push('/');
            }
            candidate.push_str("node_modules/");
            candidate.push_str(&name);
            if let Some(index) = self.inventory.child_position(candidate) {
                return Some(index);
            }
            if parent.is_empty() {
                return None;
            }
            // Display scans use dummy parents for requested workspace
            // dependencies. Do not expose these as ordinary packages.
            if self.inventory.display_ancestors {
                if let Some(path) = super::load_actual::display_parent(parent) {
                    parent = path;
                    continue;
                }
            }
            // Existing nodes follow Node.resolveParent. Keep the path
            // fallback only for speculative placements not yet indexed.
            parent = match self.inventory.get(parent) {
                Some(node) => self.resolve_parent_location(node)?,
                None => parent
                    .rsplit_once("/node_modules/")
                    .map_or("", |(path, _)| path),
            };
        }
    }
}

#[cfg(test)]
mod borrowed_lock {
    use super::*;
    use std::fs;

    // npm/cli 7acc3775 lib/node.js _loadDeps and lib/arborist/load-virtual.js.
    // legacyPeerDeps bypasses invalid peer declarations before making edges.
    #[test]
    fn legacy_virtual_peers_skip_validation_on_roots_children_and_link_targets() {
        for path in ["", "node_modules/pkg", "local"] {
            for invalid in [json!(null), json!(31)] {
                let mut packages = json!({
                    "":{"name":"root","dependencies":{"pkg":"1","local":"file:local"}},
                    "node_modules/pkg":{"version":"1.0.0"},
                    "node_modules/local":{"link":true,"resolved":"local"},
                    "local":{"name":"local","version":"1.0.0"}
                });
                packages[path]["peerDependencies"] = json!({"peer":invalid});
                let data = json!({"lockfileVersion":3,"packages":packages});
                let read = |legacy| {
                    let lock = Shrinkwrap::from_json(data.clone()).unwrap();
                    Arborist::new(".")
                        .with_legacy_peer_deps(legacy)
                        .read_virtual(lock, None)
                };
                assert_eq!(read(false).unwrap_err().code, "EINVALIDSPEC");
                let tree = read(true).unwrap();
                let node = tree.inventory.get(path).unwrap();
                assert_eq!(node.package["peerDependencies"]["peer"], invalid);
                assert!(!node.edges_out.contains_key("peer"));
                assert_eq!(tree.root().unwrap().edges_out.len(), 2);
                assert_eq!(tree.flags_suspect(true).unwrap(), path.is_empty());
            }
        }
    }

    // npm/cli 7acc3775 lib/node.js resolve() and resolveParent, exercised
    // through loadVirtual with and without a parent package record.
    #[test]
    fn resolve_skips_siblings_of_an_orphaned_package() {
        let consumer = "node_modules/missing/node_modules/consumer";
        let sibling = "node_modules/missing/node_modules/foo";
        for attached in [false, true] {
            for hoisted in [false, true] {
                let mut packages = json!({"":{"name":"root"}});
                if attached {
                    packages["node_modules/missing"] = json!({"version":"1.0.0"});
                }
                packages[consumer] = json!({"version":"1.0.0","dependencies":{"foo":"*"}});
                packages[sibling] = json!({"version":"1.0.0"});
                if hoisted {
                    packages["node_modules/foo"] = json!({"version":"2.0.0"});
                }
                let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
                let tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
                let node = tree.inventory.get(consumer).unwrap();
                let expected = if attached {
                    Some(sibling)
                } else {
                    hoisted.then_some("node_modules/foo")
                };
                assert_eq!(node.edges_out["foo"].to.as_deref(), expected);
                assert_eq!(tree.resolve(consumer, "foo").as_deref(), expected);
                let parent = if attached { "node_modules/missing" } else { "" };
                assert_eq!(tree.resolve_parent_location(node), Some(parent));
            }
        }
    }

    // npm/cli 7acc3775 arborist/test/arborist/load-virtual.js, linked and missing targets.
    #[test]
    fn virtual_links_resolve_redundant_relative_components() {
        let mut data = json!({
            "lockfileVersion":3,
            "packages":{
                "":{"dependencies":{"a":"file:packages/a"}},
                "node_modules/a":{"link":true,"resolved":"./packages//./a/"},
                "packages/a":{"name":"a","version":"1.0.0"}
            }
        });
        let load = |data| {
            let lock = Shrinkwrap::from_json(data).unwrap();
            Arborist::load_from_shrinkwrap(lock, None)
        };
        let tree = load(data.clone()).unwrap();
        let link = tree.inventory.get("node_modules/a").unwrap();
        assert_eq!(link.target.as_deref(), Some("packages/a"));
        assert!(tree.edge_valid(&tree.root().unwrap().edges_out["a"]));

        data["packages"]
            .as_object_mut()
            .unwrap()
            .remove("packages/a");
        let error = load(data).err().unwrap();
        assert_eq!(error.code, "EMISSINGTARGET");
        assert!(error.message.contains("\"packages/a\""));
    }

    // npm/cli 7acc3775 load-virtual.js #resolveLinks requires link.target
    // to exist. npm 11.21.3 rejects a chain in either order, including a
    // null-target TypeError when the intermediate link was already loaded.
    #[test]
    fn link_chains_fail_in_both_orders_but_shared_direct_targets_load() {
        let first = "node_modules/a";
        let second = "node_modules/b";
        for reverse in [false, true] {
            let mut packages = json!({"":{},"foo":{"name":"foo","version":"1.0.0"}});
            if !reverse {
                packages[first] = json!({"link":true,"resolved":"foo"});
            }
            packages[second] = json!({"link":true,"resolved":first});
            if reverse {
                packages[first] = json!({"link":true,"resolved":"foo"});
            }
            let load = |packages: Value| {
                let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
                Arborist::load_from_shrinkwrap(lock.unwrap(), None)
            };
            let err = load(packages.clone()).unwrap_err();
            assert_eq!(err.code, "EMISSINGTARGET");
            assert!(err.message.contains(first));
            packages[second]["resolved"] = "foo".into();
            let tree = load(packages).unwrap();
            assert_eq!(tree.links_in("foo").len(), 2);
        }
    }

    #[test]
    fn links_match_validated_nodes_without_retaining_target_edge_storage() {
        let location = "node_modules/@scope/alias";
        let target = "packages/real";
        let package = json!({
            "name":"real","version":"1.2.3","dependencies":{"a":"file:../a","b":"1"},
            "optionalDependencies":{"b":"2"},"peerDependencies":{"p":"*"},
            "peerDependenciesMeta":{"p":{"optional":true}},
            "devDependencies":{"ignored":false}
        });
        let mut expected = Node::new(location, package.clone()).unwrap();
        assert_eq!(expected.edges_out.len(), 3);
        expected.target = Some(target.into());
        expected.edges_out.clear();
        let link = Node::with_target(location, package, Some(target.into())).unwrap();
        assert_eq!(link, expected);
        assert_eq!(link.edges_out.capacity(), 0);
        let projected = Shrinkwrap::meta_from_node(&link, crate::Flags::default()).unwrap();
        assert_eq!(
            serde_json::to_string(&projected).unwrap(),
            r#"{"resolved":"packages/real","link":true}"#
        );
    }

    // npm/cli 7acc3775 lib/node.js syncNormalize and load-virtual.js
    // #checkRootEdges both remove optional names before reading prod specs.
    #[test]
    fn shadowed_production_specs_are_neither_validated_nor_suspect() {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"root","dependencies":{"tool":false,"a":"1"},
                    "optionalDependencies":{"tool":"2"}},
                "node_modules/a":{"version":"1.0.0"},
                "node_modules/tool":{"version":"2.0.0","optional":true}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let edges = &tree.root().unwrap().edges_out;
        assert_eq!(edges.len(), 2);
        assert_eq!(edges["tool"].kind, crate::EdgeType::Optional);
        assert_eq!(edges["tool"].spec, "2");
        assert!(!tree.flags_suspect(true).unwrap());

        for optional in [json!({"Tool":"2"}), json!({"tool":false})] {
            let pkg = json!({"dependencies":{"tool":false},"optionalDependencies":optional});
            let error = Node::new("", pkg).unwrap_err();
            assert_eq!(error.code, "EINVALIDSPEC");
        }
    }

    #[test]
    fn links_preserve_declaration_errors_and_their_order() {
        for (location, package) in [
            ("node_modules/a", json!({"dependencies":{"b":false}})),
            ("packages/a", json!({"devDependencies":{"b":false}})),
            ("node_modules/a", json!({"optionalDependencies":{"b":null}})),
            (
                "node_modules/a",
                json!({
                    "peerDependencies":{"late":false,"early":"*"},
                    "peerDependenciesMeta":{"late":{"optional":true}},
                    "acceptDependencies":{"early":false}
                }),
            ),
        ] {
            let expected = Node::new(location, package.clone()).unwrap_err();
            assert_eq!(expected.code, "EINVALIDSPEC");
            let error = Node::with_target(location, package, Some("target".into())).unwrap_err();
            assert_eq!(error, expected);
        }
    }

    #[test]
    fn frozen_preflight_retains_validation_order_and_detached_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let public = dir.path().join("package-lock.json");
        let manifest = dir.path().join("package.json");
        let orphan = "node_modules/gone/node_modules/orphan";
        let mut data = json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"project","dependencies":{"a":"1.0.0"}},
                "node_modules/a":{
                    "version":"1.0.0",
                    "resolved":"https://registry.npmjs.org/a/-/a-1.0.0.tgz",
                    "hasInstallScript":true
                }
            }
        });
        data["packages"][orphan] = json!({"version":"1.0.0","extraneous":true});
        fs::write(&manifest, data["packages"][""].to_string()).unwrap();
        fs::write(&public, data.to_string()).unwrap();
        let arb = Arborist::new(dir.path());
        let strict = crate::ReifyOptions {
            strict_allow_scripts: true,
            ..Default::default()
        };
        // Script review precedes the missing-digest error even when the
        // same graph can be retained for the final planning phase.
        let error = arb.frozen_tree_with_options(strict).unwrap_err();
        assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
        let pkg = &mut data["packages"]["node_modules/a"];
        pkg.as_object_mut()
            .unwrap()
            .shift_remove("hasInstallScript");
        fs::write(&public, data.to_string()).unwrap();
        let error = arb.frozen_tree_with_options(strict).unwrap_err();
        assert_eq!(error.code, "ENOTSUP");

        data["packages"]["node_modules/a"]["integrity"] = modpkg_ssri::from_data(b"a", "sha512")
            .unwrap()
            .to_string()
            .into();
        fs::write(&public, data.to_string()).unwrap();
        for edited in [false, true] {
            if edited {
                fs::write(&manifest, r#"{"name":"project","dependencies":{"a":"^1"}}"#).unwrap();
            }
            let tree = arb.frozen_tree_with_options(strict).unwrap();
            let original = tree.original.as_ref().unwrap();
            assert_eq!(std::sync::Arc::strong_count(original), 1);
            assert_eq!(original.packages[""]["dependencies"]["a"], "1.0.0");
            assert_eq!(tree.flags_suspect(true).unwrap(), edited);
            assert!(tree.inventory.get(orphan).is_none());
            let hidden = tree.hidden_lockfile().unwrap();
            assert_eq!(hidden["packages"][orphan], data["packages"][orphan]);
            assert_eq!(fs::read_to_string(&public).unwrap(), data.to_string());
        }
    }

    #[test]
    fn workspace_projection_preserves_root_slot_and_original_order() {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "first":{"name":"first","version":"1.0.0"},
                "":{"name":"root","version":"1.0.0","workspaces":["**","."]},
                "second":{"name":"second","version":"1.0.0"},
                "node_modules/first":{"link":true,"resolved":"first"}
            }
        }))
        .unwrap();
        let bytes = serde_json::to_vec(&lock.packages).unwrap();
        for manifest in [
            None,
            Some(lock.packages[""].clone()),
            Some(json!({"name":"edited","workspaces":["second","."]})),
        ] {
            // Compare with the owned projection, including its iteration order.
            let mut data = json!({"packages":lock.packages});
            let package = manifest.clone().unwrap_or_else(|| {
                data["packages"]
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("")
                    .unwrap()
            });
            data["packages"][""] = package.clone();
            let base = std::path::Path::new("");
            let mut expected = Node::new("", package).unwrap();
            expected
                .load_workspaces(
                    modpkg_map_workspaces::map_virtual(&data, base).unwrap(),
                    base,
                )
                .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock.clone(), manifest).unwrap();
            let root = tree.root().unwrap();
            assert!(root.edges_out.keys().eq(expected.edges_out.keys()));
            assert!(root.edges_out.contains_key("second"));
            assert_eq!(
                tree.flags_suspect(true).unwrap(),
                root.package_name() == "edited"
            );
            assert_eq!(
                serde_json::to_vec(&tree.original.as_ref().unwrap().packages).unwrap(),
                bytes
            );
        }
    }
}

// npm/cli 7acc3775 lib/dep-valid.js lockedGitCommittish. npm 11.21.3
// loadVirtual marks changed branches INVALID even for non-git+ pins.
#[cfg(test)]
#[test]
fn virtual_git_pins_compare_named_refs_across_transports() {
    for origin in [
        "git://github.com/owner/repo.git",
        "git+https://github.com/owner/repo.git",
        "github:owner/repo",
        "https://github.com/owner/repo.git",
        "owner/repo",
    ] {
        for branch in ["first", "second"] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"name":"root","dependencies":{"example":"github:owner/repo#first"}},
                    "node_modules/example":{
                        "version":"1.0.0","resolved":format!("{origin}#{}", "a".repeat(40))
                    }
                }
            }))
            .unwrap();
            let live = json!({
                "name":"root","dependencies":{"example":format!("github:owner/repo#{branch}")}
            });
            let tree = Arborist::load_from_shrinkwrap(lock, Some(live)).unwrap();
            let edge = &tree.root().unwrap().edges_out["example"];
            assert_eq!(
                tree.edge_valid(edge),
                branch == "first",
                "{origin}#{branch}"
            );
        }
    }
}

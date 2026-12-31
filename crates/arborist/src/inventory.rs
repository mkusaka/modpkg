//! Location map with secondary indexes, ported from lib/inventory.js.
use crate::Node;
use indexmap::{IndexMap, IndexSet};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

type Values = IndexMap<Option<Arc<str>>, Locations>;

/// Match the owned index key without allocating a string on each lookup.
#[derive(Hash)]
struct Lookup<'a>(Option<&'a str>);

impl indexmap::Equivalent<Option<Arc<str>>> for Lookup<'_> {
    fn equivalent(&self, other: &Option<Arc<str>>) -> bool {
        self.0 == other.as_deref()
    }
}

// Most names and real paths have one entry. Small groups share a compact
// list of interned locations. Bound linear scans before upgrading to an
// ordered hash set, and avoid repeated upgrades around the cutoff.
// Keep a single out-of-line variant. A third enum variant would grow
// every secondary-index entry, even the usually unique real paths.
#[derive(Debug)]
enum Locations {
    One(Arc<str>),
    Shared(Box<Members>),
}

#[derive(Debug)]
enum Members {
    Small(Vec<Arc<str>>),
    Indexed(IndexSet<Arc<str>>),
}

impl Members {
    fn insert(&mut self, location: &Arc<str>) {
        match self {
            Self::Small(entries) => {
                if entries.contains(location) {
                    return;
                }
                if entries.len() < 16 {
                    entries.push(location.clone());
                } else {
                    let mut indexed = IndexSet::with_capacity(entries.len() + 1);
                    indexed.extend(std::mem::take(entries));
                    indexed.insert(location.clone());
                    *self = Self::Indexed(indexed);
                }
            }
            Self::Indexed(entries) => {
                entries.insert(location.clone());
            }
        }
    }

    fn remove(&mut self, location: &str) -> Option<Arc<str>> {
        match self {
            Self::Small(entries) => {
                let index = entries
                    .iter()
                    .position(|entry| entry.as_ref() == location)?;
                entries.remove(index);
                if entries.len() == 1 {
                    return entries.pop();
                }
            }
            Self::Indexed(entries) => {
                if entries.shift_remove(location) && entries.len() == 1 {
                    return entries.pop();
                }
            }
        }
        None
    }
}

impl Locations {
    fn insert(&mut self, location: &Arc<str>) {
        match self {
            Self::One(old) if old != location => {
                let mut entries = Vec::with_capacity(4);
                entries.extend([old.clone(), location.clone()]);
                *self = Self::Shared(Box::new(Members::Small(entries)));
            }
            Self::Shared(group) => group.insert(location),
            Self::One(_) => {}
        }
    }

    fn remove_last(&mut self, location: &str) -> bool {
        match self {
            Self::One(old) => old.as_ref() == location,
            Self::Shared(group) => {
                if let Some(remaining) = group.remove(location) {
                    *self = Self::One(remaining);
                }
                false
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = &Arc<str>> {
        let (small, many) = match self {
            Self::One(location) => (std::slice::from_ref(location), None),
            Self::Shared(group) => match group.as_ref() {
                Members::Small(entries) => (entries.as_slice(), None),
                Members::Indexed(entries) => (&[][..], Some(entries)),
            },
        };
        small.iter().chain(many.into_iter().flatten())
    }
}

#[derive(Default, Debug)]
pub struct Inventory {
    pub(crate) nodes: IndexMap<String, Node>,
    indexes: HashMap<&'static str, Values>,
    // The primary map retains exact locations. Only noncanonical child
    // spellings need a second lookup for Node.resolve.
    spellings: HashMap<String, Locations>,
    owner: OnceLock<Arc<PathBuf>>,
    /// Physical base for synthetic global link specs, independent of graph identity.
    pub(crate) global_root: Option<Arc<PathBuf>>,
    /// A virtual inspection has no filesystem scan to synthesize missing store parents.
    pub(crate) virtual_inspection: bool,
    /// Origin for lexical file comparisons in read-only inspection graphs.
    /// Never use this path for filesystem access or install validation.
    pub(crate) inspection_base: Option<Arc<std::path::Path>>,
    /// A supplied virtual tree mixes existing nodes with newly loaded
    /// records. Each node has applied its own peer mode at construction.
    pub(crate) hydrated_root: bool,
    /// Untouched children retain their earlier flags in loadVirtual({ root }).
    pub(crate) supplied_flags: HashMap<String, crate::Flags>,
    /// Manifest fields in a scanned tree do not describe installed patch state.
    pub(crate) scanned_packages: bool,
    /// Physical context for read-only selectors. Does not identify an install slot.
    pub(crate) actual_root_in_store: bool,
    /// Display scans can resolve through unlisted ancestor directories.
    pub(crate) display_ancestors: bool,
    /// Optional peer edges rebound after #fixDepFlags pruned their
    /// private provider. These fallback edges are for diagnostics only.
    pub(crate) pruned_peer_fallbacks: HashMap<String, Vec<String>>,
    /// Boundary of a pruned peerOptional subtree with a retained path.
    pub(crate) pruned_optional_paths: Vec<String>,
}

impl Inventory {
    // A caller-owned root still receives virtual records. Keep their
    // read-only validation and display rules apart from install plans.
    pub(crate) fn uses_virtual_metadata(&self) -> bool {
        self.virtual_inspection || self.hydrated_root
    }

    pub const PRIMARY_KEY: &str = "location";
    pub const INDEXES: [&'static str; 5] =
        ["name", "license", "funding", "realpath", "packageName"];

    // Every ordinary node creates a realpath key. Links share their target's
    // key. The other secondary indexes have unknown cardinalities.
    pub(crate) fn with_virtual_capacity(nodes: usize, realpaths: usize) -> Self {
        let mut indexes = HashMap::with_capacity(Self::INDEXES.len());
        indexes.insert("realpath", Values::with_capacity(realpaths));
        Self {
            nodes: IndexMap::with_capacity(nodes),
            indexes,
            ..Self::default()
        }
    }

    pub fn get(&self, location: &str) -> Option<&Node> {
        self.nodes.get(location)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &Node)> + DoubleEndedIterator {
        self.nodes.iter().map(|(k, n)| (k.as_str(), n))
    }

    fn key<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
        let package = &node.package;
        match key {
            "name" => Some(&node.name),
            // Node.packageName can be null even when a directory supplies
            // an install name. Inventory.add then checks the package field.
            "packageName" => node
                .identity_name()
                .or_else(|| package["packageName"].as_str()),
            "realpath" => Some(node.target.as_deref().unwrap_or(&node.location)),
            "license" => {
                let license = if crate::node::truthy(&package["license"]) {
                    &package["license"]
                } else if crate::node::truthy(&package["licence"]) {
                    &package["licence"]
                } else if package["licenses"].is_array() {
                    &package["licenses"][0]
                } else {
                    &package["licences"][0]
                };
                license.as_str().or_else(|| license["type"].as_str())
            }
            "funding" => package["funding"]
                .as_str()
                .or_else(|| package["funding"]["url"].as_str()),
            _ => None,
        }
    }

    /// Match a snapshot rather than just its primary key. A stale graph
    /// reference cannot remove the replacement at the same location.
    pub fn has(&self, node: &Node) -> bool {
        self.get(&node.location) == Some(node)
    }

    pub fn delete_node(&mut self, node: &Node) -> Option<Node> {
        if !self.has(node) {
            return None;
        }
        self.delete(&node.location)
    }

    fn spelling_key(node: &Node) -> Option<String> {
        let std::borrow::Cow::Owned(name) = crate::case_insensitive_map::normalize(&node.name)
        else {
            return None;
        };
        node.in_node_modules()?;
        let prefix = node.location.strip_suffix(&node.name)?;
        Some(format!("{prefix}{name}"))
    }

    /// Match CaseInsensitiveMap.set order while preserving the actual
    /// spelling for incoming edges and all later inventory lookups.
    pub(crate) fn child_position(&self, candidate: &mut String) -> Option<usize> {
        let exact = self.nodes.get_index_of(candidate.as_str());
        if self.spellings.is_empty() {
            return exact;
        }
        let alternate = self
            .spellings
            .get(candidate.as_str())
            .and_then(|locations| locations.iter().last())
            .and_then(|location| self.nodes.get_index_of(location.as_ref()));
        if let Some(index) = alternate.filter(|&index| exact.is_none_or(|old| index > old)) {
            candidate.clone_from(self.nodes.get_index(index).unwrap().0);
            return Some(index);
        }
        exact
    }

    // loadVirtual inserts package nodes in lock order. Node.root
    // detaches the previous child of an existing parent on a spelling
    // collision. A later descendant of the detached location is a new
    // filesystem top and remains visible. Rebuild the indexes at most once.
    pub(crate) fn inspected_children(self) -> Self {
        let mut detached = HashMap::new();
        let mut positions = Vec::new();
        for (key, variants) in &self.spellings {
            positions.clear();
            positions.extend(self.nodes.get_index_of(key.as_str()));
            for path in variants.iter() {
                positions.extend(self.nodes.get_index_of(path.as_ref()));
            }
            positions.sort_unstable();
            positions.dedup();
            for pair in positions.windows(2) {
                let old = &self.nodes[pair[0]];
                let parent = old
                    .in_node_modules()
                    .and_then(|p| self.nodes.get_index_of(p));
                if parent.is_some_and(|index| index < pair[1]) {
                    detached.insert(old.location.clone(), pair[1]);
                }
            }
        }
        if detached.is_empty() {
            return self;
        }
        let count = self.nodes.len() - detached.len();
        let mut visible = Self::with_virtual_capacity(count, count);
        for (index, node) in self.nodes.into_values().enumerate() {
            let location = node.location.as_str();
            if detached.contains_key(location)
                || location.match_indices('/').any(|(i, _)| {
                    let prefix = &location[..i];
                    detached.get(prefix).is_some_and(|end| index < *end)
                })
            {
                continue;
            }
            visible.add(node);
        }
        visible
    }

    /// Insert a detached node. Use add_owned to preserve the source graph
    /// when passing an existing inventory member between trees.
    pub fn add(&mut self, node: Node) {
        if self.has(&node) {
            return;
        }
        self.pruned_optional_paths.clear();
        if self.delete(&node.location).is_some() && node.target.is_none() {
            self.refresh_link_versions(&node);
        }
        // Intern strings within this node's secondary indexes. No process-wide
        // pool retains paths or names once their last index entry is gone.
        let location = Arc::<str>::from(node.location.as_str());
        if let Some(key) = Self::spelling_key(&node) {
            self.spellings
                .entry(key)
                .and_modify(|entries| entries.insert(&location))
                .or_insert_with(|| Locations::One(location.clone()));
        }
        let mut name: Option<Arc<str>> = None;
        for key in Self::INDEXES {
            let value = Self::key(&node, key);
            let index = self.indexes.entry(key).or_default();
            if let Some((_, stored, existing)) = index.get_full_mut(&Lookup(value)) {
                // A previous alias can have the same installation name but
                // a different packageName. Reuse its key on a later miss.
                if key == "name" {
                    name.clone_from(stored);
                }
                existing.insert(&location);
                continue;
            }
            let owned = value.map(|v| {
                if v == location.as_ref() {
                    location.clone()
                } else if v == node.name {
                    name.get_or_insert_with(|| Arc::from(v)).clone()
                } else {
                    Arc::from(v)
                }
            });
            index.insert(owned, Locations::One(location.clone()));
        }
        self.nodes.insert(node.location.clone(), node);
    }

    // Link.version follows its physical target immediately. The old
    // target has left the index, so only links remain under its realpath.
    // No secondary index depends on the forwarded version.
    fn refresh_link_versions(&mut self, target: &Node) {
        let key = Lookup(Some(&target.location));
        let Some(links) = self.indexes.get("realpath").and_then(|map| map.get(&key)) else {
            return;
        };
        let version = target.package["version"].as_str();
        for location in links.iter() {
            let link = &mut self.nodes[location.as_ref()];
            if link.version.as_deref() != version {
                link.version = version.map(str::to_owned);
            }
        }
    }

    pub fn delete(&mut self, location: &str) -> Option<Node> {
        let node = self.nodes.shift_remove(location)?;
        self.pruned_optional_paths.clear();
        if location.is_empty() {
            self.supplied_flags.clear();
        } else {
            self.supplied_flags.remove(location);
        }
        // #fixDepFlags preserves an advisory fallback only for the
        // original edge. A replacement at either endpoint may occupy
        // the same path, but its dependencies must be walked again.
        if location.is_empty() {
            // Replacing the project can remove the only independent
            // request for a provider without changing either endpoint.
            self.pruned_peer_fallbacks.clear();
        } else if !self.pruned_peer_fallbacks.is_empty() {
            // A replacement owner can reroute its nested consumer through
            // an optional dependency while both endpoints keep their paths.
            let affected = |slot: &str| {
                slot == location
                    || slot
                        .strip_prefix(location)
                        .is_some_and(|tail| tail.starts_with("/node_modules/"))
            };
            self.pruned_peer_fallbacks.retain(|source, targets| {
                targets.retain(|target| !affected(target));
                !affected(source) && !targets.is_empty()
            });
        }
        if let Some(key) = Self::spelling_key(&node) {
            if self
                .spellings
                .get_mut(&key)
                .is_some_and(|entries| entries.remove_last(location))
            {
                self.spellings.remove(&key);
            }
        }
        if location.is_empty() {
            // A subsequent root must not accept handles to this one. Fork
            // the identity only when another inventory or handle shares it.
            if let Some(owner) = self.owner.get_mut() {
                let _ = Arc::make_mut(owner);
            }
        }
        for (key, values) in &mut self.indexes {
            let value = Lookup(Self::key(&node, key));
            if values
                .get_mut(&value)
                .is_some_and(|set| set.remove_last(location))
            {
                values.shift_remove(&value);
            }
        }
        Some(node)
    }

    // A flat installation can share a name with the root but cannot
    // have two installed children with the same directory name.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn repeated_install_names(&self) -> bool {
        let Some(names) = self.indexes.get("name") else {
            return false;
        };
        if names.len() == self.nodes.len() {
            return false;
        }
        let root_shared = self.get("").is_some_and(|root| {
            matches!(
                names.get(&Lookup(Some(&root.name))),
                Some(Locations::Shared(_))
            )
        });
        names.len() + usize::from(root_shared) < self.nodes.len()
    }

    pub fn values(&self, key: &str) -> impl Iterator<Item = Option<&str>> {
        self.indexes
            .get(key)
            .into_iter()
            .flat_map(|m| m.keys().map(Option::as_deref))
    }

    pub fn query(&self, key: &str, value: Option<&str>) -> impl Iterator<Item = &Node> {
        self.indexes
            .get(key)
            .and_then(|m| m.get(&Lookup(value)))
            .into_iter()
            .flat_map(Locations::iter)
            .map(|location| &self.nodes[location.as_ref()])
    }
}

/// A snapshot crossing an inventory boundary retains its root's identity.
/// Detached Node values constructed by the resolver carry no owner token.
#[derive(Debug)]
pub struct InventoryMember {
    owner: Arc<PathBuf>,
    path: PathBuf,
    node: Node,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ExternalNodeError {
    pub root: PathBuf,
    pub node: PathBuf,
    pub node_root: PathBuf,
}

impl ExternalNodeError {
    pub fn metadata(&self) -> serde_json::Value {
        serde_json::json!({
            "message": self.to_string(),
            "root": self.root.to_string_lossy(),
            "node": self.node.to_string_lossy(),
            "nodeRoot": self.node_root.to_string_lossy(),
        })
    }
}

impl std::fmt::Display for ExternalNodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("adding external node to inventory")
    }
}

impl std::error::Error for ExternalNodeError {}

impl Inventory {
    /// Paths are diagnostic labels. Distinct graphs at the same path have
    /// distinct identities, as do roots with identical manifests.
    pub fn with_root_path(path: impl Into<PathBuf>) -> Self {
        Self {
            owner: OnceLock::from(Arc::new(path.into())),
            ..Self::default()
        }
    }

    pub(crate) fn empty_sibling(&self) -> Self {
        Self {
            owner: self.owner.clone(),
            global_root: self.global_root.clone(),
            virtual_inspection: self.virtual_inspection,
            inspection_base: self.inspection_base.clone(),
            hydrated_root: self.hydrated_root,
            scanned_packages: self.scanned_packages,
            actual_root_in_store: self.actual_root_in_store,
            display_ancestors: self.display_ancestors,
            ..Self::default()
        }
    }

    /// Lexical project identity for Node.matches. An anonymous inventory
    /// has only locations, even after allocating its ownership token.
    pub(crate) fn known_root_path(&self) -> Option<&std::path::Path> {
        self.inspection_base
            .as_deref()
            .or_else(|| self.global_root.as_deref().map(PathBuf::as_path))
            .or_else(|| self.owner.get().map(|path| path.as_path()))
            .filter(|path| !path.as_os_str().is_empty())
    }

    fn owner(&self) -> &Arc<PathBuf> {
        self.owner.get_or_init(Default::default)
    }

    /// Capture the physical path separately from the logical location, e.g.
    /// for a project reached through a symlink. Unrooted graphs have no owner.
    pub fn member(&self, location: &str, path: impl Into<PathBuf>) -> Option<InventoryMember> {
        self.get("")?;
        let node = self.get(location)?.clone();
        Some(InventoryMember {
            owner: self.owner().clone(),
            path: path.into(),
            node,
        })
    }

    /// Returns false for a foreign node outside debug mode. The ownership
    /// check precedes both idempotence and eviction at the same location.
    pub fn add_owned(
        &mut self,
        member: InventoryMember,
        debug: bool,
    ) -> Result<bool, ExternalNodeError> {
        if self.get("").is_some() && !Arc::ptr_eq(self.owner(), &member.owner) {
            if !debug {
                return Ok(false);
            }
            return Err(ExternalNodeError {
                root: self.owner().as_ref().clone(),
                node: member.path,
                node_root: member.owner.as_ref().clone(),
            });
        }
        let is_root = member.node.location.is_empty();
        self.add(member.node);
        if is_root {
            // An inventory seeded by an existing root accepts its graph.
            self.owner = OnceLock::from(member.owner);
        }
        Ok(true)
    }
}

impl Inventory {
    /// Change the root of a detached inventory. Rebase logical locations,
    /// including sibling references, without accessing the filesystem.
    /// An identical physical child can belong to both input graphs. Reject
    /// incompatible collisions before changing either inventory.
    pub fn adopt_root(&mut self, source: &mut Inventory) -> Result<(), crate::Error> {
        let invalid = || crate::Error::new("EINVALIDLOCATION", "Invalid inventory root");
        let root = self.owner().as_path();
        let child = source.owner().as_path();
        if self.get("").is_none()
            || source.get("").is_none()
            || root.as_os_str().is_empty()
            || child == root
        {
            return Err(invalid());
        }
        let prefix = child.strip_prefix(root).map_err(|_| invalid())?;
        let prefix = prefix.to_str().ok_or_else(invalid)?.replace('\\', "/");
        if prefix.split('/').any(|s| matches!(s, "" | "." | "..")) {
            return Err(invalid());
        }
        let rebase = |location: &str| {
            let mut parts = prefix.split('/').collect::<Vec<_>>();
            if !location.is_empty() {
                for part in location.split('/') {
                    match part {
                        "" | "." => return Err(invalid()),
                        ".." => {
                            parts.pop().ok_or_else(invalid)?;
                        }
                        _ if part.contains(['\\', ':', '\0']) => return Err(invalid()),
                        _ => parts.push(part),
                    }
                }
            }
            if parts.is_empty() {
                return Err(invalid());
            }
            Ok(parts.join("/"))
        };
        let mut staged = IndexMap::new();
        for (location, node) in source.iter() {
            let mut next = node.clone();
            next.location = rebase(location)?;
            next.target = node.target.as_deref().map(rebase).transpose()?;
            for edge in next.edges_out.values_mut() {
                edge.from.clone_from(&next.location);
                edge.to = edge.to.as_deref().map(rebase).transpose()?;
            }
            for (from, _) in &mut next.edges_in {
                *from = rebase(from)?;
            }
            let key = next.location.clone();
            if let Some(existing) = self.get(&key).or_else(|| staged.get(&key)) {
                if existing != &next {
                    return Err(crate::Error::new("EEXIST", key));
                }
            }
            staged.insert(key, next);
        }
        for node in staged.into_values() {
            self.add(node);
        }
        *source = Self::default();
        Ok(())
    }
}

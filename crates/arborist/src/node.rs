//! Package nodes and dependency loading, corresponding to lib/node.js.
pub mod detached;
pub mod explain;
mod graph;
#[cfg(test)]
mod initial_tree;
mod move_parent;
mod replace;
pub mod tree_check;
pub mod virtual_parent;
use crate::{Edge, EdgeType, Error};
use indexmap::IndexMap;
use serde_json::Value;
use std::sync::Arc;

// PackageJson.normalize removes a stale _id on disk. syncNormalize
// uses the current name and version, including a lock's inferred name.
// Run before actual slot inference but after virtual nameFromFolder.
pub(crate) fn inspect_id(package: &mut Value, live: bool) -> Result<(), Error> {
    // PackageJson.normalize runs _attributes before _id. Virtual lock
    // entries use syncNormalize, which skips _attributes entirely.
    if let Some(fields) = package.as_object_mut().filter(|_| live) {
        fields.retain(|key, _| !key.starts_with('_'));
    }
    if !truthy(&package["name"]) || !truthy(&package["version"]) {
        return Ok(());
    }
    if let (Some(name), Some(version)) = (package["name"].as_str(), package["version"].as_str()) {
        package["_id"] = format!("{name}@{version}").into();
        return Ok(());
    }
    // Preserve JavaScript interpolation for legacy, non-string fields.
    let mut pkg = modpkg_package_json::PackageJson::from_content(package.take())
        .map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
    pkg.normalize_steps(&["_id"], None)
        .map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
    *package = pkg.content;
    Ok(())
}

pub(crate) fn inspected_package(package: Value, live: bool) -> Result<Value, Error> {
    let needs_steps = package.get("bundleDependencies").is_some()
        || package.get("bundledDependencies").is_some()
        || package["optionalDependencies"].is_object()
        || package["optionalDependencies"].is_array()
        || live && package.get("bin").is_some();
    if !needs_steps {
        return Ok(package);
    }
    // PackageJson.syncNormalize expands bundle declarations against
    // the original production keys before optionalDedupe removes any.
    let mut pkg = modpkg_package_json::PackageJson::from_content(package)
        .map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
    // Only PackageJson.normalize expands a live bin field. A virtual
    // entry uses syncNormalize and keeps its original bin declaration.
    // Directory reads still go through the separate filesystem checks.
    let steps: &[&str] = if live {
        &[
            "bundledDependencies",
            "bundleDependencies",
            "optionalDedupe",
            "bin",
        ]
    } else {
        &[
            "bundledDependencies",
            "bundleDependencies",
            "optionalDedupe",
        ]
    };
    pkg.normalize_steps(steps, None)
        .map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
    Ok(pkg.content)
}

// Object.entries and Object.keys enumerate canonical array indices first.
// Keep the borrowed iterator when JSON input is already in that order.
pub(crate) fn declaration_entries(
    deps: &serde_json::Map<String, Value>,
) -> impl Iterator<Item = (&String, &Value)> {
    let order = |key: &str| modpkg_run_script::array_index(key).unwrap_or(u32::MAX);
    let mut entries = deps.iter();
    let mut sorted = Vec::new();
    if deps.len() > 1 && !deps.keys().map(|key| order(key)).is_sorted() {
        sorted.extend(entries.by_ref());
        sorted.sort_by_key(|(key, _)| order(key));
    }
    sorted.into_iter().chain(entries)
}

// Object.entries also enumerates array indices. Keep the ordinary map
// path borrowed and materialize only the current array index.
pub(crate) fn dependency_entries(
    field: &Value,
) -> impl Iterator<Item = (std::borrow::Cow<'_, str>, &Value)> {
    use std::borrow::Cow;
    let map = field
        .as_object()
        .into_iter()
        .flat_map(declaration_entries)
        .map(|(key, value)| (Cow::Borrowed(key.as_str()), value));
    let indices = field
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, value)| (Cow::Owned(index.to_string()), value));
    map.chain(indices)
}

// Object.entries on strings enumerates UTF-16 code units. Rust cannot
// hold isolated surrogate halves. Keep their separate numeric slots and
// use one replacement character per unpaired unit.
pub(crate) fn indexed_string(field: &Value) -> Option<Value> {
    let text = field.as_str().filter(|s| !s.is_empty())?;
    let entries = text
        .encode_utf16()
        .map(|unit| Value::String(String::from_utf16_lossy(&[unit])))
        .collect();
    Some(Value::Array(entries))
}

// Resolve a single JS string property without materializing every
// numeric slot. Keep the same surrogate handling as indexed_string.
pub(crate) fn string_index(text: &str, key: &str) -> Option<String> {
    let index = modpkg_run_script::array_index(key)?;
    let unit = text.encode_utf16().nth(index as usize)?;
    Some(String::from_utf16_lossy(&[unit]))
}

// Most nodes have neither an explicit directory grant nor an incoming
// workspace URL. Keep both independent capabilities out of the common
// node layout. Neither is populated from serialized package metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Sources {
    directories: Option<Arc<crate::arborist::local::Directories>>,
    workspace: Option<Arc<String>>,
    // The workspace map is case sensitive, unlike edgesOut. Retain its
    // relative paths only on workspace owners and share them across clones.
    members: Option<Arc<modpkg_map_workspaces::Workspaces>>,
    // Only display trees retain the indexed form of a string-valued
    // acceptDependencies field. Never populate it from install inputs.
    indexed_accept: Option<Arc<Value>>,
    // Preserve resolved and integrity attributes independently of graph pins.
    declared_pins: Option<Arc<Value>>,
    // A workspace reassignment must replay the same inspected fields.
    indexed_declarations: bool,
    // Diagnostics only. These refs do not authorize a download or a path.
    git_requests: std::collections::BTreeMap<String, String>,
}

// loadActual may have to infer a name from the install slot. Retain the
// manifest's distinct absent and null states without copying the manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManifestName {
    Declared,
    Absent,
    Null,
}

impl ManifestName {
    pub(crate) fn read(package: &Value) -> Self {
        match package.get("name") {
            None => Self::Absent,
            Some(Value::Null) => Self::Null,
            Some(_) => Self::Declared,
        }
    }

    // Node constructors can infer a name for resolution. Detached nodes,
    // link snapshots and queries expose the actual manifest instead.
    pub(crate) fn restore(self, package: &mut Value) {
        match self {
            Self::Absent => {
                if let Some(map) = package.as_object_mut() {
                    map.shift_remove("name");
                }
            }
            Self::Null => package["name"] = Value::Null,
            Self::Declared => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub errors: Vec<Error>,
    pub name: String,
    pub location: String,
    pub version: Option<String>,
    pub package: Value,
    pub target: Option<String>,
    pub edges_out: IndexMap<String, Edge>,
    /// Registry identities derived from incoming requests before extraction.
    pub registry_names: Vec<String>,
    sources: Option<Box<Sources>>,
    /// Only pins loaded from disk need comparison with the recorded ref.
    pub(crate) locked_git: bool,
    /// A named update selected this provider for an optional peer.
    pub(crate) requested_optional_peer: bool,
    pub(crate) failed_optional: bool,
    pub(crate) legacy_peer_deps: bool,
    pub(crate) override_context: Option<crate::override_set::Context>,
    /// The manifest on disk (not the abbreviated lock entry) has no name.
    pub(crate) unnamed_local: bool,
    pub(crate) manifest_name: ManifestName,
    // Keep live package attributes separate from displayed lock provenance.
    separate_pins: bool,
    pub edges_in: Vec<(String, String)>,
}

// Node._loadDeps indexes peer and acceptance metadata by name.
// An array exposes numeric properties only for canonical array indices.
pub(crate) fn dependency_metadata<'a>(field: &'a Value, name: &str) -> Option<&'a Value> {
    match field {
        Value::Array(items) => items.get(modpkg_run_script::array_index(name)? as usize),
        _ => field.get(name),
    }
}

// npm/cli 7acc3775, workspaces/arborist/lib/node.js and add-rm-pkg-deps.js
// both test the truthiness of peerDependenciesMeta[name].optional.
pub(crate) fn optional_peer(meta: &Value) -> bool {
    truthy(&meta["optional"])
}

// Node getters compare values after applying the same falsy fallback on
// both sides. JavaScript uses numeric equality for numbers and reference
// equality for objects, including arrays.
pub(crate) fn same_node_value(left: Option<&Value>, right: Option<&Value>) -> bool {
    let left = left.filter(|v| truthy(v));
    let right = right.filter(|v| truthy(v));
    match (left, right) {
        (Some(a), Some(b)) if a.is_array() || a.is_object() => std::ptr::eq(a, b),
        (Some(a), Some(b)) if a.is_number() => a.as_f64() == b.as_f64(),
        _ => left == right,
    }
}

pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

impl Node {
    pub(crate) fn directories(&self) -> Option<&Arc<crate::arborist::local::Directories>> {
        self.sources.as_ref()?.directories.as_ref()
    }

    pub(crate) fn set_directories(
        &mut self,
        grant: Option<Arc<crate::arborist::local::Directories>>,
    ) {
        if grant.is_none()
            && self.workspace_source().is_none()
            && self.workspace_map().is_none()
            && !self.has_inspection_fields()
            && !self.locked_git
        {
            self.sources = None;
        } else {
            self.sources
                .get_or_insert_with(Default::default)
                .directories = grant;
        }
    }

    pub fn workspace_source(&self) -> Option<&str> {
        self.sources
            .as_ref()?
            .workspace
            .as_deref()
            .map(String::as_str)
    }

    pub(crate) fn set_workspace_source(&mut self, request: Option<Arc<String>>) {
        if request.is_none()
            && self.directories().is_none()
            && self.workspace_map().is_none()
            && !self.has_inspection_fields()
            && !self.locked_git
        {
            self.sources = None;
        } else {
            self.sources.get_or_insert_with(Default::default).workspace = request;
        }
    }

    pub(crate) fn remember_git_requests(&mut self, lock: &crate::Shrinkwrap) {
        let mut requests = std::collections::BTreeMap::new();
        for (from, name) in &self.edges_in {
            if name != &self.name {
                continue;
            }
            if let Some(spec) = crate::dep_valid::locked_request(lock, from, name) {
                requests.insert(from.clone(), spec.to_owned());
            }
        }
        if !requests.is_empty() {
            self.locked_git = true;
            self.sources
                .get_or_insert_with(Default::default)
                .git_requests = requests;
        }
    }

    pub(crate) fn git_request(&self, from: &str) -> Option<&str> {
        self.sources
            .as_ref()?
            .git_requests
            .get(from)
            .map(String::as_str)
    }

    // A store proxy receives only the validated request. It must not
    // inherit the caller's permissions for local directory arguments.
    pub(crate) fn copy_workspace_source_to(&self, store: &mut Node) {
        store.set_workspace_source(self.sources.as_ref().and_then(|s| s.workspace.clone()));
    }

    pub fn new(location: &str, package: Value) -> Result<Self, Error> {
        Self::with_target(location, package, None)
    }

    pub(crate) fn for_install(
        location: &str,
        package: Value,
        legacy_peer_deps: bool,
    ) -> Result<Self, Error> {
        Self::with_target_mode(location, package, None, legacy_peer_deps)
    }

    pub(crate) fn with_target(
        location: &str,
        package: Value,
        target: Option<String>,
    ) -> Result<Self, Error> {
        Self::with_target_mode(location, package, target, false)
    }

    pub(crate) fn with_target_mode(
        location: &str,
        package: Value,
        target: Option<String>,
        legacy_peer_deps: bool,
    ) -> Result<Self, Error> {
        let mut node = Self::without_edges(location, package, target, legacy_peer_deps)?;
        node.read_deps(node.target.is_none(), false)?;
        Ok(node)
    }

    pub(crate) fn without_edges(
        location: &str,
        mut package: Value,
        target: Option<String>,
        legacy_peer_deps: bool,
    ) -> Result<Self, Error> {
        let Some(fields) = package.as_object_mut() else {
            return Err(Error::new("EINVALIDPACKAGEDATA", location));
        };
        // PackageJson.syncNormalize drops invalid and empty top-level
        // overrides before graph inspection and placement consult the manifest.
        if fields
            .get("overrides")
            .is_some_and(|value| value.as_object().is_none_or(serde_json::Map::is_empty))
        {
            fields.shift_remove("overrides");
        }
        // PackageJson.syncNormalize also exposes a string funding URL
        // as an object to selectors before the first inventory insertion.
        let funding = fields.get("funding").and_then(Value::as_str);
        if let Some(url) = funding.filter(|s| !s.is_empty()) {
            fields.insert("funding".into(), serde_json::json!({"url":url}));
        }
        // PackageJson.syncNormalize strips invalid script commands when
        // constructing a node. Assigning a new package later does not run it.
        match fields.get_mut("scripts") {
            Some(Value::Object(scripts)) => scripts.retain(|_, command| command.is_string()),
            Some(Value::Array(scripts)) => {
                // Deleting numeric properties leaves holes in JS arrays.
                // Preserve the remaining indexes as JSON.stringify does.
                for command in scripts {
                    if !command.is_string() {
                        *command = Value::Null;
                    }
                }
            }
            Some(Value::Bool(_) | Value::Number(_) | Value::String(_)) => {
                fields.shift_remove("scripts");
            }
            _ => {}
        }
        Ok(Self::from_package_object(
            location,
            package,
            target,
            legacy_peer_deps,
        ))
    }

    // Link.target assigns an existing package object. It does not repeat
    // the syncNormalize step used for a fresh manifest.
    pub(crate) fn link_snapshot(&self, location: &str) -> Result<Self, Error> {
        if !self.package.is_object() {
            return Err(Error::new("EINVALIDPACKAGEDATA", location));
        }
        let mut link = Self::from_package_object(
            location,
            self.package.clone(),
            Some(self.location.clone()),
            self.legacy_peer_deps,
        );
        link.manifest_name = self.manifest_name;
        link.manifest_resolution = self.manifest_resolution;
        link.manifest_name.restore(&mut link.package);
        Ok(link)
    }

    // Node.package assignment and virtual source references reuse the
    // object directly, without repeating constructor normalization.
    fn from_package_object(
        location: &str,
        mut package: Value,
        target: Option<String>,
        legacy_peer_deps: bool,
    ) -> Self {
        let name = if location.is_empty() {
            package["name"].as_str().unwrap_or_default().to_owned()
        } else {
            location_name(location).to_owned()
        };
        if package["name"].is_null() {
            package["name"] = name.clone().into();
        }
        Self {
            errors: Vec::new(),
            name,
            version: package["version"].as_str().map(str::to_owned),
            location: location.into(),
            package,
            target,
            edges_out: IndexMap::new(),
            registry_names: Vec::new(),
            sources: None,
            locked_git: false,
            requested_optional_peer: false,
            failed_optional: false,
            legacy_peer_deps,
            override_context: None,
            unnamed_local: false,
            manifest_name: ManifestName::Declared,
            separate_pins: false,
            edges_in: Vec::new(),
        }
    }

    pub(crate) fn ignore_peers(&mut self) {
        self.legacy_peer_deps = true;
        self.edges_out.retain(|_, edge| !edge.peer());
    }

    /// An optional load failure or a dependency reachable only through it.
    pub fn inert(&self) -> bool {
        self.failed_optional
    }

    pub fn is_top(&self) -> bool {
        !self.location.split('/').any(|part| part == "node_modules")
    }

    pub fn package_name(&self) -> &str {
        self.package["name"].as_str().unwrap_or(&self.name)
    }

    /// Read the original package.name, preserving null separately from
    /// a missing property even when resolution inferred an install name.
    pub fn manifest_name_value(&self) -> Option<&Value> {
        match self.manifest_name {
            ManifestName::Declared => self.package.get("name"),
            ManifestName::Absent => None,
            ManifestName::Null => Some(&Value::Null),
        }
    }

    /// Bare npm explain selectors match the declared name, whereas path
    /// and query id selectors can also refer to the install directory.
    pub fn declared_name(&self) -> Option<&str> {
        self.manifest_name_value().and_then(Value::as_str)
    }

    fn load_deps(&mut self) -> Result<(), Error> {
        self.read_deps(true, false)
    }

    // loadVirtual constructs the node before subsequent package records
    // can supply a parent. Only read-only inspection uses this fallback.
    pub(crate) fn inspect_as_top(&mut self) -> Result<(), Error> {
        self.inspect_deps(true)
    }

    // Display scans use the ordinary array loader for numeric requests,
    // preserving the original manifest and strict install inputs.
    pub(crate) fn inspect_deps(&mut self, as_top: bool) -> Result<(), Error> {
        if self.target.is_some() {
            return Ok(());
        }
        let accept = &self.package["acceptDependencies"];
        let has_length = accept.is_array() || accept.as_str().is_some_and(|s| !s.is_empty());
        if let Some(entries) = indexed_string(accept) {
            let sources = self.sources.get_or_insert_with(Default::default);
            sources.indexed_accept = Some(Arc::new(entries));
        }
        let mut original = Vec::new();
        for field in ["dependencies", "optionalDependencies", "devDependencies"] {
            if let Some(entries) = indexed_string(&self.package[field]) {
                original.push((field, self.package[field].take()));
                self.package[field] = entries;
            }
        }
        if !original.is_empty() {
            let sources = self.sources.get_or_insert_with(Default::default);
            sources.indexed_declarations = true;
        }
        if !original.is_empty() || as_top {
            self.edges_out.clear();
            let result = self.read_deps(true, as_top);
            for (field, value) in original {
                self.package[field] = value;
            }
            result?;
        }
        // ad[name] also reads the numeric length property. Unlike an
        // absent range it fails the Edge constructor's string check.
        if has_length && self.edges_out.contains_key("length") {
            return Err(Error::new(
                "EINVALIDSPEC",
                "accept field must be a string if provided",
            ));
        }
        Ok(())
    }

    fn has_inspection_fields(&self) -> bool {
        self.sources.as_ref().is_some_and(|s| {
            s.indexed_declarations || s.indexed_accept.is_some() || s.declared_pins.is_some()
        })
    }

    // Snapshots for query and ls --long need the original attributes.
    // Almost all packages lack both, so avoid allocating a map for them.
    pub(crate) fn remember_manifest_pins(&mut self) {
        self.separate_pins = true;
        let mut pins = Value::Null;
        for key in ["resolved", "integrity"] {
            if let Some(value) = self.package.get(key) {
                pins[key] = value.clone();
            }
        }
        if !pins.is_null() {
            let sources = self.sources.get_or_insert_with(Default::default);
            sources.declared_pins = Some(Arc::new(pins));
        }
    }

    pub(crate) fn indexed_accept(&self) -> Option<&Value> {
        self.sources.as_ref()?.indexed_accept.as_deref()
    }

    fn read_deps(&mut self, attach_edges: bool, inspect_top: bool) -> Result<(), Error> {
        // npm tests whether the node has a package parent. A linked
        // directory can live inside another package without occupying
        // a child slot. Only the actual scan sets isInStore. A virtual
        // node built before its store parent still reads dev edges.
        let load_dev = inspect_top || (self.in_node_modules().is_none() && !self.is_in_store());
        self.read_declarations(attach_edges, load_dev, true)
    }

    fn read_declarations(
        &mut self,
        attach_edges: bool,
        load_dev: bool,
        normalize: bool,
    ) -> Result<(), Error> {
        use EdgeType::*;
        // Edge detaches the old request before inserting a new one. A later
        // declaration changes both precedence and traversal order.
        let mut names = crate::case_insensitive_map::Spellings::default();
        // Node._loadDeps partitions peers before creating any edges.
        // Filter in source order so optional peers follow every required
        // peer without allocating copies of either declaration group.
        let peer_meta = &self.package["peerDependenciesMeta"];
        let optional = &self.package["optionalDependencies"];
        for (field, kind) in [
            ("peerDependencies", Peer),
            ("peerDependencies", PeerOptional),
            ("dependencies", Prod),
            ("optionalDependencies", Optional),
            ("devDependencies", Dev),
        ] {
            // Node._loadDeps skips the whole peer group in legacy mode,
            // including spec and accept validation. Keep the manifest intact.
            if self.legacy_peer_deps && matches!(kind, Peer | PeerOptional) {
                continue;
            }
            if kind == PeerOptional
                && !peer_meta.is_array()
                && peer_meta.as_object().is_none_or(serde_json::Map::is_empty)
            {
                continue;
            }
            if kind == Dev && !load_dev {
                continue;
            }
            for (key, spec) in dependency_entries(&self.package[field]) {
                let name = key.as_ref();
                // PackageJson.syncNormalize deletes this exact key before
                // _loadDeps validates specs or creates production edges.
                if normalize && kind == Prod && dependency_metadata(optional, name).is_some() {
                    continue;
                }
                if matches!(kind, Peer | PeerOptional) {
                    let optional = dependency_metadata(peer_meta, name).is_some_and(optional_peer);
                    if optional != (kind == PeerOptional) {
                        continue;
                    }
                }
                let spec = spec
                    .as_str()
                    .ok_or_else(|| Error::new("EINVALIDSPEC", "must provide string spec"))?;
                // Outgoing requests belong to a link's target. Validate the
                // same declarations in order without allocating discarded
                // edges or retaining an empty edge table with capacity.
                if !attach_edges {
                    Edge::validate_accept(self, name)?;
                    continue;
                }
                let edge = Edge::from_declaration(self, kind, name, spec)?;
                names.replace_variant(&mut self.edges_out, name);
                let (index, previous) = self.edges_out.insert_full(key.into_owned(), edge);
                if previous.is_some() {
                    let last = self.edges_out.len() - 1;
                    self.edges_out.move_index(index, last);
                }
            }
        }
        Ok(())
    }
}

impl Node {
    pub(crate) fn load_workspaces(
        &mut self,
        mut workspaces: modpkg_map_workspaces::Workspaces,
        base: &std::path::Path,
    ) -> Result<(), Error> {
        // A literal "." selects the root manifest. map_virtual uses the
        // lockfile's empty location whereas the filesystem uses ".".
        let patterns = &self.package["workspaces"];
        let include_root = patterns
            .as_array()
            .or_else(|| patterns["packages"].as_array())
            .is_some_and(|list| {
                list.iter()
                    .rev()
                    .find(|item| *item == "." || *item == "!.")
                    .is_some_and(|item| item == ".")
            });
        if include_root && !self.package_name().is_empty() {
            let name = self.package_name();
            if workspaces.get(name).is_some_and(|path| path != base) {
                return Err(Error::new("EDUPLICATEWORKSPACE", name));
            }
            workspaces.insert(name.to_owned(), base.to_owned());
        }
        workspaces.retain(|name, path| {
            path.as_path() != base || (include_root && name == self.package_name())
        });
        if workspaces.is_empty() {
            return self.clear_workspaces();
        }
        self.set_resolved_workspaces(workspaces, base)
    }

    pub(crate) fn workspace_map(&self) -> Option<&modpkg_map_workspaces::Workspaces> {
        self.sources.as_ref()?.members.as_deref()
    }

    // loadVirtual({ root }) keeps the caller's already validated map,
    // including an explicitly empty selection. Values are root-relative.
    pub(crate) fn inherit_workspaces(&mut self, source: &Node) -> Result<(), Error> {
        if let Some(members) = source.workspace_map() {
            self.set_resolved_workspaces(members.clone(), std::path::Path::new(""))?;
        }
        Ok(())
    }

    // Discovery assigns only nonempty results. An explicitly assigned
    // empty map still exists, which changes workspaceNodes warnings.
    fn clear_workspaces(&mut self) -> Result<(), Error> {
        let Some(sources) = self.sources.as_mut() else {
            return Ok(());
        };
        if sources.members.take().is_some() {
            let indexed = sources.indexed_declarations;
            self.edges_out.clear();
            self.load_deps()?;
            if indexed {
                self.inspect_deps(false)?;
            }
        }
        Ok(())
    }

    // The Node.workspaces setter receives a complete map. Only discovery
    // above should add or remove the project root based on manifest globs.
    fn set_resolved_workspaces(
        &mut self,
        mut workspaces: modpkg_map_workspaces::Workspaces,
        base: &std::path::Path,
    ) -> Result<(), Error> {
        self.clear_workspaces()?;
        // npm creates workspace edges before replaying the declaration
        // groups. A declaration cannot displace a workspace, even under
        // another spelling in the case-insensitive edge map.
        let mut members = IndexMap::with_capacity(workspaces.len());
        let mut spellings = crate::case_insensitive_map::Spellings::default();
        for (name, path) in &mut workspaces {
            let relative = path
                .strip_prefix(base)
                .map_err(|_| Error::new("EINVALIDLOCATION", path.display().to_string()))?;
            let spec = format!("file:{}", relative.to_string_lossy().replace('\\', "/"));
            Edge::validate_workspace_spec(&spec)?;
            *path = relative.to_owned();
            spellings.replace_variant(&mut members, name);
            members.insert(
                name.clone(),
                Edge {
                    from: self.location.clone(),
                    to: None,
                    name: name.clone(),
                    raw_spec: spec.clone(),
                    override_key: None,
                    spec,
                    kind: EdgeType::Workspace,
                },
            );
        }
        self.sources.get_or_insert_with(Default::default).members = Some(Arc::new(workspaces));
        if !members.is_empty() {
            use crate::case_insensitive_map::normalize;
            let keys: std::collections::HashSet<_> =
                members.keys().map(|key| normalize(key)).collect();
            self.edges_out
                .retain(|key, _| !keys.contains(&normalize(key)));
            members.extend(std::mem::take(&mut self.edges_out));
            self.edges_out = members;
        }
        Ok(())
    }
}

impl Node {
    /// Display an installed alias without losing the package's registry name.
    pub fn pkgid(&self) -> String {
        // Link.version follows its live target, but Node.pkgid reads
        // the package snapshot captured when this link was constructed.
        let version = self.package.get("version");
        let width = version.and_then(Value::as_str).map_or(0, str::len);
        let mut id = String::with_capacity(self.name.len() + 1 + width);
        // Compare before stringifying: e.g. ["dep"] is truthy and not
        // strictly equal to the install name "dep".
        match self.manifest_name_value().filter(|name| truthy(name)) {
            Some(name) if self.location.is_empty() => append_pkgid_field(&mut id, name),
            Some(name) if name.as_str() != Some(self.name.as_str()) => {
                id.push_str(&self.name);
                id.push_str("@npm:");
                append_pkgid_field(&mut id, name);
            }
            _ => id.push_str(&self.name),
        }
        id.push('@');
        if let Some(value) = version {
            append_pkgid_field(&mut id, value);
        }
        id
    }

    // #buildLegacyLockfile interpolates aliases like pkgid, except
    // that Node.version replaces every falsy version with an empty
    // string. Ordinary versions retain their original JSON type.
    pub(crate) fn legacy_registry_version(&self) -> Option<Value> {
        let version = self.package.get("version").filter(|value| truthy(value));
        let alias = self
            .manifest_name_value()
            .filter(|name| truthy(name) && name.as_str() != Some(self.name.as_str()));
        let Some(name) = alias else {
            return version.cloned();
        };
        let mut id = String::from("npm:");
        append_pkgid_field(&mut id, name);
        id.push('@');
        if let Some(value) = version {
            append_pkgid_field(&mut id, value);
        }
        Some(Value::String(id))
    }

    pub fn has_install_script(&self) -> bool {
        truthy(&self.package["hasInstallScript"])
            || ["preinstall", "install", "postinstall"]
                .iter()
                .any(|event| truthy(&self.package["scripts"][event]))
    }

    /// Return the package containing this immediate node_modules entry.
    pub fn in_node_modules(&self) -> Option<&str> {
        package_parent(&self.location)
    }
}

// Node.pkgid uses template interpolation. Only a missing version defaults
// to the empty string. Keep malformed values out of package resolution.
fn append_pkgid_field(id: &mut String, value: &Value) {
    match value {
        Value::String(s) => id.push_str(s),
        Value::Null => id.push_str("null"),
        Value::Bool(b) => id.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(number) = n.as_f64() {
                id.push_str(ryu_js::Buffer::new().format_finite(number));
            }
        }
        Value::Object(_) => id.push_str("[object Object]"),
        Value::Array(parts) => {
            for (i, part) in parts.iter().enumerate() {
                if i != 0 {
                    id.push(',');
                }
                if !part.is_null() {
                    append_pkgid_field(id, part);
                }
            }
        }
    }
}

// nameFromFolder for normalized inventory locations, including scopes.
pub(crate) fn location_name(location: &str) -> &str {
    let Some((parent, leaf)) = location.rsplit_once('/') else {
        return location;
    };
    let scope = parent.rsplit('/').next().unwrap_or_default();
    if scope.starts_with('@') {
        &location[parent.len() - scope.len()..]
    } else {
        leaf
    }
}

pub(crate) fn package_parent(location: &str) -> Option<&str> {
    let (base, leaf) = match location.rsplit_once("/node_modules/") {
        Some(parts) => parts,
        None => ("", location.strip_prefix("node_modules/")?),
    };
    let valid = match leaf.split_once('/') {
        Some((scope, name)) => scope.starts_with('@') && !name.is_empty() && !name.contains('/'),
        None => !leaf.is_empty() && !leaf.starts_with('@'),
    };
    valid.then_some(base)
}

// npm/cli 7acc3775 lib/node.js constructor and lib/inventory.js add.
// npm 11.21.3 loadVirtual normalizes nonempty strings but leaves arrays,
// empty strings and existing objects alone.
#[cfg(test)]
#[test]
fn funding_is_normalized_before_inventory_indexing() {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    for (input, expected) in [
        (json!("url"), json!({"url":"url"})),
        (json!({"url":"url"}), json!({"url":"url"})),
        (json!(["url"]), json!(["url"])),
        (json!(""), json!("")),
        (Value::Null, Value::Null),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"a":"*"}},
                "node_modules/a":{"version":"1.0.0","funding":input}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let dep = tree.inventory.get("node_modules/a").unwrap();
        assert_eq!(dep.package["funding"], expected);
        let indexed = tree.inventory.query("funding", Some("url")).next();
        assert_eq!(indexed.is_some(), expected.is_object());
        let original = tree.loaded_lock_snapshot().unwrap();
        assert_eq!(original.packages["node_modules/a"]["funding"], input);
    }
}

// npm/cli 7acc3775 lib/node.js, PackageJson.syncNormalize scripts step.
// npm 11.21.3 loadActual and loadVirtual expose sparse script arrays
// without changing the indexes of valid strings.
#[cfg(test)]
#[test]
fn scripts_normalization_preserves_array_positions() {
    use serde_json::json;

    for (input, expected) in [
        (
            json!(["one", false, 0, null, "", {}]),
            json!(["one", null, null, null, "", null]),
        ),
        (json!([]), json!([])),
        (json!({"test":"","build":3}), json!({"test":""})),
        (Value::Null, Value::Null),
    ] {
        let node = Node::new("node_modules/a", json!({"scripts":input})).unwrap();
        assert_eq!(node.package.get("scripts"), Some(&expected));
    }
    for invalid in [json!(true), json!(false), json!(0), json!("")] {
        let node = Node::new("node_modules/a", json!({"scripts":invalid})).unwrap();
        assert!(node.package.get("scripts").is_none());
    }
}
